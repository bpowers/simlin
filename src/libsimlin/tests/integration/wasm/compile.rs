// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! `simlin_model_compile_to_wasm`: one module of a model whatever its flags, of the
//! model as it is, and an error where there is none to be made.

use super::{parse_layout, run_and_stride, ParsedLayout};
use crate::common::{expect_no_error, open_project_from_datamodel};
use simlin::*;
use simlin_engine::test_common::TestProject;
use std::{ffi::CStr, ptr};

struct Fixture {
    project: *mut SimlinProject,
    model: *mut SimlinModel,
}

impl Fixture {
    fn new(datamodel: &simlin_base::datamodel::Project) -> Self {
        let project = open_project_from_datamodel(datamodel);
        unsafe {
            let mut error = ptr::null_mut();
            let model = simlin_project_get_model(project, ptr::null(), &mut error);
            expect_no_error(error, "get model");
            assert!(!model.is_null());
            Self { project, model }
        }
    }

    fn compile(&self, ltm: bool, discovery: bool) -> Result<(Vec<u8>, ParsedLayout), String> {
        unsafe {
            let (mut wasm, mut layout, mut error) =
                (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            let (mut wasm_len, mut layout_len) = (0, 0);
            simlin_model_compile_to_wasm(
                self.model,
                ltm,
                discovery,
                &mut wasm,
                &mut wasm_len,
                &mut layout,
                &mut layout_len,
                &mut error,
            );
            if !error.is_null() {
                assert!(wasm.is_null() && layout.is_null());
                assert_eq!((wasm_len, layout_len), (0, 0));
                let message = CStr::from_ptr(simlin_error_get_message(error))
                    .to_string_lossy()
                    .into_owned();
                simlin_error_free(error);
                return Err(message);
            }
            let blob = std::slice::from_raw_parts(wasm, wasm_len).to_vec();
            let parsed = parse_layout(std::slice::from_raw_parts(layout, layout_len));
            simlin_free(wasm);
            simlin_free(layout);
            Ok((blob, parsed))
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            simlin_model_unref(self.model);
            simlin_project_unref(self.project);
        }
    }
}

fn feedback_model() -> simlin_base::datamodel::Project {
    TestProject::new("wasm_incremental")
        .with_sim_time(0.0, 3.0, 1.0)
        .aux("rate", "0.1", None)
        .stock("level", "1", &["growth"], &[], None)
        .flow("growth", "rate * level", None)
        .build_datamodel()
}

/// The module is the same whether loops are wanted of its runs or not.
#[test]
fn compile_to_wasm_makes_one_module_whatever_its_flags() {
    let fixture = Fixture::new(&feedback_model());
    let mut first = None;
    for (ltm, discovery) in [(false, false), (true, false), (false, true), (true, true)] {
        let (blob, layout) = fixture.compile(ltm, discovery).unwrap();
        let level = layout.var_offsets.iter().find(|(name, _)| name == "level");
        assert_eq!(
            run_and_stride(&blob, &layout, level.unwrap().1),
            vec![1.0, 1.1, 1.2100000000000002, 1.3310000000000002]
        );
        let first = first.get_or_insert_with(|| blob.clone());
        assert!(blob == *first, "{ltm} {discovery}");
    }
}

#[test]
fn compile_to_wasm_is_of_the_model_as_it_is() {
    let fixture = Fixture::new(&super::simple_model());
    let (before, before_layout) = fixture.compile(false, false).unwrap();
    let patch = br#"{"models":[{"name":"main","ops":[{"type":"upsertAux","payload":{"aux":{"name":"inflow_rate","equation":"3"}}}]}]}"#;
    unsafe {
        let (mut collected, mut error) = (ptr::null_mut(), ptr::null_mut());
        simlin_project_apply_patch(
            fixture.project,
            patch.as_ptr(),
            patch.len(),
            false,
            true,
            &mut collected,
            &mut error,
        );
        expect_no_error(error, "patch rate");
        if !collected.is_null() {
            simlin_error_free(collected);
        }
    }
    for ltm in [false, true] {
        let (after, layout) = fixture.compile(ltm, false).unwrap();
        let level = layout
            .var_offsets
            .iter()
            .find(|(name, _)| name == "level")
            .unwrap()
            .1;
        assert_eq!(
            *run_and_stride(&after, &layout, level).last().unwrap(),
            30.0
        );
    }
    let old_level = before_layout
        .var_offsets
        .iter()
        .find(|(name, _)| name == "level")
        .unwrap()
        .1;
    assert_eq!(
        *run_and_stride(&before, &before_layout, old_level)
            .last()
            .unwrap(),
        20.0
    );
}

/// A model that does not compile and one that the code generator cannot make a
/// module of give an error and leave both FFI buffers unset.
#[test]
fn compile_to_wasm_says_why_there_is_no_module() {
    let invalid = TestProject::new("invalid")
        .aux("a", "missing_variable + 1", None)
        .build_datamodel();
    let unsupported = TestProject::new("unsupported")
        .with_sim_time(0.0, 1.0, 1.0)
        .indexed_dimension("A", 3)
        .array_aux("source[A]", "A")
        .scalar_aux("lo", "1")
        .scalar_aux("hi", "2")
        .scalar_aux("total", "SUM(source[lo:hi])")
        .build_datamodel();
    for datamodel in [&invalid, &unsupported] {
        assert!(Fixture::new(datamodel).compile(false, false).is_err());
    }
}

/// Enumerate both special-stock dispatch arms and the false/true/false request
/// sequence: warnings are absent before a request and remain latched afterward.
#[test]
fn compile_to_wasm_latches_special_stock_ltm_diagnostics() {
    for (xml, stock_type) in [
        (
            include_str!("../../../../../test/conveyors/minimal_conveyor.xmile"),
            "conveyor stock",
        ),
        (
            include_str!("../../../../../test/queues/queue_drain.xmile"),
            "queue stock",
        ),
    ] {
        let datamodel =
            simlin_formats::open_xmile(&mut std::io::BufReader::new(xml.as_bytes())).unwrap();
        let fixture = Fixture::new(&datamodel);
        for (request, expected) in [(false, false), (true, true), (false, true)] {
            fixture.compile(request, false).unwrap();
            unsafe {
                let mut error = ptr::null_mut();
                let diagnostics = simlin_project_get_errors(fixture.project, &mut error);
                expect_no_error(error, "get diagnostics");
                let mut degraded = false;
                if !diagnostics.is_null() {
                    let count = simlin_error_get_detail_count(diagnostics);
                    if count > 0 {
                        let details = std::slice::from_raw_parts(
                            simlin_error_get_details(diagnostics),
                            count,
                        );
                        degraded = details.iter().any(|detail| {
                            !detail.message.is_null() && {
                                let message = CStr::from_ptr(detail.message).to_string_lossy();
                                message.contains(stock_type) && message.contains("is degraded")
                            }
                        });
                    }
                    simlin_error_free(diagnostics);
                }
                assert_eq!(degraded, expected, "{stock_type}, request={request}");
            }
        }
    }
}
