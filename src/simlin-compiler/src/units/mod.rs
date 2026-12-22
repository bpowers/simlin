// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Unit checking: whether the equations of a project make sense of the units its
//! variables are said to have.
//!
//! `define` reads texts of units, by what the project declares. `check` walks
//! each equation once, claiming that two units are equal wherever the language
//! wants them to be; `solve` finds the units that nobody gave, and the claims
//! that are false; and `tell` puts those into words. `algebra` is the arithmetic
//! they do.
//!
//! Each rule is stated once, and no second pass checks what a first one found
//! out. The units a person gives are what they are and never worked out, so a
//! mistake is found at the equation that contradicts them.
//!
//! What is checked is the flat list of variables as it is lowered, so an array
//! is checked as one variable, and the equations that have something wrong with
//! them are left out: they take none of the other findings away.

mod algebra;
mod check;
mod define;
#[cfg(test)]
mod made_right;
mod solve;
mod tell;
#[cfg(test)]
mod tests;

use algebra::{Powers, UnitId};
use check::Checker;
use define::{Definitions, Wrong};

use crate::finding::{Finding, FindingKind, Place};
use crate::lower::Flat;
use crate::project::{Model, Project, UnitDefinition};
use simlin_base::names::Map;

/// The units a model's variable is said to have.
struct Said {
    unit: UnitId,
    /// More factors of it: the units of the model's variables, by index in it,
    /// to a power each. In a function's body the name of a parameter means the
    /// units of whatever is given for it, as Vensim's macros have it (`~ xfrom`
    /// in test/xmutil_test_models/C-LEARN v77 for Vensim.mdl).
    parameters: Powers,
}

/// A unit as the names of base units and the exponent of each, in the order of
/// the names; empty for one that is dimensionless.
pub type Unit = Vec<(String, i32)>;

/// Reads texts of units by what a project declares.
#[derive(Clone, Debug)]
pub struct UnitReader(Definitions);

impl UnitReader {
    /// `time` is the units of time, if the project says.
    pub fn new(declared: &[UnitDefinition], time: Option<&str>) -> UnitReader {
        UnitReader(Definitions::new(declared, time))
    }

    fn unit(&self, unit: UnitId) -> Unit {
        self.0.units.written(unit, &self.0.names)
    }

    /// The units of a text, none for a blank one, or why it is not units.
    pub fn read(&mut self, text: &str) -> Result<Option<Unit>, &'static str> {
        let unit = self.0.read(text).map_err(|wrong| wrong.1)?;
        Ok(unit.map(|unit| self.unit(unit)))
    }

    /// The unit of a name.
    pub fn named(&mut self, name: &str) -> Unit {
        let name = self.0.names.sym(name);
        let unit = self.0.unit(name);
        self.unit(unit)
    }

    /// The units of time.
    pub fn time(&self) -> Unit {
        self.unit(self.0.time)
    }
}

/// Texts of units, and what each was read as.
type Texts<'a> = Map<&'a str, Result<Option<UnitId>, Wrong>>;

/// The check of a project's units, a flat list at a time.
pub struct Units<'a> {
    project: &'a Project,
    definitions: Definitions,
    /// For each of the project's models, what each of its variables says.
    said: Vec<Vec<Option<Said>>>,
    /// What is wrong with the texts it read.
    findings: Vec<Finding>,
}

impl<'a> Units<'a> {
    /// Reads the units that a project declares and those of its variables.
    pub fn new(project: &'a Project) -> Units<'a> {
        let time = project.time_units.as_deref();
        let mut definitions = Definitions::new(&project.units, time);
        let errors = std::mem::take(&mut definitions.errors);
        let findings = errors
            .into_iter()
            .map(|(kind, message)| Finding::of_model(kind, "", message));
        let mut units = Units {
            findings: findings.collect(),
            project,
            definitions,
            said: Vec::with_capacity(project.models.len()),
        };
        let mut texts = Map::default();
        for model in &project.models {
            let said = units.read(model, &mut texts);
            units.said.push(said);
        }
        units
    }

    /// Reads what a model's variables say. `texts` is what was read before: many
    /// variables have the same units.
    fn read(&mut self, model: &'a Model, texts: &mut Texts<'a>) -> Vec<Option<Said>> {
        let d = &mut self.definitions;
        let mut said = Vec::with_capacity(model.variables.len());
        for variable in &model.variables {
            let text = variable.units.as_deref().unwrap_or_default();
            said.push(match *texts.entry(text).or_insert_with(|| d.read(text)) {
                Ok(unit) => unit.map(|unit| in_terms_of(model, unit, d)),
                Err((span, why)) => {
                    let message = format!("{why} (in units '{text}')");
                    self.findings.push(Finding {
                        variable: Some(variable.name.clone()),
                        place: Some(Place {
                            clause: 0,
                            initial: false,
                            span,
                        }),
                        ..Finding::of_model(FindingKind::UnitText, &model.name, message)
                    });
                    None
                }
            });
        }
        said
    }

    /// Checks the equations of a flat list, which may have something wrong with
    /// it, and gives what is wrong with their units.
    pub fn check(&mut self, flat: &Flat) -> Vec<Finding> {
        // A model that gives no units was not meant to be checked: the time has
        // units in every model, and would be at odds with its plain numbers.
        // A function is none that does: it is checked where it is called.
        if !flat.scopes.iter().any(|s| self.gives_units(s.model)) {
            return Vec::new();
        }
        let units = std::mem::take(&mut self.definitions.units);
        let mut checker = Checker::new(self, units, flat);
        checker.solve();
        let (units, findings) = checker.tell();
        self.definitions.units = units;
        findings
    }

    /// What is wrong with the texts themselves: those of declarations, and those
    /// of each model's variables.
    pub fn of_texts(&mut self) -> Vec<Finding> {
        std::mem::take(&mut self.findings)
    }

    /// Whether a model is called as one, or is a function of this compiler's
    /// own.
    fn is_function(&self, model: usize) -> bool {
        self.project
            .models
            .get(model)
            .is_none_or(|m| m.call.is_some())
    }

    /// Whether a model that a person wrote gives any variable units.
    fn gives_units(&self, model: usize) -> bool {
        !self.is_function(model) && self.said[model].iter().any(Option::is_some)
    }
}

/// A unit that a variable of a model is said to have, with the parameters of the
/// model taken out of it.
fn in_terms_of(model: &Model, unit: UnitId, d: &mut Definitions) -> Said {
    let mut said = Said {
        unit,
        parameters: Powers::new(),
    };
    for parameter in model.call.iter().flat_map(|call| &call.parameters) {
        let name = d.names.sym(parameter);
        let mut factors = d.units.powers(unit).iter();
        let Some(&(base, n)) = factors.find(|p| d.units.name(p.0) == Some(name)) else {
            continue;
        };
        let is_it = |v: &crate::project::Variable| d.names.get(&v.name) == Some(name);
        if let Some(at) = model.variables.iter().position(is_it) {
            said.unit = d.units.without(said.unit, base, n);
            said.parameters.push((at as u32, n));
        }
    }
    said
}
