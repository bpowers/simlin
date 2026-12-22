// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::ffi::CStr;
use std::ptr;

use serde_json::Value;
use simlin::*;
use simlin_engine::test_common::TestProject;
use simlin_formats::buffa::{Message, MessageField};
use simlin_formats::serde as engine_serde;

use crate::common::{expect_error_code, expect_no_error, open_project_from_datamodel};

#[test]
fn test_project_json_roundtrip_sdai() {
    let original_datamodel = TestProject::new("sdai_roundtrip")
        .stock("population", "100", &["births"], &["deaths"], None)
        .flow("births", "population * 0.02", None)
        .flow("deaths", "population * 0.01", None)
        .build_datamodel();
    let proj = open_project_from_datamodel(&original_datamodel);

    unsafe {
        // Serialize to SDAI format
        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;
        let mut out_error: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_json(
            proj,
            SimlinJsonFormat::Sdai as u32,
            false,
            &mut out_buffer,
            &mut out_len,
            &mut out_error,
        );

        assert!(out_error.is_null(), "serialization should succeed");
        assert!(!out_buffer.is_null());

        // Re-open from SDAI JSON
        let mut open_error: *mut SimlinError = ptr::null_mut();
        let proj2 = simlin_project_open_json(
            out_buffer,
            out_len,
            SimlinJsonFormat::Sdai as u32,
            &mut open_error,
        );

        assert!(open_error.is_null(), "open from SDAI JSON should succeed");
        assert!(!proj2.is_null());

        // Verify the model exists and has the expected variables
        let mut get_model_error: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(proj2, ptr::null(), &mut get_model_error);
        assert!(get_model_error.is_null());
        assert!(!model.is_null());

        // Verify variables exist
        let project2_locked = (*proj2).datamodel.lock().unwrap();
        let roundtrip_datamodel = &project2_locked;
        let roundtrip_model = roundtrip_datamodel.get_model("main").unwrap();

        assert!(roundtrip_model.get_variable("population").is_some());
        assert!(roundtrip_model.get_variable("births").is_some());
        assert!(roundtrip_model.get_variable("deaths").is_some());
        drop(project2_locked);

        simlin_free(out_buffer);
        simlin_model_unref(model);
        simlin_project_unref(proj2);
        simlin_project_unref(proj);
    }
}

/// Every NULL-able pointer position on `simlin_project_serialize_json`, in
/// one place: the project handle and the two out-parameters each reject
/// with `Generic` rather than dereferencing. Mirrors the shape of
/// `test_project_serialize_null_safety` on the protobuf twin.
#[test]
fn test_serialize_json_null_safety() {
    let datamodel = TestProject::new("error_test").build_datamodel();
    let proj = open_project_from_datamodel(&datamodel);

    unsafe {
        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;

        // NULL project.
        let mut out_error: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_json(
            ptr::null_mut(),
            SimlinJsonFormat::Native as u32,
            false,
            &mut out_buffer,
            &mut out_len,
            &mut out_error,
        );
        assert!(!out_error.is_null(), "expected error for NULL project");
        assert_eq!(simlin_error_get_code(out_error), SimlinErrorCode::Generic);
        simlin_error_free(out_error);

        // NULL out_buffer.
        out_error = ptr::null_mut();
        simlin_project_serialize_json(
            proj,
            SimlinJsonFormat::Native as u32,
            false,
            ptr::null_mut(),
            &mut out_len,
            &mut out_error,
        );
        assert!(!out_error.is_null(), "expected error for NULL out_buffer");
        assert_eq!(simlin_error_get_code(out_error), SimlinErrorCode::Generic);
        simlin_error_free(out_error);

        // NULL out_len.
        out_error = ptr::null_mut();
        simlin_project_serialize_json(
            proj,
            SimlinJsonFormat::Native as u32,
            false,
            &mut out_buffer,
            ptr::null_mut(),
            &mut out_error,
        );
        assert!(!out_error.is_null(), "expected error for NULL out_len");
        assert_eq!(simlin_error_get_code(out_error), SimlinErrorCode::Generic);
        simlin_error_free(out_error);

        simlin_project_unref(proj);
    }
}

