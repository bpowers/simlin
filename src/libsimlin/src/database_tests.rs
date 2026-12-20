// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A project makes its database the first time its loops are asked for, and never
//! before.
//!
//! Which entry points read the loops, and so make one, is a column of the entry
//! point table (`entry_point_tests.rs`): a row per entry point runs first on
//! a project that has no database and requires the answer a project that has
//! one gives, and that everything else -- an open, a copy, an edit of the model,
//! a run of it, a read of what is wrong with it -- makes nothing. The rules here
//! are about one entry point each: a copy has a database of its own, a patch
//! that asks nothing of the model, what reaches the database after an edit, the
//! release of a superseded compile, and what a new project is.

use std::ffi::CString;
use std::ptr;
use std::sync::Arc;

use serde_json::json;

use crate::entry_point_tests::{
    apply_patch, copy_of, datamodel_of, expect_no_error, link_pairs, main_model, open, take_error,
    EntryPoint, ALL,
};
use crate::*;

/// The table's row for the plain use of `name`.
fn entry_point(name: &str) -> &'static EntryPoint {
    let plain = |row: &&EntryPoint| row.name == name && row.case.is_empty();
    let mut rows = ALL.iter().filter(plain);
    let row = rows.next().expect("the entry point has a row");
    assert!(rows.next().is_none(), "{name} has one row");
    row
}

#[test]
fn a_new_project_and_a_copy_make_no_database() {
    unsafe {
        let mut err = ptr::null_mut();
        let new = simlin_project_new(ptr::null(), &mut err);
        expect_no_error(err, "a new project");
        assert!(!(*new).has_db(), "a new project made a database");
        simlin_project_unref(new);

        let proj = open(true);
        let copy = copy_of(proj);
        assert!(!(*proj).has_db(), "copying made a database");
        assert!(!(*copy).has_db(), "copying made the copy a database");
        simlin_project_unref(copy);
        simlin_project_unref(proj);
    }
}

#[test]
fn a_copy_of_a_project_with_a_database_makes_its_own_when_its_loops_are_asked_for() {
    let loops = entry_point("simlin_analyze_discover_loops");
    let run = entry_point("simlin_sim_new");
    unsafe {
        let original = open(true);
        let expected = (loops.run_plainly(original), run.run_plainly(original));
        let copy = copy_of(original);
        let faster = json!({"models": [{"name": "main", "ops": [
            {"type": "upsertAux", "payload": {"aux": {"name": "rate", "equation": "0"}}}
        ]}]});
        expect_no_error(apply_patch(original, &faster, false, false), "the edit");
        let edited = (loops.run_plainly(original), run.run_plainly(original));
        assert_ne!(edited, expected, "the edit changes the original");
        assert!(!(*copy).has_db(), "and makes the copy nothing");
        assert_eq!(
            run.run_plainly(copy),
            expected.1,
            "the copy simulates the contents it was copied with"
        );
        assert!(!(*copy).has_db(), "a simulation needs no database");
        assert_eq!(loops.run_plainly(copy), expected.0);
        assert!((*copy).has_db());
        simlin_project_unref(copy);
        simlin_project_unref(original);
    }
}

/// `patch` applied with every error allowed and nowhere to report them, which
/// asks nothing of the model. Returns the refusal's message, if it is refused.
unsafe fn apply_unasked(proj: *mut SimlinProject, patch: serde_json::Value) -> Option<String> {
    let patch = serde_json::to_vec(&patch).unwrap();
    let mut err = ptr::null_mut();
    simlin_project_apply_patch(
        proj,
        patch.as_ptr(),
        patch.len(),
        false,
        true,
        ptr::null_mut(),
        &mut err,
    );
    if err.is_null() {
        return None;
    }
    let message = CStr::from_ptr(simlin_error_get_message(err))
        .to_str()
        .unwrap()
        .to_string();
    simlin_error_free(err);
    Some(message)
}

/// A patch that adds a variable, and one that a check of the model would
/// report: its equation names nothing.
fn adds(name: &str, equation: &str) -> serde_json::Value {
    json!({"models": [{"name": "main", "ops": [
        {"type": "upsertAux", "payload": {"aux": {"name": name, "equation": equation}}}
    ]}]})
}

#[test]
fn a_patch_that_asks_nothing_of_the_model_changes_it_or_says_why_not() {
    unsafe {
        let proj = open(true);
        assert_eq!(apply_unasked(proj, adds("another", "nonesuch")), None);
        assert!((*proj)
            .datamodel
            .lock()
            .unwrap()
            .get_model("main")
            .unwrap()
            .get_variable("another")
            .is_some());

        // A patch that does not apply changes nothing, and says why.
        let before = (*proj).datamodel.lock().unwrap().revision();
        let refused = apply_unasked(
            proj,
            json!({"models": [{"name": "main", "ops": [
                {"type": "deleteVariable", "payload": {"ident": "another"}},
                {"type": "deleteVariable", "payload": {"ident": "nonesuch"}}
            ]}]}),
        );
        assert!(refused.unwrap().contains("nonesuch"));
        assert_eq!((*proj).datamodel.lock().unwrap().revision(), before);
        simlin_project_unref(proj);
    }
}

#[test]
fn what_is_asked_after_a_patch_that_asked_nothing_is_of_the_edited_model() {
    unsafe {
        let proj = open(true);
        let mut err = ptr::null_mut();
        assert!(simlin_project_is_simulatable(proj, ptr::null(), &mut err));
        expect_no_error(err, "the project as opened");
        assert_eq!(apply_unasked(proj, adds("another", "nonesuch")), None);
        assert!(!simlin_project_is_simulatable(proj, ptr::null(), &mut err));
        expect_no_error(err, "the project with an equation that names nothing");
        assert_eq!(apply_unasked(proj, adds("another", "1")), None);
        assert!(simlin_project_is_simulatable(proj, ptr::null(), &mut err));
        expect_no_error(err, "the project with the equation put right");
        simlin_project_unref(proj);
    }
}

