// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project as a simulation reads it, as a number.

use std::collections::{BTreeSet, HashMap};

use simlin_base::canonicalize;
use simlin_base::datamodel;

/// A project as a simulation reads it, as a number: equal for two projects
/// whose runs are the same, and (but for a hash collision) different otherwise.
///
/// Every field of every type of the datamodel is named here, and either hashed
/// or left out with the reason it changes no run, so a type that grows a field
/// does not compile here until the field is put on one side.
///
/// Units are checked, never simulated, so a variable's units, the unit
/// definitions and the time units are left out, and an edit of them leaves a
/// run of the model fresh.
///
/// Text is hashed as written. An equation respelled, or a variable renamed in
/// case only, simulates the same and has another key: the key never calls two
/// different simulations the same, and may call the same simulation different.
/// Telling a respelling from a change takes a parse of every equation, which a
/// key taken at every revision does not pay for the run it would save.
///
/// The number compares contents within one build of the engine: the hasher
/// is the standard library's, whose output a later toolchain may change, so
/// a key is never stored to be compared after a restart.
///
/// A host compares it before it simulates again
/// (`simlin_project_get_simulation_key`), and the agent tools keep a run fresh by
/// it.
pub fn key(project: &datamodel::Project) -> u64 {
    let datamodel::Project {
        // A label.
        name: _,
        sim_specs,
        dimensions,
        // Read by the unit check alone.
        units: _,
        models,
        // The file as it was read, and who wrote what.
        source: _,
        ai_information: _,
    } = project;
    let mut key = KeyHasher::default();
    key.sim_specs(sim_specs);
    key.each(dimensions, KeyHasher::dimension);
    // In declaration order: which model a name falls back to is the first
    // that is no macro.
    key.each(models, KeyHasher::model);
    key.finish()
}

/// The hasher [`key`] feeds: one method per type it takes apart,
/// each naming every field of its type, so a field added to one of them does
/// not compile until it is hashed or left out here.
#[derive(Default)]
struct KeyHasher(std::collections::hash_map::DefaultHasher);

impl KeyHasher {
    fn finish(self) -> u64 {
        std::hash::Hasher::finish(&self.0)
    }

    fn text(&mut self, text: &str) {
        std::hash::Hash::hash(text, &mut self.0);
    }

    /// A number by its bits, so that a NaN is equal to itself.
    fn number(&mut self, number: f64) {
        std::hash::Hash::hash(&number.to_bits(), &mut self.0);
    }

    fn flag(&mut self, flag: bool) {
        std::hash::Hash::hash(&flag, &mut self.0);
    }

    fn count(&mut self, count: usize) {
        std::hash::Hash::hash(&count, &mut self.0);
    }

    fn optional<T: ?Sized>(&mut self, value: Option<&T>, hash: impl FnOnce(&mut Self, &T)) {
        match value {
            None => self.count(0),
            Some(value) => {
                self.count(1);
                hash(self, value);
            }
        }
    }

    fn each<T>(&mut self, items: &[T], hash: impl Fn(&mut Self, &T)) {
        self.count(items.len());
        for item in items {
            hash(self, item);
        }
    }

    fn optional_text(&mut self, text: &Option<String>) {
        self.optional(text.as_deref(), KeyHasher::text);
    }

    /// A DT or save step by its value: a reciprocal is the same step as the
    /// number it is the reciprocal of.
    fn dt(&mut self, dt: &datamodel::Dt) {
        self.number(match dt {
            datamodel::Dt::Dt(value) => *value,
            datamodel::Dt::Reciprocal(value) => 1.0 / *value,
        });
    }

    fn sim_specs(&mut self, specs: &datamodel::SimSpecs) {
        let datamodel::SimSpecs {
            start,
            stop,
            dt,
            save_step,
            sim_method,
            // Read by the unit check alone.
            time_units: _,
        } = specs;
        self.number(*start);
        self.number(*stop);
        self.dt(dt);
        self.optional(save_step.as_ref(), KeyHasher::dt);
        self.count(match sim_method {
            datamodel::SimMethod::Euler => 0,
            datamodel::SimMethod::RungeKutta2 => 1,
            datamodel::SimMethod::RungeKutta4 => 2,
        });
    }

    fn model(&mut self, model: &datamodel::Model) {
        let datamodel::Model {
            name,
            sim_specs,
            variables,
            // Drawings.
            views: _,
            loop_metadata,
            // Sectors, which sort the variables for a reader.
            groups: _,
            macro_spec,
        } = model;
        self.text(name);
        self.optional(sim_specs.as_ref(), KeyHasher::sim_specs);
        self.optional(macro_spec.as_ref(), KeyHasher::macro_spec);
        self.pinned_loops(loop_metadata, variables);
        // The order variables are declared in changes no number of a run.
        let mut keys: Vec<u64> = variables
            .iter()
            .map(|variable| {
                let mut key = KeyHasher::default();
                key.variable(variable);
                key.finish()
            })
            .collect();
        keys.sort_unstable();
        self.each(&keys, |key, variable| {
            std::hash::Hash::hash(variable, &mut key.0)
        });
    }