#[test]
fn test_project_serialize_json_invalid_format() {
    unsafe {
        let datamodel = TestProject::new("test_invalid_format").build_datamodel();
        let proj = open_project_from_datamodel(&datamodel);
        assert!(!proj.is_null());

        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;
        let mut err: *mut SimlinError = ptr::null_mut();

        simlin_project_serialize_json(
            proj,
            9999, // Invalid format discriminant
            false,
            &mut out_buffer,
            &mut out_len,
            &mut err,
        );

        assert!(
            out_buffer.is_null(),
            "expected null buffer for invalid format"
        );
        assert_eq!(out_len, 0, "expected zero length for invalid format");
        assert!(!err.is_null(), "expected error for invalid format");

        // Verify error message mentions invalid format
        let msg_ptr = simlin_error_get_message(err);
        assert!(!msg_ptr.is_null());
        let msg = CStr::from_ptr(msg_ptr).to_str().unwrap();
        assert!(
            msg.contains("invalid JSON format discriminant"),
            "error message should mention invalid format: {}",
            msg
        );

        simlin_error_free(err);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_project_serialize_json_native() {
    let datamodel = TestProject::new("json_native").build_datamodel();
    let proj = open_project_from_datamodel(&datamodel);

    unsafe {
        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;
        let mut out_error: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_json(
            proj,
            SimlinJsonFormat::Native as u32,
            false,
            &mut out_buffer,
            &mut out_len,
            &mut out_error,
        );

        assert!(out_error.is_null(), "expected no error serializing json");
        assert!(!out_buffer.is_null(), "expected JSON buffer");

        let slice = std::slice::from_raw_parts(out_buffer, out_len);
        let json_str = std::str::from_utf8(slice).expect("valid utf-8 JSON");

        let actual: Value = serde_json::from_str(json_str).expect("parsed json");
        let expected_project: simlin_formats::json::Project = datamodel.clone().into();
        let expected = serde_json::to_value(expected_project).unwrap();

        assert_eq!(actual, expected);

        simlin_free(out_buffer);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_project_serialize_json_sdai() {
    let datamodel = TestProject::new("json_sdai").build_datamodel();
    let proj = open_project_from_datamodel(&datamodel);

    unsafe {
        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;
        let mut out_error: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_json(
            proj,
            SimlinJsonFormat::Sdai as u32,
            false,
            &mut out_buffer,
            &mut out_len,
            &mut out_error,
        );

        assert!(out_error.is_null(), "expected no error serializing sdai");
        assert!(!out_buffer.is_null(), "expected SDAI JSON buffer");

        let slice = std::slice::from_raw_parts(out_buffer, out_len);
        let json_str = std::str::from_utf8(slice).expect("valid utf-8 SDAI JSON");

        let actual: Value = serde_json::from_str(json_str).expect("parsed json");
        let expected_model: simlin_formats::json_sdai::SdaiModel = datamodel.clone().into();
        let expected = serde_json::to_value(expected_model).unwrap();

        assert_eq!(actual, expected);

        simlin_free(out_buffer);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_export_xmile() {
    // Load a project from protobuf first (hard failure, not a skip -- GH #897).
    let pb_path = std::path::Path::new("testdata/SIR_project.pb");
    let data = std::fs::read(pb_path).expect("SIR_project.pb fixture must exist");

    unsafe {
        // Open project
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(
            data.as_ptr(),
            data.len(),
            &mut err as *mut *mut SimlinError,
        );
        expect_no_error(err, "project open");
        assert!(!proj.is_null());

        // Export to XMILE
        let mut output: *mut u8 = std::ptr::null_mut();
        let mut output_len: usize = 0;
        err = ptr::null_mut();
        simlin_project_serialize_xmile(
            proj,
            &mut output as *mut *mut u8,
            &mut output_len as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        expect_no_error(err, "project_serialize_xmile");
        assert!(!output.is_null());
        assert!(output_len > 0);

        // Verify the output is valid XMILE by trying to parse it
        let xmile_data = std::slice::from_raw_parts(output, output_len);
        let xmile_str = std::str::from_utf8(xmile_data).unwrap();
        assert!(xmile_str.contains("<?xml"));
        assert!(xmile_str.contains("<xmile"));

        // Clean up
        simlin_free(output);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_export_null_project() {
    unsafe {
        let mut output: *mut u8 = std::ptr::null_mut();
        let mut output_len: usize = 0;
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_xmile(
            std::ptr::null_mut(),
            &mut output as *mut *mut u8,
            &mut output_len as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null(), "Expected an error but got success");
        simlin_error_free(err);
        assert!(output.is_null());
    }
}

#[test]
fn test_project_serialize() {
    // Create a project with some content
    let test_project = TestProject::new("test_serialize")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("population", "100", &["births"], &["deaths"], None)
        .flow("births", "population * birth_rate", None)
        .flow("deaths", "population * death_rate", None)
        .aux("birth_rate", "0.02", None)
        .aux("death_rate", "0.01", None);

    let datamodel_project = test_project.build_datamodel();
    let original_pb = engine_serde::serialize(&datamodel_project).unwrap();

    let buf = original_pb.encode_to_vec();

    unsafe {
        // Open the project
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(
            buf.as_ptr(),
            buf.len(),
            &mut err as *mut *mut SimlinError,
        );
        expect_no_error(err, "project open");
        assert!(!proj.is_null());

        // Serialize it back out
        let mut output: *mut u8 = std::ptr::null_mut();
        let mut output_len: usize = 0;
        err = ptr::null_mut();
        simlin_project_serialize_protobuf(
            proj,
            &mut output as *mut *mut u8,
            &mut output_len as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert!(!output.is_null());
        assert!(output_len > 0);

        // Verify we can open the serialized project
        let proj2 = simlin_project_open_protobuf(output, output_len, &mut err);
        assert!(!proj2.is_null());
        // Get models and create simulations from both projects and verify they work identically
        let mut err_get_model1: *mut SimlinError = ptr::null_mut();
        let model1 = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model1 as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model1, "get_model");
        err = ptr::null_mut();
        let model2 =
            simlin_project_get_model(proj2, ptr::null(), &mut err as *mut *mut SimlinError);
        assert!(!model1.is_null());
        assert!(err.is_null());
        assert!(!model2.is_null());

        err = ptr::null_mut();
        let sim1 = simlin_sim_new(model1, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        err = ptr::null_mut();
        let sim2 = simlin_sim_new(model2, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!sim1.is_null());
        assert!(!sim2.is_null());

        // Run both simulations
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim1, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim2, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        // Check they have same number of variables and steps
        let mut var_count1: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_var_count(
            model1,
            0,
            ptr::null(),
            &mut var_count1 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        let mut var_count2: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_var_count(
            model2,
            0,
            ptr::null(),
            &mut var_count2 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert_eq!(var_count1, var_count2);

        let mut step_count1: usize = 0;
        err = ptr::null_mut();
        simlin_sim_get_stepcount(
            sim1,
            &mut step_count1 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        let mut step_count2: usize = 0;
        err = ptr::null_mut();
        simlin_sim_get_stepcount(
            sim2,
            &mut step_count2 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert_eq!(step_count1, step_count2);

        // Clean up
        simlin_free(output);
        simlin_sim_unref(sim1);
        simlin_sim_unref(sim2);
        simlin_model_unref(model1);
        simlin_model_unref(model2);
        simlin_project_unref(proj);
        simlin_project_unref(proj2);
    }
}

#[test]
fn test_project_serialize_with_ltm() {
    // Create a project with a loop
    let test_project = TestProject::new("test_serialize_ltm")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("stock", "100", &["inflow"], &[], None)
        .flow("inflow", "stock * 0.1", None);

    let datamodel_project = test_project.build_datamodel();
    let original_pb = engine_serde::serialize(&datamodel_project).unwrap();

    let buf = original_pb.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(!proj.is_null());

        let mut output: *mut u8 = std::ptr::null_mut();
        let mut output_len: usize = 0;
        err = ptr::null_mut();
        simlin_project_serialize_protobuf(
            proj,
            &mut output as *mut *mut u8,
            &mut output_len as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        // Open the serialized project
        let proj2 = simlin_project_open_protobuf(output, output_len, &mut err);
        assert!(!proj2.is_null());

        // Create sims from both
        let mut err_get_model1: *mut SimlinError = ptr::null_mut();
        let model1 = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model1 as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model1, "get_model");
        err = ptr::null_mut();
        let model2 =
            simlin_project_get_model(proj2, ptr::null(), &mut err as *mut *mut SimlinError);
        assert!(!model1.is_null());
        assert!(err.is_null());
        assert!(!model2.is_null());

        err = ptr::null_mut();
        let sim1 = simlin_sim_new(model1, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        err = ptr::null_mut();
        let sim2 = simlin_sim_new(model2, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());

        // Run both
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim1, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim2, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());

        // A run adds nothing to its model.
        let mut var_count1: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_var_count(
            model1,
            0,
            ptr::null(),
            &mut var_count1 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        let mut var_count2: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_var_count(
            model2,
            0,
            ptr::null(),
            &mut var_count2 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert_eq!(
            var_count1, var_count2,
            "Models from serialized projects should have same variable count"
        );

        // Clean up
        simlin_free(output);
        simlin_sim_unref(sim1);
        simlin_sim_unref(sim2);
        simlin_model_unref(model1);
        simlin_model_unref(model2);
        simlin_project_unref(proj);
        simlin_project_unref(proj2);
    }
}

#[test]
fn test_project_serialize_null_safety() {
    unsafe {
        // Test with null project
        let mut output: *mut u8 = std::ptr::null_mut();
        let mut output_len: usize = 0;
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_protobuf(
            ptr::null_mut(),
            &mut output as *mut *mut u8,
            &mut output_len as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null());
        simlin_error_free(err);
        assert!(output.is_null());

        // Test with null output pointer
        let project = simlin_formats::project_io::Project {
            name: "test".to_string(),
            sim_specs: MessageField::some(simlin_formats::project_io::SimSpecs {
                start: 0.0,
                stop: 10.0,
                dt: MessageField::some(simlin_formats::project_io::Dt {
                    value: 1.0,
                    is_reciprocal: false,
                }),
                save_step: MessageField::none(),
                sim_method: simlin_formats::project_io::SimMethod::Euler.into(),
                time_units: None,
            }),
            models: vec![simlin_formats::project_io::Model {
                name: "main".to_string(),
                variables: vec![],
                views: vec![],
                loop_metadata: vec![],
                groups: vec![],
                macro_spec: MessageField::none(),
                sim_specs: MessageField::none(),
            }],
            dimensions: vec![],
            units: vec![],
            source: MessageField::none(),
        };
        let buf = project.encode_to_vec();

        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(!proj.is_null());

        err = ptr::null_mut();
        simlin_project_serialize_protobuf(
            proj,
            ptr::null_mut(),
            &mut output_len as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null());
        simlin_error_free(err);
        // Test with null output_len pointer
        err = ptr::null_mut();
        simlin_project_serialize_protobuf(
            proj,
            &mut output as *mut *mut u8,
            ptr::null_mut(),
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null());
        simlin_error_free(err);
        simlin_project_unref(proj);
    }
}

// ── simlin_project_serialize_mdl ───────────────────────────────────────

/// Sorted variable idents of the named model, read straight off the
/// project's datamodel.
unsafe fn model_var_idents(proj: *mut SimlinProject, model_name: &str) -> Vec<String> {
    let dm = (*proj).datamodel.lock().unwrap();
    let model = dm
        .get_model(model_name)
        .unwrap_or_else(|| panic!("model '{model_name}' must exist"));
    let mut idents: Vec<String> = model
        .variables
        .iter()
        .map(|v| v.get_ident().to_string())
        .collect();
    idents.sort();
    idents
}

/// Number of elements in the named model's first stock-and-flow view (0 when
/// it has no view).
unsafe fn view_element_count(proj: *mut SimlinProject, model_name: &str) -> usize {
    let dm = (*proj).datamodel.lock().unwrap();
    let model = dm
        .get_model(model_name)
        .unwrap_or_else(|| panic!("model '{model_name}' must exist"));
    model
        .views
        .first()
        .map(|simlin_base::datamodel::View::StockFlow(sf)| sf.elements.len())
        .unwrap_or(0)
}

/// Serialize `proj` to MDL, asserting no hard error, and return the text
/// plus the (possibly NULL) collected-warnings handle for the caller to
/// inspect and free.
unsafe fn serialize_mdl_ok(proj: *mut SimlinProject) -> (String, *mut SimlinError) {
    let mut out_buffer: *mut u8 = ptr::null_mut();
    let mut out_len: usize = 0;
    let mut collected: *mut SimlinError = ptr::null_mut();
    let mut err: *mut SimlinError = ptr::null_mut();
    simlin_project_serialize_mdl(
        proj,
        &mut out_buffer,
        &mut out_len,
        &mut collected,
        &mut err,
    );
    expect_no_error(err, "serialize_mdl");
    assert!(!out_buffer.is_null(), "expected an MDL buffer");
    assert!(out_len > 0, "expected non-empty MDL text");
    let text = std::str::from_utf8(std::slice::from_raw_parts(out_buffer, out_len))
        .expect("MDL output must be UTF-8")
        .to_string();
    simlin_free(out_buffer);
    (text, collected)
}

/// A Vensim model with a sketch survives open -> serialize_mdl -> open: the
/// same variables are present and the view elements are carried through the
/// sketch section, so a caller round-tripping an `.mdl` through
/// `serialize_mdl` keeps its diagram.
#[test]
fn test_serialize_mdl_roundtrip_preserves_variables_and_sketch() {
    let data = std::fs::read("testdata/SIR.mdl").expect("SIR.mdl fixture must exist");

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_vensim(data.as_ptr(), data.len(), &mut err);
        expect_no_error(err, "open_vensim(SIR.mdl)");
        assert!(!proj.is_null());

        let original_vars = model_var_idents(proj, "main");
        let original_elements = view_element_count(proj, "main");
        assert!(
            original_elements > 0,
            "the SIR.mdl fixture must carry a sketch for this test to be meaningful"
        );

        let (mdl_text, collected) = serialize_mdl_ok(proj);
        assert!(
            collected.is_null(),
            "the SIR model uses no lossy constructs, so no export warnings are expected"
        );
        // A `10,<uid>,<name>,...` line is a sketch VARIABLE element (the writer
        // emits the sketch header even for a model with no view, so the
        // header alone would prove nothing).
        assert!(
            mdl_text.lines().any(|l| l.starts_with("10,")),
            "MDL output must carry sketch elements for the view"
        );

        err = ptr::null_mut();
        let proj2 = simlin_project_open_vensim(mdl_text.as_ptr(), mdl_text.len(), &mut err);
        expect_no_error(err, "re-open serialized MDL");
        assert!(!proj2.is_null());

        assert_eq!(
            model_var_idents(proj2, "main"),
            original_vars,
            "round-tripped model must contain the same variables"
        );
        assert_eq!(
            view_element_count(proj2, "main"),
            original_elements,
            "round-tripped model must contain the same view elements"
        );

        simlin_project_unref(proj2);
        simlin_project_unref(proj);
    }
}

/// A construct MDL cannot represent losslessly (a non-negative stock) is
/// exported anyway, and the degradation is reported as a Warning-severity
/// detail on the collected-errors channel -- not as a hard error, so the
/// output buffer is still produced.
#[test]
fn test_serialize_mdl_reports_lossiness_warnings_non_fatally() {
    let datamodel = TestProject::new("mdl_warn")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock_with_options(
            "reservoir",
            "100",
            &["inflow"],
            &[],
            None,
            "",
            true,
            false,
            simlin_base::datamodel::Visibility::Private,
            None,
        )
        .flow("inflow", "1", None)
        .build_datamodel();
    let proj = open_project_from_datamodel(&datamodel);

    unsafe {
        let (mdl_text, collected) = serialize_mdl_ok(proj);
        assert!(
            mdl_text.contains("reservoir"),
            "export must still emit the degraded variable"
        );
        assert!(
            !collected.is_null(),
            "expected the dropped non-negative flag to be reported as a warning"
        );

        let count = simlin_error_get_detail_count(collected);
        assert_eq!(count, 1, "exactly one lossy construct in this model");
        let detail = &*simlin_error_get_detail(collected, 0);
        assert_eq!(detail.severity, SimlinErrorSeverity::Warning);
        assert_eq!(detail.kind, SimlinErrorKind::Model);
        assert_eq!(detail.code, SimlinErrorCode::Generic);
        assert!(!detail.message.is_null(), "warning must carry a message");
        let message = CStr::from_ptr(detail.message).to_str().unwrap();
        assert!(
            message.contains("reservoir") && message.contains("non-negative"),
            "warning must name the variable and the dropped construct: {message}"
        );
        assert!(!detail.details.is_null(), "warning must carry bare details");
        let details = CStr::from_ptr(detail.details).to_str().unwrap();
        assert!(
            details.contains("reservoir"),
            "bare reason must name the variable: {details}"
        );
        // The aggregate's top-level code mirrors its first detail.
        assert_eq!(simlin_error_get_code(collected), SimlinErrorCode::Generic);
        simlin_error_free(collected);

        // A caller that passes NULL for the warnings channel still gets the text.
        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_mdl(
            proj,
            &mut out_buffer,
            &mut out_len,
            ptr::null_mut(),
            &mut err,
        );
        expect_no_error(err, "serialize_mdl with NULL warnings channel");
        assert!(!out_buffer.is_null() && out_len > 0);
        simlin_free(out_buffer);

        simlin_project_unref(proj);
    }
}

/// A project MDL cannot express at all (two ordinary models) is a hard
/// failure: `out_error` is set, and no buffer or warnings handle is produced.
#[test]
fn test_serialize_mdl_hard_error_for_multi_model_project() {
    let mut datamodel = TestProject::new("mdl_multi")
        .aux("a", "1", None)
        .build_datamodel();
    datamodel.models.push(simlin_base::datamodel::Model {
        name: "second".to_string(),
        sim_specs: None,
        variables: vec![].into(),
        views: vec![],
        loop_metadata: vec![],
        groups: vec![],
        macro_spec: None,
    });
    let proj = open_project_from_datamodel(&datamodel);

    unsafe {
        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;
        let mut collected: *mut SimlinError = ptr::null_mut();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_mdl(
            proj,
            &mut out_buffer,
            &mut out_len,
            &mut collected,
            &mut err,
        );
        assert!(
            !err.is_null(),
            "expected a hard error for a two-model project"
        );
        let msg = CStr::from_ptr(simlin_error_get_message(err))
            .to_str()
            .unwrap()
            .to_string();
        assert!(
            msg.contains("single model"),
            "error must explain the MDL single-model limit: {msg}"
        );
        simlin_error_free(err);
        assert!(out_buffer.is_null(), "no buffer on hard failure");
        assert_eq!(out_len, 0);
        assert!(collected.is_null(), "no warnings handle on hard failure");

        simlin_project_unref(proj);
    }
}

/// Every NULL-able pointer position on `simlin_project_serialize_mdl`: the
/// project handle and the two required out-parameters each reject with
/// `Generic` rather than dereferencing (`out_collected_errors` is optional
/// and covered by the warnings test above).
#[test]
fn test_serialize_mdl_null_safety() {
    let datamodel = TestProject::new("mdl_null").build_datamodel();
    let proj = open_project_from_datamodel(&datamodel);

    unsafe {
        let mut out_buffer: *mut u8 = ptr::null_mut();
        let mut out_len: usize = 0;
        let mut collected: *mut SimlinError = ptr::null_mut();

        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_serialize_mdl(
            ptr::null_mut(),
            &mut out_buffer,
            &mut out_len,
            &mut collected,
            &mut err,
        );
        expect_error_code(err, SimlinErrorCode::Generic, "NULL project");
        assert!(collected.is_null());

        err = ptr::null_mut();
        simlin_project_serialize_mdl(
            proj,
            ptr::null_mut(),
            &mut out_len,
            &mut collected,
            &mut err,
        );
        expect_error_code(err, SimlinErrorCode::Generic, "NULL out_buffer");

        err = ptr::null_mut();
        simlin_project_serialize_mdl(
            proj,
            &mut out_buffer,
            ptr::null_mut(),
            &mut collected,
            &mut err,
        );
        expect_error_code(err, SimlinErrorCode::Generic, "NULL out_len");
        assert!(out_buffer.is_null());

        simlin_project_unref(proj);
    }
}

// ── simlin_project_save_into ───────────────────────────────────────────

/// Saves `proj` into `original`, and returns the bytes and the reasons that are
/// given, or the error's code. `data_dir` is the directory of a file's data.
unsafe fn save_into(
    proj: *mut SimlinProject,
    format: u32,
    original: &[u8],
    data_dir: Option<&[u8]>,
) -> Result<(String, Vec<String>), SimlinErrorCode> {
    let (mut buffer, mut len) = (ptr::null_mut(), 0);
    let (mut collected, mut err) = (ptr::null_mut(), ptr::null_mut());
    simlin_project_save_into(
        proj,
        format,
        original.as_ptr(),
        original.len(),
        data_dir.map_or(ptr::null(), <[u8]>::as_ptr),
        data_dir.map_or(0, <[u8]>::len),
        &mut buffer,
        &mut len,
        &mut collected,
        &mut err,
    );
    if !err.is_null() {
        assert!(buffer.is_null() && collected.is_null());
        let code = simlin_error_get_code(err);
        simlin_error_free(err);
        return Err(code);
    }
    let text = std::str::from_utf8(std::slice::from_raw_parts(buffer, len)).unwrap();
    let text = text.to_string();
    simlin_free(buffer);
    let mut said = Vec::new();
    let prefix = match format == SimlinSaveFormat::Mdl as u32 {
        true => "MDL export: ",
        false => "XMILE export: ",
    };
    if !collected.is_null() {
        for i in 0..simlin_error_get_detail_count(collected) {
            let detail = &*simlin_error_get_detail(collected, i);
            assert_eq!(detail.severity, SimlinErrorSeverity::Warning);
            let message = CStr::from_ptr(detail.message).to_str().unwrap();
            let reason = message.strip_prefix(prefix).expect(message);
            // What the file lost is told by its kind from what it still says.
            let anew = reason.starts_with("the file was written anew");
            assert_eq!(detail.kind == SimlinErrorKind::Project, anew, "{reason}");
            said.push(reason.to_string());
        }
        simlin_error_free(collected);
    }
    Ok((text, said))
}

/// Makes one edit to the main model.
unsafe fn edit(proj: *mut SimlinProject, op: &str) {
    let patch = format!(r#"{{"models": [{{"name": "main", "ops": [{op}]}}]}}"#);
    let (mut collected, mut err) = (ptr::null_mut(), ptr::null_mut());
    let allow_errors = true;
    simlin_project_apply_patch(
        proj,
        patch.as_ptr(),
        patch.len(),
        false,
        allow_errors,
        &mut collected,
        &mut err,
    );
    expect_no_error(err, &patch);
    if !collected.is_null() {
        simlin_error_free(collected);
    }
}

/// A file with a text box and a page that shows `b`: unedited it is the same bytes,
/// an edit changes its one line, a deleted variable is told of, and bytes that no
/// project opens from are replaced, which is told too.
#[test]
fn test_save_into_changes_only_what_was_edited() {
    let text = r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
<model><variables>
<aux name="a"><eqn>1</eqn></aux>
<aux name="b"><eqn>2</eqn></aux>
</variables>
<views><view type="interface"><graph><plot><entity name="b"/></plot></graph></view></views>
</model></xmile>"#;
    let xmile = SimlinSaveFormat::Xmile as u32;
    unsafe {
        let mut err = ptr::null_mut();
        let proj = simlin_project_open_xmile(text.as_ptr(), text.len(), &mut err);
        expect_no_error(err, "open");
        let none = Vec::<String>::new;
        let saved = save_into(proj, xmile, text.as_bytes(), None);
        assert_eq!(saved, Ok((text.to_string(), none())));

        edit(
            proj,
            r#"{"type": "setEquation", "payload": {"ident": "a", "equation": "3"}}"#,
        );
        let edited = text.replace("<eqn>1</eqn>", "<eqn>3</eqn>");
        let saved = save_into(proj, xmile, text.as_bytes(), None);
        assert_eq!(saved, Ok((edited.clone(), none())));

        edit(
            proj,
            r#"{"type": "deleteVariable", "payload": {"ident": "b"}}"#,
        );
        let (saved, said) = save_into(proj, xmile, edited.as_bytes(), None).unwrap();
        let without = edited.replace("<aux name=\"b\"><eqn>2</eqn></aux>\n", "");
        assert_eq!(saved, without);
        let left = "the model has no 'b' any more, and 1 graph in the file still names it";
        assert_eq!(said, [left]);

        let (saved, said) = save_into(proj, xmile, b"\xff\xfe", None).unwrap();
        assert!(saved.contains("<vendor>Simlin</vendor>"));
        assert!(
            said[0].starts_with("the file was written anew, because"),
            "{said:?}"
        );

        // It is a file's own format that a project is saved into.
        for format in [
            SimlinSaveFormat::Json as u32,
            SimlinSaveFormat::JsonSdai as u32,
            SimlinSaveFormat::Protobuf as u32,
            99,
        ] {
            let refused = save_into(proj, format, text.as_bytes(), None);
            assert_eq!(refused, Err(SimlinErrorCode::Generic));
        }
        let refused = save_into(ptr::null_mut(), xmile, text.as_bytes(), None);
        assert_eq!(refused, Err(SimlinErrorCode::Generic));
        simlin_project_unref(proj);
    }
}

/// World3, with its 29 comments and 7 sliders: an edit changes its one line.
#[test]
fn test_save_into_a_vensim_file_changes_only_what_was_edited() {
    let text = std::fs::read_to_string("../../test/metasd/WRLD3-03/wrld3-03.mdl").unwrap();
    let mdl = SimlinSaveFormat::Mdl as u32;
    unsafe {
        let mut err = ptr::null_mut();
        let proj = simlin_project_open_vensim(text.as_ptr(), text.len(), &mut err);
        expect_no_error(err, "open");
        let set = r#"{"type": "setEquation",
            "payload": {"ident": "technology_development_delay", "equation": "25"}}"#;
        edit(proj, set);
        let was = "technology development delay  = 20";
        assert_eq!(text.matches(was).count(), 1);
        let edited = text.replace(was, "technology development delay  = 25");
        let (saved, said) = save_into(proj, mdl, text.as_bytes(), None).unwrap();
        assert_eq!(said, Vec::<String>::new());
        assert!(saved == edited, "the save changed more than the one line");
        simlin_project_unref(proj);
    }
}

/// A Vensim file that reads its data from other files is saved into with the
/// directory it was opened with. Without it the file does not read, so it is written
/// anew, which is told; and a directory that is no text is refused.
#[cfg(feature = "file_io")]
#[test]
fn test_save_into_a_vensim_file_reads_its_data() {
    let dir = "../../test/sdeverywhere/models/directconst";
    let text = std::fs::read_to_string(format!("{dir}/directconst.mdl")).unwrap();
    let mdl = SimlinSaveFormat::Mdl as u32;
    unsafe {
        let mut err = ptr::null_mut();
        let proj = simlin_project_open_vensim_with_data(
            text.as_ptr(),
            text.len(),
            dir.as_ptr(),
            dir.len(),
            &mut err,
        );
        expect_no_error(err, "open");
        edit(
            proj,
            r#"{"type": "setEquation", "payload": {"ident": "a", "equation": "7"}}"#,
        );
        let (saved, said) = save_into(proj, mdl, text.as_bytes(), Some(dir.as_bytes())).unwrap();
        let data = "GET DIRECT CONSTANTS(\n    'data/a.csv',\n    ',',\n    'B2'\n  )";
        assert_eq!(text.matches(data).count(), 1);
        assert_eq!(saved, text.replace(data, "7"));
        let told = "'a' was read from other files, and has the numbers that were there in its \
                    own equation now";
        assert_eq!(said, [told]);
        let (_, said) = save_into(proj, mdl, text.as_bytes(), None).unwrap();
        assert!(said[0].starts_with("the file was written anew"), "{said:?}");
        let refused = save_into(proj, mdl, text.as_bytes(), Some(b"\xff"));
        assert_eq!(refused, Err(SimlinErrorCode::Generic));
        simlin_project_unref(proj);
    }
}

/// Every pointer that must not be NULL is refused when it is; the warnings may be.
#[test]
fn test_save_into_null_safety() {
    let proj = open_project_from_datamodel(&TestProject::new("null").build_datamodel());
    let text = b"<xmile/>";
    let xmile = SimlinSaveFormat::Xmile as u32;
    unsafe {
        let (mut buffer, mut len, mut err) = (ptr::null_mut(), 0, ptr::null_mut());
        let none = ptr::null_mut();
        for missing in 0..4 {
            let original = if missing == 0 {
                ptr::null()
            } else {
                text.as_ptr()
            };
            let out_buffer: *mut *mut u8 = if missing == 1 {
                ptr::null_mut()
            } else {
                &mut buffer
            };
            let out_len: *mut usize = if missing == 2 {
                ptr::null_mut()
            } else {
                &mut len
            };
            let dir = ptr::null();
            simlin_project_save_into(
                proj, xmile, original, 8, dir, 0, out_buffer, out_len, none, &mut err,
            );
            if missing < 3 {
                expect_error_code(err, SimlinErrorCode::Generic, "a NULL pointer");
                err = ptr::null_mut();
            }
        }
        expect_no_error(err, "save_into with no place for warnings");
        simlin_free(buffer);
        simlin_project_unref(proj);
    }
}

// ── simlin_project_check_save ──────────────────────────────────────────

/// A variable over `dim` that defines only two of its three elements, the two
/// `sub` holds. MDL has no spelling for the third, undefined element, so the
/// save reads back over `sub` and has no series for `c`.
fn some_elements_defined() -> *mut SimlinProject {
    let datamodel = TestProject::new("check_some_elements")
        .with_sim_time(0.0, 4.0, 1.0)
        .named_dimension("dim", &["a", "b", "c"])
        .named_dimension("sub", &["a", "b"])
        .array_with_ranges("demands[dim]", vec![("a", "10"), ("b", "6")])
        .build_datamodel();
    open_project_from_datamodel(&datamodel)
}

#[test]
fn test_check_save_names_each_change_as_an_error_detail() {
    unsafe {
        let proj = some_elements_defined();
        let mut changes: *mut SimlinError = ptr::null_mut();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            ptr::null(),
            0,
            &mut changes,
            &mut err,
        );
        expect_no_error(err, "check_save");
        assert!(!changes.is_null(), "the MDL save changes the model");
        assert_eq!(
            CStr::from_ptr(simlin_error_get_message(changes)).to_str(),
            Ok("Saving as Vensim MDL changes what this model means in one way")
        );
        assert_eq!(simlin_error_get_detail_count(changes), 1);
        let detail = &*simlin_error_get_detail(changes, 0);
        // The save has no series for c: its results change.
        assert_eq!(detail.severity, SimlinErrorSeverity::Error);
        assert_eq!(detail.kind, SimlinErrorKind::Variable);
        assert_eq!(detail.code, SimlinErrorCode::Generic);
        let reason = CStr::from_ptr(detail.details).to_str().unwrap();
        assert_eq!(reason, "'demands' is defined over sub, not dim");
        assert_eq!(
            CStr::from_ptr(detail.message).to_str().unwrap(),
            format!("Vensim MDL save: {reason}")
        );
        assert_eq!(CStr::from_ptr(detail.variable_name).to_str(), Ok("demands"));
        assert_eq!(CStr::from_ptr(detail.model_name).to_str(), Ok("main"));
        simlin_error_free(changes);

        // XMILE, JSON and protobuf name the dimension, so they keep the model.
        for format in [
            SimlinSaveFormat::Xmile,
            SimlinSaveFormat::Json,
            SimlinSaveFormat::Protobuf,
        ] {
            let mut changes: *mut SimlinError = ptr::NonNull::dangling().as_ptr();
            let mut err: *mut SimlinError = ptr::null_mut();
            simlin_project_check_save(proj, format as u32, ptr::null(), 0, &mut changes, &mut err);
            expect_no_error(err, "check_save");
            assert!(changes.is_null(), "a save that keeps the model leaves NULL");
        }
        simlin_project_unref(proj);
    }
}

#[test]
fn test_check_save_fails_for_a_format_that_cannot_hold_the_project() {
    let mut datamodel = TestProject::new("check_multi")
        .aux("a", "1", None)
        .build_datamodel();
    datamodel.models.push(simlin_base::datamodel::Model {
        name: "second".to_string(),
        sim_specs: None,
        variables: vec![].into(),
        views: vec![],
        loop_metadata: vec![],
        groups: vec![],
        macro_spec: None,
    });
    let proj = open_project_from_datamodel(&datamodel);
    unsafe {
        let mut changes: *mut SimlinError = ptr::NonNull::dangling().as_ptr();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            ptr::null(),
            0,
            &mut changes,
            &mut err,
        );
        assert!(!err.is_null(), "MDL holds one model");
        let message = CStr::from_ptr(simlin_error_get_message(err))
            .to_str()
            .unwrap()
            .to_string();
        assert!(
            message.starts_with("Vensim MDL cannot hold this project"),
            "{message}"
        );
        simlin_error_free(err);
        assert!(changes.is_null(), "a failed check leaves no changes");
        simlin_project_unref(proj);
    }
}

/// A pulse after FINAL TIME, which MDL writes as another pulse.
const A_LATE_PULSE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>v</vendor><product version="1">p</product></header>
<sim_specs><start>0</start><stop>5</stop><dt>1</dt></sim_specs>
<model><variables><aux name="p"><eqn>PULSE(20, 20, 0)</eqn></aux></variables></model></xmile>"#;

#[test]
fn test_check_save_names_a_change_the_run_does_not_show_as_a_warning() {
    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_xmile(A_LATE_PULSE.as_ptr(), A_LATE_PULSE.len(), &mut err);
        expect_no_error(err, "open_xmile");
        let mut changes: *mut SimlinError = ptr::null_mut();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            ptr::null(),
            0,
            &mut changes,
            &mut err,
        );
        expect_no_error(err, "check_save");
        assert!(!changes.is_null(), "the MDL save writes another pulse");
        assert_eq!(simlin_error_get_detail_count(changes), 1);
        let detail = &*simlin_error_get_detail(changes, 0);
        assert_eq!(detail.severity, SimlinErrorSeverity::Warning);
        assert_eq!(CStr::from_ptr(detail.variable_name).to_str(), Ok("p"));
        let reason = CStr::from_ptr(detail.details).to_str().unwrap();
        assert!(reason.ends_with(", not as 'pulse(20, 20, 0)'"), "{reason}");
        simlin_error_free(changes);
        simlin_project_unref(proj);
    }
}

/// A stock and its outflow marked non-negative, the stock far above zero for
/// the whole run. MDL has no such marking.
const A_NON_NEGATIVE_STOCK: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>v</vendor><product version="1">p</product></header>
<sim_specs><start>0</start><stop>5</stop><dt>1</dt></sim_specs>
<model><variables>
<stock name="s"><eqn>100</eqn><outflow>drain</outflow><non_negative/></stock>
<flow name="drain"><eqn>1</eqn><non_negative/></flow>
</variables></model></xmile>"#;

/// The engine does not enforce a non-negative marking, so its runs of the
/// model and of the save are the same, and the marking's loss is an error all
/// the same: no run of the engine shows whether the marking binds.
#[test]
fn test_check_save_grades_a_lost_non_negative_marking_as_an_error() {
    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_xmile(
            A_NON_NEGATIVE_STOCK.as_ptr(),
            A_NON_NEGATIVE_STOCK.len(),
            &mut err,
        );
        expect_no_error(err, "open_xmile");
        let mut changes: *mut SimlinError = ptr::null_mut();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            ptr::null(),
            0,
            &mut changes,
            &mut err,
        );
        expect_no_error(err, "check_save");
        assert!(!changes.is_null(), "MDL drops the marking");
        assert_eq!(simlin_error_get_detail_count(changes), 2);
        for (i, variable) in ["drain", "s"].into_iter().enumerate() {
            let detail = &*simlin_error_get_detail(changes, i);
            assert_eq!(detail.severity, SimlinErrorSeverity::Error);
            assert_eq!(CStr::from_ptr(detail.variable_name).to_str(), Ok(variable));
            assert_eq!(
                CStr::from_ptr(detail.details).to_str().unwrap(),
                format!("'{variable}' is no longer non-negative")
            );
        }
        simlin_error_free(changes);
        simlin_project_unref(proj);
    }
}

/// With `file_io` (on for this crate's tests), the check reads an MDL save
/// back with the data dir the project was opened with.
#[cfg(feature = "file_io")]
#[test]
fn test_check_save_reads_an_mdl_save_back_with_the_data_dir() {
    let path = "../../test/test-models/tests/get_data/test_get_data.mdl";
    let mdl = std::fs::read_to_string(path).unwrap();
    let dir = "../../test/test-models/tests/get_data";
    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_vensim_with_data(
            mdl.as_ptr(),
            mdl.len(),
            dir.as_ptr(),
            dir.len(),
            &mut err,
        );
        expect_no_error(err, "open_vensim_with_data");

        let mut changes: *mut SimlinError = ptr::NonNull::dangling().as_ptr();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            dir.as_ptr(),
            dir.len(),
            &mut changes,
            &mut err,
        );
        expect_no_error(err, "check_save with the data dir");
        assert!(changes.is_null(), "with its data, the save keeps the model");

        let mut changes: *mut SimlinError = ptr::null_mut();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            ptr::null(),
            0,
            &mut changes,
            &mut err,
        );
        expect_no_error(err, "check_save without the data dir");
        assert_eq!(simlin_error_get_detail_count(changes), 1);
        let detail = &*simlin_error_get_detail(changes, 0);
        let reason = CStr::from_ptr(detail.details).to_str().unwrap();
        assert!(
            reason.starts_with("the save does not read back: "),
            "{reason}"
        );
        simlin_error_free(changes);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_check_save_refuses_a_data_dir_that_is_not_utf8() {
    unsafe {
        let proj = some_elements_defined();
        let bad = [0xffu8, 0xfe];
        let mut changes: *mut SimlinError = ptr::NonNull::dangling().as_ptr();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            bad.as_ptr(),
            bad.len(),
            &mut changes,
            &mut err,
        );
        expect_error_code(
            err,
            SimlinErrorCode::Generic,
            "a data_dir that is not UTF-8",
        );
        assert!(changes.is_null());
        simlin_project_unref(proj);
    }
}

#[test]
fn test_check_save_null_safety_and_bad_format() {
    unsafe {
        let proj = some_elements_defined();

        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            proj,
            SimlinSaveFormat::Mdl as u32,
            ptr::null(),
            0,
            ptr::null_mut(),
            &mut err,
        );
        expect_error_code(err, SimlinErrorCode::Generic, "NULL out_changes");

        let mut changes: *mut SimlinError = ptr::NonNull::dangling().as_ptr();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(proj, 99, ptr::null(), 0, &mut changes, &mut err);
        expect_error_code(err, SimlinErrorCode::Generic, "bad format");
        assert!(changes.is_null());

        let mut changes: *mut SimlinError = ptr::NonNull::dangling().as_ptr();
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_project_check_save(
            ptr::null_mut(),
            SimlinSaveFormat::Mdl as u32,
            ptr::null(),
            0,
            &mut changes,
            &mut err,
        );
        assert!(!err.is_null(), "a NULL project is an error");
        simlin_error_free(err);
        assert!(changes.is_null());

        simlin_project_unref(proj);
    }
}
