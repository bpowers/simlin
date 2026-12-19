// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! `simlin_model_compile_to_wasm`: a module is of the model as it is, and an error
//! says so where there is none to be made.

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

    fn compile(&self) -> Result<(Vec<u8>, ParsedLayout), String> {
        unsafe {
            let (mut wasm, mut layout, mut error) =
                (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            let (mut wasm_len, mut layout_len) = (0, 0);
            simlin_model_compile_to_wasm(
                self.model,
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

#[test]
fn compile_to_wasm_is_of_the_model_as_it_is() {
    let fixture = Fixture::new(&super::simple_model());
    let (before, before_layout) = fixture.compile().unwrap();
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
    let (after, layout) = fixture.compile().unwrap();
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
        assert!(Fixture::new(datamodel).compile().is_err());
    }
}