/// An edit leaves the database as it was, and the next read of the loops brings
/// it up to date: a variable that was added, and a model.
#[test]
fn a_read_of_the_loops_is_of_the_contents_as_they_are() {
    unsafe {
        let proj = open(true);
        let model = main_model(proj);
        let links = |model: *mut SimlinModel| {
            let mut err = ptr::null_mut();
            let links = simlin_model_get_links(model, &mut err);
            (link_pairs(links), take_error(err))
        };
        let (before, _) = links(model);
        let reads = |from: &str, links: &[(String, String)]| links.iter().any(|l| l.0 == from);
        assert!(!reads("another", &before));
        assert_eq!(apply_unasked(proj, adds("another", "2")), None);
        assert_eq!(apply_unasked(proj, adds("rate", "another / 10")), None);
        assert!(reads("another", &links(model).0));

        let name = CString::new("other").unwrap();
        let mut err = ptr::null_mut();
        simlin_project_add_model(proj, name.as_ptr(), &mut err);
        expect_no_error(err, "adding a model");
        let other = simlin_project_get_model(proj, name.as_ptr(), &mut err);
        expect_no_error(err, "getting the added model");
        assert_eq!(links(other), (vec![], None));
        simlin_model_unref(other);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// The lock that hands out the database releases, when it drops, the memos
/// the entry point's queries superseded (`DbLock`, `SimlinDb::
/// release_replaced_memos`): 117 MiB on C-LEARN under LTM after one rename,
/// which otherwise stays resident until the next edit. A simulation with loops
/// shares its compiled program with the salsa memo that assembled it, so the
/// program a later compile supersedes is freed exactly when the release
/// runs, and a weak reference to it says whether it has.
#[test]
fn a_superseded_compiled_program_is_freed_by_the_entry_point_that_replaced_it() {
    unsafe {
        let proj = open(true);
        let model = main_model(proj);
        let mut err = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err);
        expect_no_error(err, "creating a simulation");
        let superseded = Arc::downgrade(
            (*sim)
                .state
                .lock()
                .unwrap()
                .simulation
                .as_ref()
                .and_then(|simulation| simulation.bytecode())
                .expect("the model compiles to bytecode"),
        );
        simlin_sim_unref(sim);
        assert!(
            superseded.upgrade().is_some(),
            "the database's memo keeps the program"
        );

        let patch = serde_json::to_vec(&json!({"models": [{"name": "main", "ops": [
            {"type": "upsertAux", "payload": {"aux": {"name": "rate", "equation": "0.3"}}}
        ]}]}))
        .unwrap();
        let (mut collected, mut err) = (ptr::null_mut(), ptr::null_mut());
        simlin_project_apply_patch(
            proj,
            patch.as_ptr(),
            patch.len(),
            false,
            false,
            &mut collected,
            &mut err,
        );
        expect_no_error(collected, "collecting the edit's errors");
        expect_no_error(err, "the edit");
        let sim = simlin_sim_new(model, true, &mut err);
        expect_no_error(err, "creating a simulation of the edited model");
        let freed = superseded.upgrade().is_none();
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
        assert!(
            freed,
            "the program the edit superseded stays resident after the compile that replaced it"
        );
    }
}

#[test]
fn a_new_project_is_the_empty_project_a_modeler_starts_from() {
    unsafe {
        for name in [Some("untitled"), None] {
            let c_name = name.map(|n| CString::new(n).unwrap());
            let mut err = ptr::null_mut();
            let new = simlin_project_new(
                c_name.as_ref().map_or(ptr::null(), |n| n.as_ptr()),
                &mut err,
            );
            expect_no_error(err, "a new project");
            // The empty project the server creates for a new model
            // (src/server/project-creation.ts).
            let json = serde_json::to_vec(&json!({
                "name": name.unwrap_or(""),
                "simSpecs": {"startTime": 0, "endTime": 100, "dt": "1"},
                "models": [{
                    "name": "main",
                    "stocks": [],
                    "flows": [],
                    "auxiliaries": [],
                    "views": [{"kind": "stock_flow", "elements": []}]
                }]
            }))
            .unwrap();
            let opened = simlin_project_open_json(json.as_ptr(), json.len(), 0, &mut err);
            expect_no_error(err, "opening the empty project");
            assert!(
                *datamodel_of(new) == *datamodel_of(opened),
                "a new project named {name:?} is not the empty project"
            );
            // Its view is one the editing entry points accept.
            let model = main_model(new);
            let (mut hit, mut uid, mut part) = (false, 0, SimlinHitPart::Body);
            simlin_model_hit_test(
                model, 0.0, 0.0, 6.0, &mut hit, &mut uid, &mut part, &mut err,
            );
            expect_no_error(err, "a hit test on a new project");
            assert!(!hit);
            simlin_model_unref(model);
            simlin_project_unref(opened);
            simlin_project_unref(new);
        }

        let invalid = [0xffu8, 0xfe, 0];
        let mut err = ptr::null_mut();
        let new = simlin_project_new(invalid.as_ptr() as *const std::os::raw::c_char, &mut err);
        assert!(new.is_null(), "a name that is not UTF-8 makes no project");
        assert!(take_error(err).is_some(), "and says why");
    }
}