    /// Every loop analysis of a run scores the pinned loops, each the set of
    /// the variables its uids stand for, under the name the analysis reports it
    /// by.
    fn pinned_loops(
        &mut self,
        loops: &[datamodel::LoopMetadata],
        variables: &datamodel::SharedVec<datamodel::Variable>,
    ) {
        if loops.is_empty() {
            return self.count(0);
        }
        let names: HashMap<i32, String> = variables
            .iter()
            .filter_map(|v| Some((v.get_uid()?, canonicalize(v.get_ident()).into_owned())))
            .collect();
        let pinned: Vec<&datamodel::LoopMetadata> = loops.iter().filter(|l| !l.deleted).collect();
        self.each(&pinned, |key, pinned| {
            let datamodel::LoopMetadata {
                uids,
                deleted: _,
                name,
                // Read by nothing the engine computes.
                description: _,
            } = pinned;
            key.text(name);
            // A uid that stands for no variable only words the diagnostic of a
            // loop that cannot be scored.
            let through: BTreeSet<&String> = uids.iter().filter_map(|u| names.get(u)).collect();
            key.count(through.len());
            for name in through {
                key.text(name);
            }
        });
    }

    fn variable(&mut self, variable: &datamodel::Variable) {
        match variable {
            datamodel::Variable::Stock(datamodel::Stock {
                ident,
                equation,
                documentation: _,
                units: _,
                inflows,
                outflows,
                ai_state: _,
                uid: _,
                compat,
            }) => {
                self.count(0);
                self.text(ident);
                self.equation(equation);
                // A stock integrates a set of flows: one listed twice is one.
                for flows in [inflows, outflows] {
                    let distinct = datamodel::distinct_stock_flows(flows).flows;
                    self.each(&distinct, |key, flow| key.text(flow));
                }
                self.compat(compat);
            }
            datamodel::Variable::Flow(datamodel::Flow {
                ident,
                equation,
                documentation: _,
                units: _,
                gf,
                ai_state: _,
                uid: _,
                compat,
            }) => {
                self.count(1);
                self.text(ident);
                self.equation(equation);
                self.optional(gf.as_ref(), KeyHasher::graphical_function);
                self.compat(compat);
            }
            datamodel::Variable::Aux(datamodel::Aux {
                ident,
                equation,
                documentation: _,
                units: _,
                gf,
                ai_state: _,
                uid: _,
                compat,
            }) => {
                self.count(2);
                self.text(ident);
                self.equation(equation);
                self.optional(gf.as_ref(), KeyHasher::graphical_function);
                self.compat(compat);
            }
            datamodel::Variable::Module(datamodel::Module {
                ident,
                model_name,
                documentation: _,
                units: _,
                references,
                ai_state: _,
                uid: _,
                compat,
            }) => {
                self.count(3);
                self.text(ident);
                self.text(model_name);
                self.each(references, KeyHasher::module_reference);
                self.compat(compat);
            }
        }
    }

    fn module_reference(&mut self, reference: &datamodel::ModuleReference) {
        let datamodel::ModuleReference { src, dst } = reference;
        self.text(src);
        self.text(dst);
    }

    fn dimension(&mut self, dimension: &datamodel::Dimension) {
        let datamodel::Dimension {
            name,
            elements,
            mappings,
            parent,
        } = dimension;
        self.text(name);
        match elements {
            datamodel::DimensionElements::Indexed(size) => {
                self.count(0);
                self.count(*size as usize);
            }
            datamodel::DimensionElements::Named(names) => {
                self.count(1);
                self.each(names, |key, name| key.text(name));
            }
        }
        self.each(mappings, KeyHasher::dimension_mapping);
        self.optional_text(parent);
    }

    fn dimension_mapping(&mut self, mapping: &datamodel::DimensionMapping) {
        let datamodel::DimensionMapping {
            target,
            element_map,
        } = mapping;
        self.text(target);
        self.each(element_map, |key, (from, to)| {
            key.text(from);
            key.text(to);
        });
    }

    fn macro_spec(&mut self, spec: &datamodel::MacroSpec) {
        let datamodel::MacroSpec {
            parameters,
            primary_output,
            additional_outputs,
        } = spec;
        self.each(parameters, |key, name| key.text(name));
        self.text(primary_output);
        self.each(additional_outputs, |key, name| key.text(name));
    }

