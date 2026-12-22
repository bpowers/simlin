// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Loops That Matter: which feedback loops drive a run, and when
//! (docs/reference/ltm--loops-that-matter.md).
//!
//! A run is made again from its [`History`], by a program in which every link
//! has a node at each end (`split`). Its links are found from what the
//! equations read (`links`), scored on the way by working those same equations
//! out again with one input moved (`score`), and searched for the loops whose
//! links act together (`search`, over `edges`, or where those are too many the
//! `strong` ones; what is seen goes to `tally`, and `choose` picks from that).
//! `report` puts names to them, and `periods` says when each led.
//!
//! Nothing of this is asked of a run before it is made, and one that nobody asks
//! for its loops pays nothing.

mod choose;
mod conveyors;
mod edges;
mod links;
mod periods;
mod report;
mod score;
mod search;
mod settled;
mod split;
mod strong;
mod tally;
#[cfg(test)]
mod tests;

use std::sync::Arc;

pub use conveyors::Unscored;
pub use periods::{Period, periods};
pub use report::{Family, Group, Link, Links, Loop, LoopSearch, Loops, Sign, Step, links};
#[cfg(test)]
pub(crate) use {report::links_within, search::Ask};

use crate::compiled::Compiled;
use crate::emit::{Again, emit_again, places};
use crate::finding::{Finding, FindingKind};
use crate::ir::VarId;
use crate::lower::Class;
use crate::order::{Often, order_again};
use crate::run::{History, Run};
use conveyors::Conveyors;
use simlin_base::dimensions::NONE;
use split::Role;

/// A compiled project made ready to score.
struct Ready {
    /// The project with more variables in it, and a program for that.
    compiled: Arc<Compiled>,
    /// The equations that links are scored by.
    again: Again,
    links: links::Links,
    /// The equations that give a value, as indexes into `Flat::equations`, each
    /// after those of what it reads.
    order: Vec<u32>,
    /// What made each variable.
    roles: Vec<Role>,
    /// Whether each variable is a stock, a conveyor being one.
    stocks: Vec<bool>,
    /// The variable each place is of, [`NONE`] where it is of none that a link
    /// can touch.
    owner: Vec<VarId>,
}

impl Ready {
    /// Makes a compiled project ready to score `all` links or only those that a
    /// loop can use.
    fn new(compiled: &Compiled, all: bool) -> Result<Ready, Box<Finding>> {
        let too_large = || {
            let message = "there is no room to work out the loops of a model this large";
            Box::new(Finding::of_model(FindingKind::TooLarge, "", message.into()))
        };
        let (mut flat, limits) = (compiled.flat().clone(), compiled.limits());
        let row = compiled.program().row;
        let changes = |v: VarId| compiled.program().slots[v.0 as usize].at < row;
        let conveyors = Conveyors::open(&mut flat);
        // What was added has no place there, and moves as what it is worked out from.
        let count = compiled.flat().vars.len() as u32;
        let changes = |v: VarId| v.0 >= count || changes(v);
        let on = if all {
            links::all_values(&flat)
        } else {
            links::on_loops(&flat, &conveyors, &changes)
        };
        let (roles, terms) = split::split(&mut flat, &on, &conveyors.roles);
        let plan = order_again(&mut flat, limits).map_err(|_| too_large())?;
        let on = if all {
            links::all_values(&flat)
        } else {
            links::on_loops(&flat, &conveyors, &|v| {
                plan.often[v.0 as usize] == Often::Step
            })
        };
        let at = places(&flat, &plan, &on);
        let equations = plan.once.iter().chain(&plan.step).copied();
        let within = links::Within {
            flat: &flat,
            p: &at,
            roles: &roles,
            conveyors: &conveyors,
            on: &on,
        };
        let found = links::find(within, equations, &terms, all);
        let (program, again) = emit_again(&flat, &plan, limits, &on, &found.again);
        if program.image.len() as u64 > limits.numbers {
            return Err(too_large());
        }
        let mut owner = vec![VarId(NONE); program.next as usize];
        for (v, slot) in program.slots.iter().enumerate().filter(|(v, _)| on[*v]) {
            owner[slot.at as usize..][..slot.len as usize].fill(VarId(v as u32));
        }
        let is_stock = |v: &crate::lower::Var| v.class == Class::Stock;
        let mut stocks: Vec<bool> = flat.vars.iter().map(is_stock).collect();
        let contents = conveyors.contents.iter();
        contents.for_each(|e| stocks[e.var.0 as usize] = true);
        Ok(Ready {
            stocks,
            links: found.links(&again),
            order: plan.once.iter().chain(&plan.step).copied().collect(),
            compiled: Arc::new(compiled.with(flat, program)),
            again,
            roles,
            owner,
        })
    }

    /// The run of a history, before its start.
    fn run(&self, history: &History) -> Result<Run, Box<Finding>> {
        let mut run = Run::new(self.compiled.clone(), history.specs.clone())?;
        for &(place, value) in &history.first {
            run.set(self.number(history, place), value);
        }
        Ok(run)
    }

    /// Where the number is that a history has at a place.
    fn number(&self, history: &History, place: u32) -> u32 {
        history.compiled.number_in(&self.compiled, place)
    }

    fn is_written(&self, place: u32) -> bool {
        let var = self
            .compiled
            .flat()
            .vars
            .get(self.owner[place as usize].0 as usize);
        var.is_some_and(|v| v.written)
    }

    fn is_stock(&self, place: u32) -> bool {
        let of = self.stocks.get(self.owner[place as usize].0 as usize);
        of.is_some_and(|is| *is)
    }
}
