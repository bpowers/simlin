// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! The hit index a project caches is never older than its datamodel, its
//! revision advances with every change and with nothing else, and a copy
//! shares the datamodel until either side is edited.
//!
//! Every mutable borrow of the datamodel drops the cached indexes, advances
//! the revision and copies a shared datamodel first (`ProjectContents`'s
//! `DerefMut`), so no entry point can mutate without invalidating, without
//! counting the change, or into another project. Which entry points change
//! the contents is a column of the entry point table
//! (`entry_point_tests.rs`), and the table's rules hold each row to it: a
//! row that writes drops the index, advances the revision, answers at every
//! point what an index built from the new datamodel answers (and, where it
//! redraws the diagram, differently somewhere than the old index did), and
//! leaves a copy as it was; every other row keeps the index, the revision
//! and the sharing. A read that dropped the index would only cost a rebuild,
//! but a read that advanced the revision would tell every host caching
//! against it that the project had changed when it had not.
//!
//! The rules here are `ProjectContents`'s own, that what is asked after an edit is
//! of the model it left, what a new project is, and the one contract between
//! two entry points: a hit test locks the datamodel as the planners do, so a
//! press issued while an edit holds the project waits for the edit to land.
//! The contract test holds an edit at its staging point, under the project's
//! lock, and presses from another thread where the edit creates an aux: the
//! hit test answers nothing while the edit holds the project, then answers
//! the aux, and the tap planned from that hit selects it.

use std::ffi::{CStr, CString};
use std::ptr;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use serde_json::{json, Value};

use crate::entry_point_tests::{
    apply_patch, copy_of, datamodel_of, edit_view, expect_no_error, hit_at, link_pairs, main_model,
    open, revision, take_error, Hit, NEGATIVE_WAIT, POSITIVE_WAIT, TOLERANCE,
};
use crate::*;

#[test]
fn a_copy_outlives_the_project_it_was_copied_from() {
    unsafe {
        let original = open(true);
        let before = datamodel_of(original);
        let copy = copy_of(original);
        simlin_project_unref(original);
        assert!(*datamodel_of(copy) == *before);
        simlin_project_unref(copy);
    }
}

/// Keeps a compile of the model in the contents, as an entry point does.
fn compile(contents: &mut ProjectContents, name: &str) {
    let datamodel = contents.shared();
    let made = simlin_engine::simulation::Compilation::new(&datamodel, name);
    contents.keep_compilation(&datamodel, name, made);
}