    fn equation(&mut self, equation: &datamodel::Equation) {
        match equation {
            datamodel::Equation::Scalar(text) => {
                self.count(0);
                self.text(text);
            }
            datamodel::Equation::ApplyToAll(dimensions, text) => {
                self.count(1);
                self.each(dimensions, |key, name| key.text(name));
                self.text(text);
            }
            datamodel::Equation::Arrayed(dimensions, elements, default, apply_default) => {
                self.count(2);
                self.each(dimensions, |key, name| key.text(name));
                self.each(elements, |key, (element, text, initial, table)| {
                    key.text(element);
                    key.text(text);
                    key.optional_text(initial);
                    key.optional(table.as_ref(), KeyHasher::graphical_function);
                });
                self.optional_text(default);
                self.flag(*apply_default);
            }
        }
    }

    fn graphical_function(&mut self, table: &datamodel::GraphicalFunction) {
        let datamodel::GraphicalFunction {
            kind,
            x_points,
            y_points,
            x_scale,
            y_scale,
        } = table;
        self.count(match kind {
            datamodel::GraphicalFunctionKind::Continuous => 0,
            datamodel::GraphicalFunctionKind::Extrapolate => 1,
            datamodel::GraphicalFunctionKind::Discrete => 2,
        });
        self.optional(x_points.as_deref(), |key, points: &[f64]| {
            key.each(points, |key, x| key.number(*x));
        });
        self.each(y_points, |key, y| key.number(*y));
        // The x scale is where the points are when they are not written out
        // (they are spread over it); with x points
        // written, no lookup reads it.
        if x_points.is_none() {
            self.scale(x_scale);
        }
        // The y scale is how a table is drawn; no lookup reads it.
        let _ = y_scale;
    }

    fn scale(&mut self, scale: &datamodel::GraphicalFunctionScale) {
        let datamodel::GraphicalFunctionScale { min, max } = scale;
        self.number(*min);
        self.number(*max);
    }

    fn compat(&mut self, compat: &datamodel::Compat) {
        let datamodel::Compat {
            active_initial,
            non_negative,
            can_be_module_input,
            visibility,
            data_source,
            conveyor,
            leakage,
            spreadflow,
            queue,
            overflow,
        } = compat;
        self.optional_text(active_initial);
        self.flag(*non_negative);
        self.flag(*can_be_module_input);
        self.count(match visibility {
            datamodel::Visibility::Private => 0,
            datamodel::Visibility::Public => 1,
        });
        self.optional(data_source.as_ref(), KeyHasher::data_source);
        self.optional(conveyor.as_ref(), KeyHasher::conveyor);
        self.optional(leakage.as_ref(), KeyHasher::leakage);
        self.optional(spreadflow.as_ref(), KeyHasher::spread_flow);
        self.optional(queue.as_ref(), |_, queue| {
            let datamodel::Queue {} = queue;
        });
        self.flag(*overflow);
    }

    fn data_source(&mut self, source: &datamodel::DataSource) {
        let datamodel::DataSource {
            kind,
            file,
            tab_or_delimiter,
            row_or_col,
            cell,
        } = source;
        self.count(match kind {
            datamodel::DataSourceKind::Data => 0,
            datamodel::DataSourceKind::Constants => 1,
            datamodel::DataSourceKind::Lookups => 2,
            datamodel::DataSourceKind::Subscript => 3,
        });
        self.text(file);
        self.text(tab_or_delimiter);
        self.text(row_or_col);
        self.text(cell);
    }

    fn conveyor(&mut self, conveyor: &datamodel::Conveyor) {
        let datamodel::Conveyor {
            transit_time,
            capacity,
            inflow_limit,
            sample,
            arrest,
            discrete,
            batch_integrity,
            one_at_a_time,
            exponential_leak,
            ignore_earlier_zone_losses,
            other_options,
        } = conveyor;
        self.text(transit_time);
        self.optional_text(capacity);
        self.optional_text(inflow_limit);
        self.optional_text(sample);
        self.optional_text(arrest);
        self.flag(*discrete);
        self.flag(*batch_integrity);
        self.flag(*one_at_a_time);
        self.flag(*exponential_leak);
        self.flag(*ignore_earlier_zone_losses);
        self.count(other_options.len());
        other_options.iter().for_each(|option| self.text(option));
    }

    fn leakage(&mut self, leakage: &datamodel::Leakage) {
        let datamodel::Leakage {
            fraction,
            integers,
            zone_start,
            zone_end,
        } = leakage;
        self.optional_text(fraction);
        self.flag(*integers);
        self.optional_text(zone_start);
        self.optional_text(zone_end);
    }

    fn spread_flow(&mut self, spreadflow: &datamodel::SpreadFlow) {
        match spreadflow {
            datamodel::SpreadFlow::Beginning => self.count(0),
            datamodel::SpreadFlow::Even => self.count(1),
            datamodel::SpreadFlow::Dest => self.count(2),
            datamodel::SpreadFlow::Dist(equation) => {
                self.count(3);
                self.text(equation);
            }
            datamodel::SpreadFlow::Source => self.count(4),
        }
    }
}

#[cfg(test)]
#[path = "key_tests.rs"]
mod tests;