/// What a host asks after an edit -- what is wrong, whether the model runs, and
/// a run of it -- is answered by the one compile that the edit made. A compile
/// of what the contents were is not kept.
#[test]
fn an_edit_and_what_is_asked_after_it_are_one_compile() {
    unsafe {
        let proj = open(true);
        let kept = || -> Option<Compilation> {
            let contents = (*proj).datamodel.lock().unwrap();
            contents.compilation("main").cloned()
        };
        assert!(kept().is_none(), "opening a project compiles nothing");
        let before = (*proj).datamodel.lock().unwrap().shared();
        let set = |equation: &str| {
            let aux = json!({"name": "answer", "equation": equation});
            let ops = json!([{"type": "upsertAux", "payload": {"aux": aux}}]);
            let patch = json!({"models": [{"name": "main", "ops": ops}]});
            expect_no_error(apply_patch(proj, &patch, false, true), "the edit");
        };
        set("6 * 7");
        let made = kept().expect("the edit's compile is kept");
        let made = made.simulation().expect("the model runs");

        let mut err: *mut SimlinError = ptr::null_mut();
        assert!(simlin_project_get_errors(proj, &mut err).is_null());
        assert!(simlin_project_is_simulatable(proj, ptr::null(), &mut err));
        let model = main_model(proj);
        let sim = simlin_sim_new(model, false, &mut err);
        expect_no_error(err, "a new simulation");
        let state = (*sim).state.lock().unwrap();
        let of_sim = state.simulation.as_ref().expect("the model runs");
        assert!(made.shares(of_sim), "the new simulation is the edit's");
        drop(state);
        assert!(made.shares(&kept().unwrap().simulation().unwrap()));

        // One that was being compiled while the project changed.
        let late = Compilation::new(&before, "main");
        let mut contents = (*proj).datamodel.lock().unwrap();
        contents.keep_compilation(&before, "main", late);
        assert!(made.shares(&contents.compilation("main").unwrap().simulation().unwrap()));
        drop(contents);

        set("no such thing");
        let refused = kept().expect("a refusal is kept too");
        assert!(refused.simulation().is_err());
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn a_mutable_borrow_drops_every_index_and_a_shared_borrow_keeps_them() {
    unsafe {
        let proj = open(true);
        let mut contents = (*proj).datamodel.lock().unwrap();
        let other = {
            let mut model = contents.get_model("main").unwrap().clone();
            model.name = "other".to_string();
            model
        };
        contents.models.push(other);
        for name in ["main", "other"] {
            contents.hit_index(name).expect("the model has a view");
            compile(&mut contents, name);
        }
        let revision = contents.revision();
        let _: &simlin_base::datamodel::Project = &contents;
        assert!(contents.has_hit_index("main") && contents.has_hit_index("other"));
        assert!(contents.compilation("main").is_some() && contents.compilation("other").is_some());
        assert_eq!(
            contents.revision(),
            revision,
            "a shared borrow keeps the revision"
        );
        let _: &mut simlin_base::datamodel::Project = &mut contents;
        assert!(!contents.has_hit_index("main") && !contents.has_hit_index("other"));
        assert!(contents.compilation("main").is_none() && contents.compilation("other").is_none());
        assert_eq!(
            contents.revision(),
            revision + 1,
            "a mutable borrow advances the revision once"
        );
        drop(contents);
        simlin_project_unref(proj);
    }
}

/// A replacement by the datamodel the contents hold already is no change:
/// the revision and the indexes stay. A replacement by another datamodel,
/// equal or not, drops the indexes and advances the revision.
#[test]
fn a_replacement_by_the_datamodel_it_holds_changes_nothing() {
    unsafe {
        let proj = open(true);
        let mut contents = (*proj).datamodel.lock().unwrap();
        contents.hit_index("main").expect("main has a view");
        compile(&mut contents, "main");
        let revision = contents.revision();

        let held = contents.shared();
        assert!(contents.holds(&held));
        contents.replace(held);
        assert_eq!(contents.revision(), revision);
        assert!(contents.has_hit_index("main") && contents.compilation("main").is_some());

        let equal = Arc::new((**contents).clone());
        assert!(!contents.holds(&equal));
        contents.replace(equal);
        assert_eq!(contents.revision(), revision + 1);
        assert!(!contents.has_hit_index("main") && contents.compilation("main").is_none());
        drop(contents);
        simlin_project_unref(proj);
    }
}

#[test]
fn a_project_opens_at_revision_zero_and_the_revision_refuses_a_null_out_pointer() {
    unsafe {
        let proj = open(true);
        assert_eq!(revision(proj), 0);
        let mut err = ptr::null_mut();
        simlin_project_get_revision(proj, ptr::null_mut(), &mut err);
        assert!(!err.is_null(), "a NULL out pointer is refused");
        simlin_error_free(err);
        let mut revision = 7;
        let mut err = ptr::null_mut();
        simlin_project_get_revision(ptr::null_mut(), &mut revision, &mut err);
        assert!(!err.is_null(), "a NULL project is refused");
        assert_eq!(revision, 7, "a refused read writes nothing");
        simlin_error_free(err);
        simlin_project_unref(proj);
    }
}

#[test]
fn a_view_that_does_not_resolve_caches_nothing() {
    unsafe {
        let proj = open(true);
        let mut contents = (*proj).datamodel.lock().unwrap();
        assert!(contents.hit_index("missing").is_err());
        assert!(!contents.has_hit_index("missing"));
        drop(contents);
        simlin_project_unref(proj);
    }
}

/// The tap planned for a press at `(x, y)` carrying `hit`, as JSON.
unsafe fn tap_plan(model: *mut SimlinModel, (x, y): (f64, f64), hit: Hit) -> Value {
    let press = SimlinPress {
        x,
        y,
        has_hit: hit.is_some(),
        hit_uid: hit.map_or(0, |(uid, _)| uid),
        hit_part: hit.map_or(SimlinHitPart::Body, |(_, part)| part),
        tool: SimlinTool::None,
        selection: ptr::null(),
        selection_len: 0,
        toggle: false,
        pointer: SimlinPointerKind::Mouse,
        target_slop: TOLERANCE,
    };
    let (mut buf, mut len, mut err) = (ptr::null_mut(), 0, ptr::null_mut());
    simlin_model_plan_tap(model, &press, &mut buf, &mut len, &mut err);
    expect_no_error(err, "planning a tap");
    let plan =
        serde_json::from_slice(std::slice::from_raw_parts(buf, len)).expect("a plan is JSON");
    simlin_free(buf);
    plan
}

#[test]
fn a_hit_test_issued_while_an_edit_holds_the_datamodel_waits_and_answers_the_contents_the_edit_leaves_as_the_planners_do(
) {
    use crate::patch::install_patch_test_hook;
    const FRESH: i32 = 10;
    let point = (400.0, 400.0);
    unsafe {
        let proj = open(true);
        let model = main_model(proj);
        // Warms the index, so a hit test that answered from it without the
        // datamodel's lock would answer, from the contents before the edit,
        // while the edit holds the project.
        assert_eq!(
            hit_at(model, point),
            None,
            "nothing is drawn where the edit creates its aux"
        );

        let proj_addr = proj as usize;
        let (staging_tx, staging_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let hook = Arc::new(move |project: &SimlinProject| {
            if (project as *const SimlinProject as usize) == proj_addr {
                let _ = staging_tx.send(());
                let _ = release_rx.lock().unwrap().recv();
            }
        });
        let _hook_guard = install_patch_test_hook(hook);

        // A new named element creates its variable, so the edit is decided on a
        // staged copy, with the datamodel held where the hook waits.
        let patch = edit_view(
            json!({"type": "aux", "uid": FRESH, "name": "fresh", "x": point.0, "y": point.1}),
        );
        let writer = thread::spawn(move || {
            let err = apply_patch(proj_addr as *mut SimlinProject, &patch, false, true);
            expect_no_error(err, "the edit");
        });
        staging_rx
            .recv_timeout(POSITIVE_WAIT)
            .expect("the edit reaches staging");

        // A host's press: a hit test, then the tap planned from its hit.
        let model_addr = model as usize;
        let (hit_tx, hit_rx) = mpsc::channel();
        let (plan_tx, plan_rx) = mpsc::channel();
        let press = thread::spawn(move || {
            let model = model_addr as *mut SimlinModel;
            let hit = hit_at(model, point);
            let _ = hit_tx.send(hit);
            let _ = plan_tx.send(tap_plan(model, point, hit));
        });
        assert!(
            hit_rx.recv_timeout(NEGATIVE_WAIT).is_err(),
            "a hit test waits while an edit holds the datamodel"
        );
        release_tx.send(()).unwrap();
        writer.join().unwrap();

        let hit = hit_rx
            .recv_timeout(POSITIVE_WAIT)
            .expect("the hit test answers once the edit lands");
        assert_eq!(
            hit,
            Some((FRESH, SimlinHitPart::Body)),
            "the hit test answers the contents the edit leaves"
        );
        let plan = plan_rx
            .recv_timeout(POSITIVE_WAIT)
            .expect("the tap is planned");
        assert_eq!(
            plan["selection"],
            json!([FRESH]),
            "the tap planned from that hit selects what the edit created"
        );
        press.join().unwrap();
        simlin_model_unref(model);
        simlin_project_unref(proj);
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

/// A read of the links is of what an edit left: a variable that was added, and a
/// model.
#[test]
fn a_read_of_the_links_is_of_the_contents_as_they_are() {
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
