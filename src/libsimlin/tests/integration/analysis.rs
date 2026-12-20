// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::ptr;

use simlin::*;
use simlin_engine::test_common::TestProject;
use simlin_formats::buffa::Message;
use simlin_formats::serde as engine_serde;

use crate::common::expect_no_error;

#[test]
fn test_get_incoming_links() {
    // Create a project with a flow that depends on a rate and a stock using TestProject
    let test_project = TestProject::new("test")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("Stock", "100", &["flow"], &[], None)
        .flow("flow", "rate * Stock", None)
        .aux("rate", "0.5", None);

    // Build the datamodel and serialize to protobuf
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();

    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(
            buf.as_ptr(),
            buf.len(),
            &mut err as *mut *mut SimlinError,
        );
        expect_no_error(err, "project open");
        assert!(!proj.is_null());

        let mut err_get_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model, "get_model");
        assert!(!model.is_null());
        err = ptr::null_mut();
        let sim = simlin_sim_new(model, false, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!sim.is_null());

        // Test getting incoming links for the flow
        let flow_name = CString::new("flow").unwrap();

        // Test 1: Query the number of dependencies with max=0
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            flow_name.as_ptr(),
            ptr::null_mut(), // result can be null when max=0
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert_eq!(count, 2, "Expected 2 dependencies for flow when querying");

        // Test 2: Try with insufficient array size (should return error)
        let mut small_links: [*mut c_char; 1] = [ptr::null_mut(); 1];
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            flow_name.as_ptr(),
            small_links.as_mut_ptr(),
            1, // Only room for 1, but there are 2 dependencies
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null(), "Expected error when array too small");
        let code = simlin_error_get_code(err);
        assert_eq!(code, SimlinErrorCode::Generic);
        simlin_error_free(err);

        // Test 3: Proper usage - query then allocate
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            flow_name.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert_eq!(count, 2);

        // Allocate exact size needed
        let mut links = vec![ptr::null_mut::<c_char>(); count];
        let mut count2: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            flow_name.as_ptr(),
            links.as_mut_ptr(),
            count,
            &mut count2 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert_eq!(
            count2, count,
            "Should return same count when array is exact size"
        );

        // Collect the dependency names
        let mut dep_names = Vec::new();
        for link in links.iter().take(count2) {
            assert!(!link.is_null());
            let dep_name = CStr::from_ptr(*link).to_string_lossy().into_owned();
            dep_names.push(dep_name);
            simlin_free_string(*link);
        }

        // Check that we got both "rate" and "stock" (canonicalized to lowercase)
        assert!(
            dep_names.contains(&"rate".to_string()),
            "Missing 'rate' dependency"
        );
        assert!(
            dep_names.contains(&"stock".to_string()),
            "Missing 'stock' dependency"
        );

        // Test getting incoming links for rate (should have none since it's a constant)
        let rate_name = CString::new("rate").unwrap();
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            rate_name.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        // Should handle error gracefully
        assert_eq!(count, 0, "Expected 0 dependencies for rate");

        // Test getting incoming links for stock (initial value is constant, so no deps)
        let stock_name = CString::new("Stock").unwrap();
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            stock_name.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        // Should handle error gracefully
        assert_eq!(
            count, 0,
            "Expected 0 dependencies for Stock's initial value"
        );

        // Test error cases
        // Non-existent variable
        let nonexistent = CString::new("nonexistent").unwrap();
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            nonexistent.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null(), "Expected error for non-existent variable");
        let code = simlin_error_get_code(err);
        assert_eq!(code, SimlinErrorCode::DoesNotExist);
        simlin_error_free(err);

        // Null pointer checks
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            ptr::null_mut(),
            flow_name.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null(), "Expected error for null model");
        let code = simlin_error_get_code(err);
        assert_eq!(code, SimlinErrorCode::Generic);
        simlin_error_free(err);

        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            ptr::null(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(!err.is_null(), "Expected error for null var_name");
        let code = simlin_error_get_code(err);
        assert_eq!(code, SimlinErrorCode::Generic);
        simlin_error_free(err);

        // Test that result being null with max > 0 is an error
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            flow_name.as_ptr(),
            ptr::null_mut(),
            10,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(
            !err.is_null(),
            "Expected error for null result with max > 0"
        );
        let code = simlin_error_get_code(err);
        assert_eq!(code, SimlinErrorCode::Generic);
        simlin_error_free(err);

        // Clean up
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// The surface lists the variables of THIS model a variable reads, itself
/// and through its private helpers. A module-output read (`child.output`
/// resolved through an instance `child`) is a read of another model's
/// variable and lists nothing -- neither the composite nor the instance;
/// the diagram draws that link to the module box, this surface lists
/// variables. A flat aux literally named `child.output` (a Stella flat
/// export, opened as XMILE) with no module `child` is a variable of the
/// model and is listed. A module instance lists its input sources, the
/// parent-scope spelling `.driver` (resolved to `driver`) as the bare `k`.
#[test]
fn test_get_incoming_links_lists_variables_of_the_model_not_module_reads() {
    use simlin_base::datamodel;

    let incoming = |project: &datamodel::Project, var: &str| -> Vec<String> {
        let xmile = simlin_formats::to_xmile(project).unwrap();
        unsafe {
            let mut err: *mut SimlinError = ptr::null_mut();
            let proj = simlin_project_open_xmile(xmile.as_ptr(), xmile.len(), &mut err);
            expect_no_error(err, "project open");
            let model = simlin_project_get_model(proj, ptr::null(), &mut err);
            expect_no_error(err, "get model");

            let name = CString::new(var).unwrap();
            let mut count = 0;
            simlin_model_get_incoming_links(
                model,
                name.as_ptr(),
                ptr::null_mut(),
                0,
                &mut count,
                &mut err,
            );
            expect_no_error(err, "count incoming links");
            let mut links = vec![ptr::null_mut::<c_char>(); count];
            let mut written = 0;
            simlin_model_get_incoming_links(
                model,
                name.as_ptr(),
                links.as_mut_ptr(),
                count,
                &mut written,
                &mut err,
            );
            expect_no_error(err, "read incoming links");
            let names: Vec<String> = links
                .iter()
                .take(written)
                .map(|link| {
                    let name = CStr::from_ptr(*link).to_string_lossy().into_owned();
                    simlin_free_string(*link);
                    name
                })
                .collect();

            simlin_model_unref(model);
            simlin_project_unref(proj);
            names
        }
    };

    let module = |ident: &str| {
        datamodel::Variable::Module(datamodel::Module {
            ident: ident.to_string(),
            model_name: "child_model".to_string(),
            documentation: String::new(),
            units: None,
            references: vec![],
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        })
    };
    let child_model = datamodel::Model {
        name: "child_model".to_string(),
        sim_specs: None,
        variables: vec![datamodel::Variable::Aux(datamodel::Aux {
            ident: "output".to_string(),
            equation: datamodel::Equation::Scalar("42".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        })]
        .into(),
        views: vec![],
        loop_metadata: vec![],
        groups: vec![],
        macro_spec: None,
    };

    // A flat `child.output` aux and no module `child`: a local read, listed
    // (by its canonical name) beside the other local read.
    let flat = TestProject::new("flat")
        .aux("child.output", "99", None)
        .aux("k", "1", None)
        .aux("reader", "child.output + k", None)
        .build_datamodel();
    assert_eq!(
        incoming(&flat, "reader"),
        vec!["child\u{00B7}output".to_string(), "k".to_string()]
    );

    // A table that something is looked up in is read, as the diagram's sync
    // draws it, and so is what an equation in error, or none yet, names.
    let table = datamodel::GraphicalFunction {
        kind: datamodel::GraphicalFunctionKind::Continuous,
        x_points: None,
        y_points: vec![0.0, 1.0],
        x_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 1.0 },
        y_scale: datamodel::GraphicalFunctionScale { min: 0.0, max: 1.0 },
    };
    let looked_up = TestProject::new("looked_up")
        .aux_with_gf("t", "", table)
        .aux("k", "1", None)
        .aux("reader", "LOOKUP(t, k)", None)
        .aux("wrong", "nosuch(k) + t", None)
        .aux("typing", "k * (", None)
        .build_datamodel();
    assert_eq!(incoming(&looked_up, "reader"), ["k", "t"]);
    assert_eq!(incoming(&looked_up, "wrong"), ["k", "t"]);
    assert_eq!(incoming(&looked_up, "typing"), ["k"]);

    // The same spelling with a module `child`: a module-output read, listed
    // as nothing.
    let mut module_read = TestProject::new("module_read")
        .aux("k", "1", None)
        .aux("reader", "child.output + k", None)
        .build_datamodel();
    module_read.models[0].variables.push(module("child"));
    module_read.models.push(child_model.clone());
    assert_eq!(incoming(&module_read, "reader"), vec!["k".to_string()]);

    let mut only_module = TestProject::new("only_module")
        .aux("reader", "child.output", None)
        .build_datamodel();
    only_module.models[0].variables.push(module("child"));
    only_module.models.push(child_model);
    assert_eq!(incoming(&only_module, "reader"), Vec::<String>::new());

    // A module instance: its input sources, under either spelling XMILE
    // gives a `<connect from=..>`.
    let mut wired = TestProject::new("wired")
        .aux("driver", "2", None)
        .aux("k", "3", None)
        .build_datamodel();
    wired.models[0]
        .variables
        .push(datamodel::Variable::Module(datamodel::Module {
            ident: "m".to_string(),
            model_name: "sub".to_string(),
            documentation: String::new(),
            units: None,
            references: vec![
                datamodel::ModuleReference {
                    src: ".driver".to_string(),
                    dst: "m.inp".to_string(),
                },
                datamodel::ModuleReference {
                    src: "k".to_string(),
                    dst: "m.inp2".to_string(),
                },
            ],
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
    let port = |ident: &str| {
        datamodel::Variable::Aux(datamodel::Aux {
            ident: ident.to_string(),
            equation: datamodel::Equation::Scalar("1".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat {
                can_be_module_input: true,
                ..datamodel::Compat::default()
            },
        })
    };
    wired.models.push(datamodel::Model {
        name: "sub".to_string(),
        sim_specs: None,
        variables: vec![
            port("inp"),
            port("inp2"),
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "out".to_string(),
                equation: datamodel::Equation::Scalar("inp + inp2".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: None,
                compat: datamodel::Compat::default(),
            }),
        ]
        .into(),
        views: vec![],
        loop_metadata: vec![],
        groups: vec![],
        macro_spec: None,
    });
    assert_eq!(
        incoming(&wired, "m"),
        vec!["driver".to_string(), "k".to_string()]
    );
}

#[test]
fn test_get_incoming_links_with_private_variables() {
    // Test that private variables (starting with $⁚) are not exposed in incoming links
    // Create a model with a SMOOTH function which internally creates private variables
    let test_project = TestProject::new("test")
        .with_sim_time(0.0, 10.0, 1.0)
        .aux("input", "10", None)
        .aux("smooth_time", "3", None)
        // SMTH1 creates internal private variables like $⁚smoothed⁚0⁚smth1⁚output
        .aux("smoothed", "SMTH1(input, smooth_time)", None)
        // A variable that depends on the smoothed output
        .aux("result", "smoothed * 2", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(
            buf.as_ptr(),
            buf.len(),
            &mut err as *mut *mut SimlinError,
        );
        expect_no_error(err, "project open");
        assert!(!proj.is_null());

        let mut err_get_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model, "get_model");
        assert!(!model.is_null());

        // Test getting incoming links for 'smoothed' variable
        // It should show 'input' and 'smooth_time' as dependencies,
        // but NOT any private variables like $⁚smoothed⁚0⁚smooth⁚output
        let smoothed_name = CString::new("smoothed").unwrap();
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            smoothed_name.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        // Should handle error gracefully

        // Get the actual dependencies
        let mut links = vec![ptr::null_mut::<c_char>(); count];
        let mut count2: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            smoothed_name.as_ptr(),
            links.as_mut_ptr(),
            count,
            &mut count2 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        assert_eq!(count2, count);

        // Collect dependency names
        let mut dep_names = Vec::new();
        for link in links.iter().take(count2) {
            assert!(!link.is_null());
            let dep_name = CStr::from_ptr(*link).to_string_lossy().into_owned();
            dep_names.push(dep_name.clone());

            simlin_free_string(*link);
        }

        // Assert that no private variable is exposed
        for dep_name in &dep_names {
            assert!(
                !dep_name.starts_with("$"),
                "Private variable '{}' should not be exposed in incoming links",
                dep_name
            );
        }

        // Should have input and smooth_time as dependencies
        assert!(
            dep_names.contains(&"input".to_string()),
            "Missing 'input' dependency"
        );
        assert!(
            dep_names.contains(&"smooth_time".to_string()),
            "Missing 'smooth_time' dependency"
        );

        // Clean up
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_get_incoming_links_nested_private_vars() {
    // Test that nested private variables are resolved transitively
    // Create a model with chained SMTH1 functions which create nested private variables
    let test_project = TestProject::new("test")
        .with_sim_time(0.0, 10.0, 1.0)
        .aux("base_input", "TIME", None)
        .aux("delay1", "2", None)
        .aux("delay2", "3", None)
        // First smoothing creates private variables
        .aux("smooth1", "SMTH1(base_input, delay1)", None)
        // Second smoothing uses first, creating more private variables
        .aux("smooth2", "SMTH1(smooth1, delay2)", None)
        // Final result uses the second smoothed value
        .aux("final_output", "smooth2 * 1.5", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(
            buf.as_ptr(),
            buf.len(),
            &mut err as *mut *mut SimlinError,
        );
        expect_no_error(err, "project open");
        assert!(!proj.is_null());

        let mut err_get_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model, "get_model");
        assert!(!model.is_null());

        // Test smooth1 dependencies - should resolve to base_input and delay1
        let smooth1_name = CString::new("smooth1").unwrap();
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            smooth1_name.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        // Should handle error gracefully

        let mut links = vec![ptr::null_mut::<c_char>(); count];
        let mut count2: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            smooth1_name.as_ptr(),
            links.as_mut_ptr(),
            count,
            &mut count2 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());

        let mut smooth1_deps = Vec::new();
        for link in links.iter().take(count2) {
            let dep_name = CStr::from_ptr(*link).to_string_lossy().into_owned();
            smooth1_deps.push(dep_name.clone());
            assert!(
                !dep_name.starts_with("$"),
                "No private vars in smooth1 deps"
            );
            simlin_free_string(*link);
        }

        assert!(smooth1_deps.contains(&"base_input".to_string()));
        assert!(smooth1_deps.contains(&"delay1".to_string()));

        // Test smooth2 dependencies - should transitively resolve through smooth1's private vars
        let smooth2_name = CString::new("smooth2").unwrap();
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            smooth2_name.as_ptr(),
            ptr::null_mut(),
            0,
            &mut count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        // Should handle error gracefully

        let mut links = vec![ptr::null_mut::<c_char>(); count];
        let mut count2: usize = 0;
        err = ptr::null_mut();
        simlin_model_get_incoming_links(
            model,
            smooth2_name.as_ptr(),
            links.as_mut_ptr(),
            count,
            &mut count2 as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());

        let mut smooth2_deps = Vec::new();
        for link in links.iter().take(count2) {
            let dep_name = CStr::from_ptr(*link).to_string_lossy().into_owned();
            smooth2_deps.push(dep_name.clone());
            assert!(
                !dep_name.starts_with("$"),
                "No private vars in smooth2 deps"
            );
            simlin_free_string(*link);
        }

        // smooth2 depends on smooth1's module output, which transitively depends on
        // base_input, delay1, plus smooth2's own delay2
        assert!(
            smooth2_deps.contains(&"smooth1".to_string()),
            "Should depend on smooth1"
        );
        assert!(
            smooth2_deps.contains(&"delay2".to_string()),
            "Should depend on delay2"
        );

        // Clean up
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_analyze_get_links() {
    // Create a project with a reinforcing loop using TestProject
    let test_project = TestProject::new("test_links")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("population", "100", &["births"], &[], None)
        .flow("births", "population * birth_rate", None)
        .aux("birth_rate", "0.02", None);

    // Build the datamodel and serialize to protobuf
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();

    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(
            buf.as_ptr(),
            buf.len(),
            &mut err as *mut *mut SimlinError,
        );
        expect_no_error(err, "project open");
        assert!(!proj.is_null());

        // Test without LTM enabled - should get structural links only
        let mut err_get_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model, "get_model");
        assert!(!model.is_null());
        err = ptr::null_mut();
        let sim = simlin_sim_new(model, false, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!sim.is_null());

        err = ptr::null_mut();
        let links = simlin_analyze_get_links(sim, false, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!links.is_null());
        assert!((*links).count > 0, "Should have detected causal links");

        // Verify link structure
        let links_slice = std::slice::from_raw_parts((*links).links, (*links).count);

        // Should have links like:
        // - birth_rate -> births
        // - population -> births
        // - births -> population
        let mut found_rate_to_births = false;
        let mut found_pop_to_births = false;
        let mut found_births_to_pop = false;

        for link in links_slice {
            assert!(!link.from.is_null());
            assert!(!link.to.is_null());

            let from = CStr::from_ptr(link.from).to_str().unwrap();
            let to = CStr::from_ptr(link.to).to_str().unwrap();

            if from == "birth_rate" && to == "births" {
                found_rate_to_births = true;
            }
            if from == "population" && to == "births" {
                found_pop_to_births = true;
            }
            if from == "births" && to == "population" {
                found_births_to_pop = true;
            }

            // Without LTM, scores should be null
            assert!(link.score.is_null(), "Score should be null without LTM");
            assert_eq!(link.score_len, 0, "Score length should be 0 without LTM");
        }

        assert!(
            found_rate_to_births,
            "Should find birth_rate -> births link"
        );
        assert!(found_pop_to_births, "Should find population -> births link");
        assert!(found_births_to_pop, "Should find births -> population link");

        simlin_free_links(links);

        // Now test with LTM enabled
        // Create new sim with LTM enabled
        let mut err_get_model_ltm: *mut SimlinError = ptr::null_mut();
        let model_ltm = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model_ltm as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model_ltm, "get_model");
        assert!(!model_ltm.is_null());
        err = ptr::null_mut();
        let sim_ltm = simlin_sim_new(model_ltm, true, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!sim_ltm.is_null());

        // Run simulation to generate score data
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim_ltm, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        // Get links with scores
        err = ptr::null_mut();
        let links_with_scores =
            simlin_analyze_get_links(sim_ltm, false, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!links_with_scores.is_null());
        assert!((*links_with_scores).count > 0);

        let links_slice =
            std::slice::from_raw_parts((*links_with_scores).links, (*links_with_scores).count);

        // Verify that scores are now populated
        for link in links_slice {
            let from = CStr::from_ptr(link.from).to_str().unwrap();
            let to = CStr::from_ptr(link.to).to_str().unwrap();

            // Links in the feedback loop should have scores
            if (from == "births" && to == "population") || (from == "population" && to == "births")
            {
                assert!(
                    !link.score.is_null(),
                    "Feedback loop links should have scores"
                );
                assert!(
                    link.score_len > 0,
                    "Score length should be > 0 for feedback links"
                );

                // All scores should be finite (initial timesteps are 0, not NaN)
                let scores = std::slice::from_raw_parts(link.score, link.score_len);
                for &score in scores {
                    assert!(score.is_finite(), "All scores should be finite");
                }

                // A scored link also carries a relative-score series (GH
                // #652) of the same length, bounded in [-1, 1].
                assert!(
                    !link.relative_score.is_null(),
                    "Feedback loop links should have a relative score"
                );
                assert_eq!(
                    link.relative_score_len, link.score_len,
                    "relative score must match the raw score length"
                );
                let rel = std::slice::from_raw_parts(link.relative_score, link.relative_score_len);
                for &r in rel {
                    assert!(
                        r.is_finite(),
                        "Relative scores should be finite for this model"
                    );
                    assert!(
                        r.abs() <= 1.0 + 1e-9,
                        "Relative score {r} must lie in [-1, 1]"
                    );
                }
            }
        }

        simlin_free_links(links_with_scores);

        // Clean up
        simlin_sim_unref(sim);
        simlin_sim_unref(sim_ltm);
        simlin_model_unref(model);
        simlin_model_unref(model_ltm);
        simlin_project_unref(proj);
    }
}

/// GH #998 (surface 2): each link reports the SIZE of its relative-score
/// normalization group -- how many scored links share its target.  A group
/// of ONE reads ±1 at every step by construction (no competition), so the
/// count is what lets callers ranking links detect that degeneracy.  On the
/// predator-prey fixture the stock targets (`prey`, `pred`) each have two
/// scored inputs while the flow targets have one, and unscored links report
/// zero.
#[test]
fn test_link_scored_input_count_reports_group_size() {
    let test_project = TestProject::new("test_group_size")
        .with_sim_time(0.0, 5.0, 1.0)
        .stock("prey", "100", &["births"], &["deaths"], None)
        .stock("pred", "20", &["pred_births"], &["pred_deaths"], None)
        .flow("births", "prey * 0.5", None)
        .flow("deaths", "prey * pred * 0.01", None)
        .flow("pred_births", "prey * pred * 0.005", None)
        .flow("pred_deaths", "pred * 0.3", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(err.is_null());
        let model = simlin_project_get_model(proj, ptr::null(), &mut err);
        assert!(err.is_null());
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        let links = simlin_analyze_get_links(sim, false, &mut err);
        assert!(err.is_null());
        let slice = std::slice::from_raw_parts((*links).links, (*links).count);

        // Independently recount scored links per target and check every
        // link's reported group size against it; unscored links report 0.
        use std::collections::HashMap;
        let mut scored_per_target: HashMap<String, usize> = HashMap::new();
        for link in slice {
            if !link.score.is_null() && link.score_len > 0 {
                let to = CStr::from_ptr(link.to).to_str().unwrap().to_string();
                *scored_per_target.entry(to).or_insert(0) += 1;
            }
        }
        let mut saw_group_of_two = false;
        let mut saw_group_of_one = false;
        for link in slice {
            let to = CStr::from_ptr(link.to).to_str().unwrap().to_string();
            let scored = !link.score.is_null() && link.score_len > 0;
            if scored {
                let expected = scored_per_target[&to];
                assert_eq!(
                    link.scored_input_count, expected,
                    "link into '{to}': reported group size must match the scored sibling count"
                );
                match expected {
                    1 => saw_group_of_one = true,
                    2 => saw_group_of_two = true,
                    _ => {}
                }
                // The ±1-by-construction signature: a group-of-one link's
                // relative score has |value| in {0, 1} at every step.
                if expected == 1 {
                    let rel =
                        std::slice::from_raw_parts(link.relative_score, link.relative_score_len);
                    for (t, r) in rel.iter().enumerate() {
                        assert!(
                            r.abs() < 1e-12 || (r.abs() - 1.0).abs() < 1e-12,
                            "group-of-one link into '{to}' must read 0 or ±1 at step {t}, got {r}"
                        );
                    }
                }
            } else {
                assert_eq!(
                    link.scored_input_count, 0,
                    "unscored link into '{to}' must report group size 0"
                );
            }
        }
        // The fixture must actually exercise both group sizes, or the
        // assertions above constrain nothing.
        assert!(saw_group_of_two, "a two-input target must appear");
        assert!(saw_group_of_one, "a single-input target must appear");

        simlin_free_links(links);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// GH #652: raw link scores divide by the change in the *target* variable, so
/// they are not comparable across different targets and can exceed 1 in
/// magnitude (a link into a slowly-moving target blows up).  The *relative*
/// link score normalizes, per target and per timestep, against the sum of
/// `|score|` over all the target's scored inputs, restoring cross-target
/// comparability.
///
/// This drives a predator-prey model (two stocks, two scored inputs each)
/// through the VM FFI and asserts the two load-bearing properties of the
/// relative score:
///
/// 1. **Per-target normalization**: at every step, the relative magnitudes of
///    a target's scored inputs sum to 1 (the SAFEDIV partition identity) when
///    the target moves, and to 0 when it doesn't.
/// 2. **Bounding / comparability**: a raw score can exceed 1 (here `pred ->
///    deaths` does), but every relative score stays within `[-1, 1]`, so
///    ranking links by relative magnitude is meaningful across targets.
#[test]
fn test_relative_link_score_normalizes_per_target() {
    let test_project = TestProject::new("test_rel_norm")
        .with_sim_time(0.0, 5.0, 1.0)
        .stock("prey", "100", &["births"], &["deaths"], None)
        .stock("pred", "20", &["pred_births"], &["pred_deaths"], None)
        .flow("births", "prey * 0.5", None)
        .flow("deaths", "prey * pred * 0.01", None)
        .flow("pred_births", "prey * pred * 0.005", None)
        .flow("pred_deaths", "pred * 0.3", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(err.is_null());
        assert!(!proj.is_null());

        let model = simlin_project_get_model(proj, ptr::null(), &mut err);
        assert!(err.is_null());
        assert!(!model.is_null());

        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());
        assert!(!sim.is_null());
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        let links = simlin_analyze_get_links(sim, false, &mut err);
        assert!(err.is_null());
        assert!(!links.is_null());
        let slice = std::slice::from_raw_parts((*links).links, (*links).count);

        // Determine the saved step count from any scored link.
        let step_count = slice
            .iter()
            .find(|l| !l.score.is_null() && l.score_len > 0)
            .map(|l| l.score_len)
            .expect("at least one scored link");

        // Group scored links by `to` target and verify per-step normalization.
        // For each target, the sum of |relative| over its scored inputs is 1
        // when the raw partition denominator is non-zero, else 0.  Also assert
        // every relative score is bounded, and that at least one raw score
        // exceeds 1 (the incomparability the relative score fixes).
        use std::collections::HashMap;
        let mut rel_by_target: HashMap<String, Vec<Vec<f64>>> = HashMap::new();
        let mut raw_by_target: HashMap<String, Vec<Vec<f64>>> = HashMap::new();
        for link in slice {
            if link.relative_score.is_null() || link.relative_score_len == 0 {
                // A scored link always carries a relative series; an unscored
                // (no raw) link carries neither.
                assert!(
                    link.score.is_null() || link.score_len == 0,
                    "a link with a raw score must also have a relative score"
                );
                continue;
            }
            assert_eq!(
                link.relative_score_len, link.score_len,
                "relative score length must equal raw score length"
            );
            let to = CStr::from_ptr(link.to).to_str().unwrap().to_string();
            let rel = std::slice::from_raw_parts(link.relative_score, link.relative_score_len);
            let raw = std::slice::from_raw_parts(link.score, link.score_len);
            for &r in rel {
                assert!(
                    r.is_nan() || r.abs() <= 1.0 + 1e-9,
                    "relative score {r} out of [-1, 1]"
                );
            }
            rel_by_target
                .entry(to.clone())
                .or_default()
                .push(rel.to_vec());
            raw_by_target.entry(to).or_default().push(raw.to_vec());
        }

        // Per-step normalization identity per target.
        for (target, series_list) in &rel_by_target {
            for t in 0..step_count {
                let sum_abs: f64 = series_list.iter().map(|s| s[t].abs()).sum();
                // SAFEDIV: 0 (target frozen at this step) or 1 (normalized).
                assert!(
                    sum_abs.abs() < 1e-9 || (sum_abs - 1.0).abs() < 1e-9,
                    "target '{target}' step {t}: relative magnitudes sum to {sum_abs}, \
                     expected 0 or 1"
                );
            }
        }

        // At least one raw score must exceed 1 in magnitude, demonstrating the
        // cross-target incomparability that bounding the relative score fixes.
        let max_raw = raw_by_target
            .values()
            .flatten()
            .flat_map(|s| s.iter())
            .filter(|v| v.is_finite())
            .fold(0.0_f64, |acc, &v| acc.max(v.abs()));
        assert!(
            max_raw > 1.0,
            "expected a raw score > 1 (cross-target incomparability), got max {max_raw}"
        );

        simlin_free_links(links);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_analyze_get_links_no_loops() {
    // Create a project with no feedback loops
    let test_project = TestProject::new("test_no_loops")
        .with_sim_time(0.0, 10.0, 1.0)
        .aux("input", "10", None)
        .aux("output", "input * 2", None);

    // Build the datamodel and serialize to protobuf
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();

    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(!proj.is_null());

        let mut err_get_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model, "get_model");
        assert!(!model.is_null());
        err = ptr::null_mut();
        let sim = simlin_sim_new(model, false, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!sim.is_null());

        err = ptr::null_mut();
        let links = simlin_analyze_get_links(sim, false, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!links.is_null());

        // Should still find the causal link from input to output
        assert!((*links).count > 0, "Should find input -> output link");

        let links_slice = std::slice::from_raw_parts((*links).links, (*links).count);
        let mut found_link = false;
        for link in links_slice {
            let from = CStr::from_ptr(link.from).to_str().unwrap();
            let to = CStr::from_ptr(link.to).to_str().unwrap();

            if from == "input" && to == "output" {
                found_link = true;
                // input appears positively in "input * 2", so polarity is Positive
                assert_eq!(link.polarity, SimlinLinkPolarity::Positive);
            }
        }
        assert!(found_link, "Should find input -> output link");

        simlin_free_links(links);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_analyze_get_links_null_safety() {
    unsafe {
        // Test with null sim
        let mut err: *mut SimlinError = ptr::null_mut();
        let links =
            simlin_analyze_get_links(ptr::null_mut(), false, &mut err as *mut *mut SimlinError);
        assert!(links.is_null());

        // Test free with null (should not crash)
        simlin_free_links(ptr::null_mut());
    }
}

#[test]
fn test_analyze_get_relative_loop_score_renamed() {
    // Create a project with a reinforcing loop
    let test_project = TestProject::new("test_renamed")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("population", "100", &["births"], &[], None)
        .flow("births", "population * 0.02", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();

    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(!proj.is_null());

        // Create simulation with LTM enabled

        let mut err_get_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(
            proj,
            ptr::null(),
            &mut err_get_model as *mut *mut SimlinError,
        );
        expect_no_error(err_get_model, "get_model");
        assert!(!model.is_null());
        err = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err as *mut *mut SimlinError); // Enable LTM for relative loop scores
        assert!(err.is_null());
        assert!(!sim.is_null());

        // Run simulation
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        // Get loops to find loop ID
        err = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!loops.is_null());
        assert!((*loops).count > 0);

        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let loop_id = CStr::from_ptr(loop_slice[0].id).to_str().unwrap();

        // Test renamed function
        let mut step_count: usize = 0;
        err = ptr::null_mut();
        simlin_sim_get_stepcount(
            sim,
            &mut step_count as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(err.is_null());
        let mut scores = vec![0.0; step_count];

        let loop_id_c = CString::new(loop_id).unwrap();
        let mut written: usize = 0;
        err = ptr::null_mut();
        simlin_analyze_get_relative_loop_score(
            sim,
            loop_id_c.as_ptr(),
            scores.as_mut_ptr(),
            scores.len(),
            &mut written as *mut usize,
            &mut err as *mut *mut SimlinError,
        );
        assert!(
            err.is_null(),
            "Should successfully get relative loop scores"
        );
        assert_eq!(written, scores.len());

        // No NaN values should be returned from the API
        for score in &scores {
            assert!(score.is_finite(), "Scores should never be NaN");
        }
        // Initial timesteps are 0 (no dynamics yet); subsequent ones are 1.0
        let nonzero: Vec<f64> = scores.iter().copied().filter(|s| *s != 0.0).collect();
        assert!(!nonzero.is_empty(), "Should have non-zero scores");
        for score in &nonzero {
            assert_eq!(*score, 1.0, "Single loop should have relative score of 1.0");
        }

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// Helper: build a two-loops-in-one-partition project
/// (reinforcing births + balancing deaths on a shared population
/// stock) and run it with LTM enabled.  Returns an open sim, ready
/// for `simlin_analyze_get_relative_loop_score` calls.
unsafe fn setup_two_loop_sim() -> (*mut SimlinProject, *mut SimlinModel, *mut SimlinSim) {
    let test_project = TestProject::new("two_loop_partition")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("population", "100", &["births"], &["deaths"], None)
        .flow("births", "population * 0.02", None)
        .flow("deaths", "population * 0.01", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    let mut err: *mut SimlinError = ptr::null_mut();
    let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
    assert!(err.is_null());
    assert!(!proj.is_null());

    err = ptr::null_mut();
    let model = simlin_project_get_model(proj, ptr::null(), &mut err);
    assert!(err.is_null());
    assert!(!model.is_null());

    err = ptr::null_mut();
    let sim = simlin_sim_new(model, true, &mut err);
    assert!(err.is_null());
    assert!(!sim.is_null());

    err = ptr::null_mut();
    simlin_sim_run_to_end(sim, &mut err);
    assert!(err.is_null());

    (proj, model, sim)
}

/// Helper: fetch one loop's relative-loop-score series.
unsafe fn get_rel_score(sim: *mut SimlinSim, loop_id: &str) -> Vec<f64> {
    let mut err: *mut SimlinError = ptr::null_mut();
    let mut step_count: usize = 0;
    simlin_sim_get_stepcount(sim, &mut step_count as *mut usize, &mut err);
    assert!(err.is_null());

    let id_c = CString::new(loop_id).unwrap();
    let mut scores = vec![0.0_f64; step_count];
    let mut written: usize = 0;
    err = ptr::null_mut();
    simlin_analyze_get_relative_loop_score(
        sim,
        id_c.as_ptr(),
        scores.as_mut_ptr(),
        scores.len(),
        &mut written as *mut usize,
        &mut err,
    );
    assert!(err.is_null(), "expected rel score lookup to succeed");
    assert_eq!(written, scores.len());
    scores
}

/// Repeated FFI queries for the same loop must return the same
/// series bit-for-bit -- the cache must be stable across reads.
#[test]
fn test_rel_loop_score_cache_is_stable_across_calls() {
    unsafe {
        let (proj, model, sim) = setup_two_loop_sim();

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!loops.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        assert!(
            (*loops).count >= 2,
            "two-flow stock must expose at least two loops"
        );
        let id_first = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();

        let first_call = get_rel_score(sim, &id_first);
        let second_call = get_rel_score(sim, &id_first);
        assert_eq!(
            first_call, second_call,
            "cached denominator must yield bit-identical output on repeat query"
        );

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// Two loops in the same cycle partition must share a denominator
/// and produce |rel_r| + |rel_b| == 1.0 at every timestep (the
/// denominator is Σ|loop_score_j| across the partition by
/// construction).  If the cache were incorrectly keyed per-loop,
/// the two series would self-normalize independently and sum
/// closer to 2.0; the partition-keyed cache preserves the math.
#[test]
fn test_rel_loop_score_partition_sums_to_one_for_in_partition_loops() {
    unsafe {
        let (proj, model, sim) = setup_two_loop_sim();

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        assert_eq!(
            (*loops).count,
            2,
            "population + births + deaths should produce exactly two loops"
        );
        let id_a = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();
        let id_b = CStr::from_ptr(loop_slice[1].id)
            .to_str()
            .unwrap()
            .to_string();

        let score_a = get_rel_score(sim, &id_a);
        let score_b = get_rel_score(sim, &id_b);
        assert_eq!(score_a.len(), score_b.len());
        for t in 0..score_a.len() {
            // Once dynamics are nonzero (after the first step), the
            // absolute values must sum to 1.0.  SAFEDIV-0 means the
            // initial step can be 0 + 0.
            let magnitude_sum = score_a[t].abs() + score_b[t].abs();
            assert!(
                magnitude_sum < 1e-9 || (magnitude_sum - 1.0).abs() < 1e-9,
                "|rel_a| + |rel_b| at t={} should be 0 or 1, got {}",
                t,
                magnitude_sum
            );
        }

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// GH #750 (the FFI streaming path): two UNRELATED loops whose only state
/// lives inside different module instances both resolve a `None` cycle
/// partition.  The relative-loop-score FFI must normalize each ALONE (its
/// score is 0 or +/-1 at every step), not against the other's activity --
/// the streaming `ensure_denom_for_element` membership rule must match the
/// engine's full-sweep `NormGroup::Solo` grouping.
#[test]
fn test_rel_loop_score_unpartitioned_loops_do_not_cross_normalize() {
    use simlin_base::datamodel;

    // Two disjoint module-internal-stock loops:
    //   driver{i} -> sub{i}(internal INTEG) -> reader{i} -> driver{i}
    // Different gains so the two raw loop scores genuinely differ (a pooled
    // denominator would visibly dilute both).
    let mut p = TestProject::new("two_module_loops")
        .with_sim_time(0.0, 12.0, 0.25)
        .aux("driver1", "100 + reader1 * 0.5", None)
        .aux("reader1", "sub1.output", None)
        .aux("driver2", "50 + reader2 * 0.25", None)
        .aux("reader2", "sub2.output", None)
        .build_datamodel();
    for i in ["1", "2"] {
        p.models[0]
            .variables
            .push(datamodel::Variable::Module(datamodel::Module {
                ident: format!("sub{i}"),
                model_name: "sub".to_string(),
                documentation: String::new(),
                units: None,
                references: vec![datamodel::ModuleReference {
                    src: format!("driver{i}"),
                    dst: format!("sub{i}.input"),
                }],
                ai_state: None,
                uid: None,
                compat: datamodel::Compat::default(),
            }));
    }
    p.models.push(datamodel::Model {
        name: "sub".to_string(),
        sim_specs: None,
        variables: vec![
            datamodel::Variable::Aux(datamodel::Aux {
                ident: "input".to_string(),
                equation: datamodel::Equation::Scalar("0".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: None,
                compat: datamodel::Compat::default(),
            }),
            datamodel::Variable::Flow(datamodel::Flow {
                ident: "chg".to_string(),
                equation: datamodel::Equation::Scalar("(input - output) / 3".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                ai_state: None,
                uid: None,
                compat: datamodel::Compat::default(),
            }),
            datamodel::Variable::Stock(datamodel::Stock {
                ident: "output".to_string(),
                equation: datamodel::Equation::Scalar("0".to_string()),
                documentation: String::new(),
                units: None,
                inflows: vec!["chg".to_string()],
                outflows: vec![],
                ai_state: None,
                uid: None,
                compat: datamodel::Compat::default(),
            }),
        ]
        .into(),
        views: vec![],
        loop_metadata: vec![],
        groups: vec![],
        macro_spec: None,
    });

    let project = engine_serde::serialize(&p).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(err.is_null());
        err = ptr::null_mut();
        let model = simlin_project_get_model(proj, ptr::null(), &mut err);
        assert!(err.is_null());
        err = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        err = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        assert_eq!(
            (*loops).count,
            2,
            "the two disjoint module loops must both surface"
        );

        let mut saw_active = false;
        for l in loop_slice {
            let id = CStr::from_ptr(l.id).to_str().unwrap().to_string();
            assert_eq!(
                l.partition, -1,
                "a module-internal-stock loop has no parent-level partition"
            );
            let rel = get_rel_score(sim, &id);
            for (t, &v) in rel.iter().enumerate() {
                assert!(
                    v == 0.0 || (v.abs() - 1.0).abs() < 1e-12,
                    "an unpartitioned loop normalizes alone, so its relative \
                     score is 0 or +/-1; {id}[{t}] = {v}"
                );
                if v != 0.0 {
                    saw_active = true;
                }
            }
        }
        assert!(saw_active, "the loops transfer signal, so scores activate");

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// After `simlin_sim_reset`, the cache must not serve stale
/// denominators.  Without re-running, `results` is `None` and the
/// FFI should return a "no results" error rather than using a
/// cached vector tied to the previous run.
#[test]
fn test_rel_loop_score_cache_invalidated_on_reset() {
    unsafe {
        let (proj, model, sim) = setup_two_loop_sim();

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();

        // Prime the cache.
        let _ = get_rel_score(sim, &id);

        // Reset wipes results AND the cache.  The next query must
        // fail with "no results", proving the cached vector is not
        // being served against stale (now-absent) results.
        err = ptr::null_mut();
        simlin_sim_reset(sim, &mut err);
        assert!(err.is_null());

        let id_c = CString::new(id.as_str()).unwrap();
        let mut scores = vec![0.0_f64; 16];
        let mut written: usize = 0;
        err = ptr::null_mut();
        simlin_analyze_get_relative_loop_score(
            sim,
            id_c.as_ptr(),
            scores.as_mut_ptr(),
            scores.len(),
            &mut written as *mut usize,
            &mut err,
        );
        assert!(
            !err.is_null(),
            "after reset, relative loop score must report missing results"
        );
        simlin_error_free(err);

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// `simlin_analyze_get_relative_loop_score` must keep working against
/// results produced before a patch, even when the patch restructures
/// the project's loops.  The relative-score query reads the
/// `loop_partitions` snapshot captured on SimState at `sim_new` time,
/// so it is bound to the loop grouping the VM actually ran under.
/// Without the snapshot, the FFI would re-query
/// `model_ltm_variables` against the current DB -- which may have
/// different loop IDs (or none at all) after a rename / delete /
/// structural change -- and return `DoesNotExist` for IDs whose
/// series are still present in `state.results`.
#[test]
fn test_rel_loop_score_survives_post_sim_rename() {
    unsafe {
        let (proj, model, sim) = setup_two_loop_sim();

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();

        let before = get_rel_score(sim, &id);
        simlin_free_loops(loops);

        // Rename a variable that participates in both loops.  This
        // causes model_ltm_variables to re-run on the renamed
        // project; the snapshot on SimState is what keeps the
        // post-sim query answerable against the pre-patch results.
        let patch_json = br#"{
            "models": [
                {
                    "name": "main",
                    "ops": [
                        {
                            "type": "renameVariable",
                            "payload": {"from": "population", "to": "pop_v2"}
                        }
                    ]
                }
            ]
        }"#;
        err = ptr::null_mut();
        let mut collected: *mut SimlinError = ptr::null_mut();
        simlin_project_apply_patch(
            proj,
            patch_json.as_ptr(),
            patch_json.len(),
            false,
            true,
            &mut collected,
            &mut err,
        );
        assert!(err.is_null(), "renameVariable patch must apply cleanly");
        assert!(collected.is_null());

        // The snapshot on SimState still carries the compilation-era
        // partition for this loop, so the query must succeed and
        // return the same series (the VM's results have not changed).
        let after = get_rel_score(sim, &id);
        assert_eq!(
            before, after,
            "rel_loop_score must read from the sim-time partition snapshot, \
             not the patched project's current loop mapping"
        );

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// After a second `run_to_end` cycle (reset + run), the cache must
/// be repopulated against the new results, not reused from the
/// pre-reset state.  Re-running the same sim with the same inputs
/// produces identical results, so the post-reset series must match
/// the pre-reset series bit-for-bit.  A bug that served stale cache
/// after reset would either fail (empty cache + wrong denominator)
/// or silently return stale values.
#[test]
fn test_rel_loop_score_cache_repopulated_after_rerun() {
    unsafe {
        let (proj, model, sim) = setup_two_loop_sim();

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();

        let before = get_rel_score(sim, &id);

        // Reset and re-run: new results, cache cleared, same inputs.
        err = ptr::null_mut();
        simlin_sim_reset(sim, &mut err);
        assert!(err.is_null());
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        let after = get_rel_score(sim, &id);
        assert_eq!(
            before, after,
            "re-running with identical inputs must reproduce the same series"
        );

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

// === Arrayed-loop FFI tests (issue #463) ===
//
// The fixture is a 2-region A2A model with heterogeneous per-region
// birth_rate (NYC=0.05, Boston=0.20).  This produces per-element
// distinct loop_scores so a bare arrayed ID returns argmax-abs (not
// slot 0) and subscripted access exposes specific elements.

fn build_arrayed_test_sim_protobuf() -> Vec<u8> {
    let test_project = TestProject::new("arrayed_ffi")
        .with_sim_time(0.0, 5.0, 1.0)
        .named_dimension("Region", &["NYC", "Boston"])
        .array_with_ranges(
            "birth_rate[Region]",
            vec![("NYC", "0.05"), ("Boston", "0.20")],
        )
        .array_stock("population[Region]", "100", &["births"], &[], None)
        .array_flow("births[Region]", "population * birth_rate", None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    project.encode_to_vec()
}

unsafe fn open_arrayed_sim_with_ltm(
    buf: &[u8],
) -> (*mut SimlinProject, *mut SimlinModel, *mut SimlinSim) {
    let mut err: *mut SimlinError = ptr::null_mut();
    let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
    assert!(err.is_null());
    assert!(!proj.is_null());

    let mut err_get_model: *mut SimlinError = ptr::null_mut();
    let model = simlin_project_get_model(proj, ptr::null(), &mut err_get_model);
    assert!(err_get_model.is_null());
    assert!(!model.is_null());

    err = ptr::null_mut();
    let sim = simlin_sim_new(model, true, &mut err);
    assert!(err.is_null());
    assert!(!sim.is_null());

    err = ptr::null_mut();
    simlin_sim_run_to_end(sim, &mut err);
    assert!(err.is_null());

    (proj, model, sim)
}

unsafe fn read_relative_loop_series(
    sim: *mut SimlinSim,
    loop_id: &str,
) -> Result<Vec<f64>, (SimlinErrorCode, String)> {
    let mut step_count: usize = 0;
    let mut err: *mut SimlinError = ptr::null_mut();
    simlin_sim_get_stepcount(sim, &mut step_count, &mut err);
    assert!(err.is_null());

    let mut scores = vec![0.0_f64; step_count];
    let loop_id_c = CString::new(loop_id).unwrap();
    let mut written: usize = 0;
    err = ptr::null_mut();
    simlin_analyze_get_relative_loop_score(
        sim,
        loop_id_c.as_ptr(),
        scores.as_mut_ptr(),
        scores.len(),
        &mut written,
        &mut err,
    );
    if !err.is_null() {
        let code = simlin_error_get_code(err);
        let msg = simlin_error_get_message(err);
        let msg_str = if msg.is_null() {
            String::new()
        } else {
            CStr::from_ptr(msg).to_str().unwrap().to_string()
        };
        simlin_error_free(err);
        return Err((code, msg_str));
    }
    scores.truncate(written);
    Ok(scores)
}

#[test]
fn test_arrayed_bare_id_returns_argmax_abs_not_slot_zero() {
    let buf = build_arrayed_test_sim_protobuf();
    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);

        // Discover the loop id.
        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!loops.is_null());
        assert!((*loops).count > 0);
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let loop_id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();

        // Bare ID on an arrayed loop should return argmax-abs across slots,
        // which for a single-loop partition is the slot whose
        // |loop_score| is largest.  With Boston's birth_rate = 0.20 vs
        // NYC's 0.05, Boston's loop_score has 4x the magnitude, so the
        // aggregator should pick Boston's signed value.
        let bare_series = read_relative_loop_series(sim, &loop_id).expect("bare access works");
        // For a single-loop partition, rel_loop_score = sign(loop_score) = ±1.
        // We expect mostly positive (reinforcing) values once dynamics start.
        let nonzero: Vec<f64> = bare_series.iter().copied().filter(|s| *s != 0.0).collect();
        assert!(!nonzero.is_empty(), "should have non-zero scores");
        for s in &nonzero {
            assert_eq!(
                (*s).abs(),
                1.0,
                "single-loop partition rel score should be ±1, got {s}"
            );
        }

        // Compare against subscripted access for NYC and Boston: both
        // should also return ±1 since they're each in their own
        // single-loop partition (no cross-element).
        let nyc_series = read_relative_loop_series(sim, &format!("{loop_id}[NYC]"))
            .expect("subscripted NYC access works");
        let boston_series = read_relative_loop_series(sim, &format!("{loop_id}[Boston]"))
            .expect("subscripted Boston access works");
        assert_eq!(nyc_series.len(), bare_series.len());
        assert_eq!(boston_series.len(), bare_series.len());

        // The bare argmax-abs path must equal ONE of the per-element
        // series at every step (whichever has larger |rel|).  Since
        // rel = ±1 for both elements here, ties go to slot 0 (NYC).
        for t in 0..bare_series.len() {
            let bare = bare_series[t];
            assert!(
                bare == nyc_series[t] || bare == boston_series[t],
                "bare aggregated series at step {t} must match one of the per-element series; \
                 got bare={bare}, nyc={}, boston={}",
                nyc_series[t],
                boston_series[t]
            );
        }

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_arrayed_case_insensitive_subscript() {
    let buf = build_arrayed_test_sim_protobuf();
    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let loop_id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();

        let canonical = read_relative_loop_series(sim, &format!("{loop_id}[Boston]"))
            .expect("canonical case works");
        let lower =
            read_relative_loop_series(sim, &format!("{loop_id}[boston]")).expect("lowercase works");
        let upper =
            read_relative_loop_series(sim, &format!("{loop_id}[BOSTON]")).expect("uppercase works");
        let mixed = read_relative_loop_series(sim, &format!("{loop_id}[BoStOn]"))
            .expect("mixed case works");

        assert_eq!(canonical, lower);
        assert_eq!(canonical, upper);
        assert_eq!(canonical, mixed);

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// Read a loop's RAW score series through the GH #998 accessor.
unsafe fn read_raw_loop_series(
    sim: *mut SimlinSim,
    loop_id: &str,
) -> Result<Vec<f64>, (SimlinErrorCode, String)> {
    let mut step_count: usize = 0;
    let mut err: *mut SimlinError = ptr::null_mut();
    simlin_sim_get_stepcount(sim, &mut step_count, &mut err);
    assert!(err.is_null());

    let mut scores = vec![0.0_f64; step_count];
    let loop_id_c = CString::new(loop_id).unwrap();
    let mut written: usize = 0;
    err = ptr::null_mut();
    simlin_analyze_get_loop_score(
        sim,
        loop_id_c.as_ptr(),
        scores.as_mut_ptr(),
        scores.len(),
        &mut written,
        &mut err,
    );
    if !err.is_null() {
        let code = simlin_error_get_code(err);
        let msg = simlin_error_get_message(err);
        let msg_str = if msg.is_null() {
            String::new()
        } else {
            CStr::from_ptr(msg).to_str().unwrap().to_string()
        };
        simlin_error_free(err);
        return Err((code, msg_str));
    }
    scores.truncate(written);
    Ok(scores)
}

/// GH #998 (surface 3): per-element RAW loop scores are reachable through
/// the same subscripted loop-id syntax the relative accessor uses.  On this
/// fixture each element sits in its own single-loop partition, so the
/// RELATIVE score degenerates to ±1 (a group of one) while the RAW series
/// carries the informative magnitudes -- and Boston's 4x birth rate gives
/// its raw slot a strictly larger magnitude than NYC's.  Before this
/// accessor the only raw read (`simlin_sim_get_series` on the synthetic
/// name) resolved to element 0 (NYC) regardless of which element dominated.
#[test]
fn test_raw_loop_score_per_element_access() {
    // Two flows per element so the per-element RAW loop scores genuinely
    // differ: the flow-to-stock link score is the flow's share of the
    // stock's net change, so the reinforcing (births) loop scores ~1.0 for
    // NYC (births 0.05p vs deaths 0.1p) and ~2.0 for Boston (0.20p vs
    // 0.1p).  A single-flow fixture reads ~1.0 for every element and
    // constrains nothing.
    let test_project = TestProject::new("arrayed_raw_ffi")
        .with_sim_time(0.0, 5.0, 1.0)
        .named_dimension("Region", &["NYC", "Boston"])
        .array_with_ranges(
            "birth_rate[Region]",
            vec![("NYC", "0.05"), ("Boston", "0.20")],
        )
        .array_stock("population[Region]", "100", &["births"], &["deaths"], None)
        .array_flow("births[Region]", "population * birth_rate", None)
        .array_flow("deaths[Region]", "population * 0.1", None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();
    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        // Pick the births loop (structurally Undetermined -- birth_rate is a
        // variable, so the static link sign is unknown): its raw score is
        // ~1.0 for NYC and ~2.0 for Boston, so Boston dominates the bare
        // aggregate.
        let loop_id = loop_slice
            .iter()
            .find(|l| {
                let vars = std::slice::from_raw_parts(l.variables, l.var_count);
                vars.iter()
                    .any(|v| CStr::from_ptr(*v).to_str().unwrap().contains("births"))
            })
            .map(|l| CStr::from_ptr(l.id).to_str().unwrap().to_string())
            .expect("a loop through births must exist");

        let nyc = read_raw_loop_series(sim, &format!("{loop_id}[NYC]"))
            .expect("subscripted raw NYC access works");
        let boston = read_raw_loop_series(sim, &format!("{loop_id}[Boston]"))
            .expect("subscripted raw Boston access works");
        let bare = read_raw_loop_series(sim, &loop_id).expect("bare raw access works");

        // The raw magnitudes must differ per element (Boston's 0.20 birth
        // rate vs NYC's 0.05) -- this is the information the ±1 relative
        // series discards for a lone loop.
        let some_step_differs = nyc
            .iter()
            .zip(&boston)
            .any(|(n, b)| n.is_finite() && b.is_finite() && (n - b).abs() > 1e-12);
        assert!(
            some_step_differs,
            "per-element raw series must differ: nyc={nyc:?} boston={boston:?}"
        );
        let max_abs = |s: &[f64]| {
            s.iter()
                .filter(|v| v.is_finite())
                .fold(0.0_f64, |acc, v| acc.max(v.abs()))
        };
        assert!(
            max_abs(&boston) > max_abs(&nyc),
            "Boston's raw magnitude must dominate (4x birth rate)"
        );

        // Bare id = signed argmax-abs across slots: at every step it equals
        // one of the per-element values, and at the max-|value| step it is
        // Boston's.
        for t in 0..bare.len() {
            assert!(
                bare[t] == nyc[t] || bare[t] == boston[t],
                "bare raw aggregate at step {t} must match one element's value"
            );
        }
        assert!(
            (max_abs(&bare) - max_abs(&boston)).abs() < 1e-12,
            "the aggregate's peak must be the dominant (Boston) slot's"
        );

        // The legacy raw read (`get_series` on the synthetic name) is slot 0
        // only: it must equal NYC's series, NOT the bare aggregate -- the
        // silent mismatch GH #998 documented, now resolvable per element.
        let synthetic = format!("$\u{205A}ltm\u{205A}loop_score\u{205A}{loop_id}");
        let mut step_count: usize = 0;
        err = ptr::null_mut();
        simlin_sim_get_stepcount(sim, &mut step_count, &mut err);
        assert!(err.is_null());
        let mut legacy = vec![0.0_f64; step_count];
        let name_c = CString::new(synthetic).unwrap();
        let mut written: usize = 0;
        err = ptr::null_mut();
        simlin_sim_get_series(
            sim,
            name_c.as_ptr(),
            legacy.as_mut_ptr(),
            legacy.len(),
            &mut written,
            &mut err,
        );
        assert!(
            err.is_null(),
            "the synthetic loop_score series must resolve"
        );
        legacy.truncate(written);
        assert_eq!(
            legacy, nyc,
            "the legacy get_series read is element 0 (NYC) only"
        );

        // Error surface is shared with the relative accessor.
        let res = read_raw_loop_series(sim, &format!("{loop_id}[Tokyo]"));
        assert!(
            res.is_err(),
            "unknown element must error on the raw accessor"
        );

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_arrayed_errors_for_bad_subscripts() {
    let buf = build_arrayed_test_sim_protobuf();
    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let loop_id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();

        // Unknown element name.
        let res = read_relative_loop_series(sim, &format!("{loop_id}[Tokyo]"));
        let (_, msg) = res.expect_err("unknown element should error");
        assert!(
            msg.contains("Tokyo") || msg.contains("tokyo"),
            "error should mention the bad element name: {msg}"
        );

        // Wrong dim count (too many subscripts).
        let res = read_relative_loop_series(sim, &format!("{loop_id}[NYC, 2]"));
        let (_, msg) = res.expect_err("dim count mismatch should error");
        assert!(
            msg.contains("dimension") || msg.contains("subscript"),
            "error should mention dimension/subscript: {msg}"
        );

        // Empty brackets.
        let res = read_relative_loop_series(sim, &format!("{loop_id}[]"));
        assert!(res.is_err(), "empty brackets should error");

        // Malformed.
        let res = read_relative_loop_series(sim, &format!("{loop_id}[NYC"));
        assert!(res.is_err(), "unclosed bracket should error");

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn test_get_loop_element_count_arrayed_vs_scalar() {
    // Arrayed: element_count == n_elements.
    let buf = build_arrayed_test_sim_protobuf();
    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);
        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let loop_id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();
        let loop_id_c = CString::new(loop_id.clone()).unwrap();

        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_analyze_get_loop_element_count(sim, loop_id_c.as_ptr(), &mut count, &mut err);
        assert!(err.is_null());
        assert_eq!(count, 2, "2-region arrayed loop has 2 elements");

        // Unknown loop -> 0 + error.
        let unknown = CString::new("nonexistent_loop").unwrap();
        let mut count2: usize = 999;
        err = ptr::null_mut();
        simlin_analyze_get_loop_element_count(sim, unknown.as_ptr(), &mut count2, &mut err);
        assert!(!err.is_null(), "unknown loop must error");
        let code = simlin_error_get_code(err);
        assert_eq!(code, SimlinErrorCode::DoesNotExist);
        simlin_error_free(err);

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }

    // Scalar: element_count == 1.
    let test_project = TestProject::new("scalar_for_count")
        .with_sim_time(0.0, 5.0, 1.0)
        .stock("population", "100", &["births"], &[], None)
        .flow("births", "population * 0.05", None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf2 = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf2.as_ptr(), buf2.len(), &mut err);
        assert!(err.is_null());
        let mut errm: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(proj, ptr::null(), &mut errm);
        assert!(errm.is_null());
        err = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        err = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let loop_id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();
        let loop_id_c = CString::new(loop_id).unwrap();

        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_analyze_get_loop_element_count(sim, loop_id_c.as_ptr(), &mut count, &mut err);
        assert!(err.is_null());
        assert_eq!(count, 1, "scalar loop has element count 1");

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

// === Two-A2A-subsystem round-trip (GH #487, AC2.5) ===
//
// Two disconnected reinforcing apply-to-all feedback loops over *different*
// dimensions: `pop[Region] -> births[Region] = pop[Region]*0.1 -> pop[Region]`
// over `Region = {a, b, c}`, and `widgets[Product] -> production[Product] =
// widgets[Product]*0.05 -> widgets[Product]` over `Product = {x, y}`.  Each
// element of each loop is its own cycle partition (element-wise uncoupled), so
// every per-element relative loop score is +1 (a single-loop partition).  Before
// the partition-correctness fix the two A2A loops both fell into the catch-all
// `None` cohort and cross-normalized to a pooled value (each ~0.5); the per-slot
// `loop_partitions` keep them separate.  This test confirms the FFI exposes the
// per-slot data correctly (the subscripted-loop-id accessor) and that what it
// returns matches the engine's `compute_rel_loop_scores` exactly --
// i.e. a round trip through the C API preserves the per-slot partitions.

/// Build the two-A2A-subsystem datamodel project.
fn two_a2a_subsystems_project() -> simlin_base::datamodel::Project {
    TestProject::new("two_a2a")
        .with_sim_time(0.0, 5.0, 1.0)
        .named_dimension("Region", &["a", "b", "c"])
        .named_dimension("Product", &["x", "y"])
        .array_stock("pop[Region]", "100", &["births"], &[], None)
        .array_flow("births[Region]", "pop * 0.1", None)
        .array_stock("widgets[Product]", "50", &["production"], &[], None)
        .array_flow("production[Product]", "widgets * 0.05", None)
        .build_datamodel()
}

/// Compute the engine's reference per-element relative loop scores for `project`
/// (the same path `simlin_analyze_get_relative_loop_score` re-derives from its
/// snapshots): compile with LTM, run the VM, then call the production
/// post-simulation normalizer.  Returns `(rel_per_element, n_slots_by_loop)`.
fn engine_reference_rel_per_element(
    project: &simlin_base::datamodel::Project,
) -> (
    std::collections::HashMap<String, Vec<f64>>,
    std::collections::HashMap<String, usize>,
) {
    use simlin_engine::db::{
        compile_project_incremental, model_ltm_variables, sync_from_datamodel_incremental, SimlinDb,
    };
    use simlin_engine::Vm;

    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, project, None);
    let compiled =
        compile_project_incremental(&db, sync.project, "main", simlin_engine::db::LtmOverlay::On)
            .unwrap();
    let source_model = sync.models["main"].source_model;
    let ltm_vars = model_ltm_variables(&db, source_model, sync.project);
    let loop_partitions = ltm_vars.loop_partitions.clone();
    let n_slots_by_loop: std::collections::HashMap<String, usize> = loop_partitions
        .iter()
        .map(|(id, pv)| (id.clone(), pv.len().max(1)))
        .collect();

    let mut vm = Vm::new(compiled).unwrap();
    vm.run_to_end().unwrap();
    let results = vm.into_results();

    let rel = simlin_engine::ltm_post::compute_rel_loop_scores(&results, &loop_partitions);
    (rel, n_slots_by_loop)
}

#[test]
fn test_two_a2a_subsystems_per_slot_rel_score_round_trips() {
    let project = two_a2a_subsystems_project();
    let (engine_rel, engine_n_slots) = engine_reference_rel_per_element(&project);
    assert_eq!(
        engine_rel.len(),
        2,
        "two disconnected A2A subsystems should produce exactly two loop_score series"
    );

    let pb = engine_serde::serialize(&project).unwrap();
    let buf = pb.encode_to_vec();

    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!loops.is_null());
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        assert_eq!(
            (*loops).count,
            2,
            "two disconnected A2A subsystems => two detected loops"
        );

        let mut step_count: usize = 0;
        simlin_sim_get_stepcount(sim, &mut step_count, &mut err);
        assert!(err.is_null());

        // The two loops live over different dimensions, so their element
        // counts differ; collect (id, n_elements) for each.
        let mut loop_ids: Vec<(String, usize)> = Vec::new();
        for l in loop_slice {
            let id = CStr::from_ptr(l.id).to_str().unwrap().to_string();
            let id_c = CString::new(id.clone()).unwrap();
            let mut count: usize = 0;
            err = ptr::null_mut();
            simlin_analyze_get_loop_element_count(sim, id_c.as_ptr(), &mut count, &mut err);
            assert!(err.is_null(), "loop element count must succeed for {id}");
            assert!(count >= 1);
            loop_ids.push((id, count));
        }
        // One loop over Region (3 elements), one over Product (2).
        let mut counts: Vec<usize> = loop_ids.iter().map(|(_, n)| *n).collect();
        counts.sort_unstable();
        assert_eq!(counts, vec![2, 3], "expected element counts 2 and 3");

        let region_names = ["a", "b", "c"];
        let product_names = ["x", "y"];
        for (loop_id, n_elements) in &loop_ids {
            let engine_series = engine_rel
                .get(loop_id)
                .unwrap_or_else(|| panic!("engine reference missing loop {loop_id}"));
            let engine_stride = engine_series.len() / step_count;
            // For a pure-A2A loop in its own partition the engine stride is
            // exactly the loop's slot count.
            assert_eq!(*engine_n_slots.get(loop_id).unwrap(), *n_elements);
            assert_eq!(engine_stride, *n_elements);

            // The FFI bare-arrayed-id form is the argmax-abs aggregator over the
            // loop's slots; since every per-element score is +1 here, it must be
            // +1 at every nonzero step too.
            let bare = read_relative_loop_series(sim, loop_id).expect("bare access works");
            assert_eq!(bare.len(), step_count);
            for v in &bare {
                assert!(
                    *v == 0.0 || *v == 1.0,
                    "bare aggregator should be 0 or 1, got {v}"
                );
            }

            // The FFI subscripted form must reproduce the engine's per-element
            // series bit-for-bit.
            let elem_names: &[&str] = if *n_elements == 3 {
                &region_names
            } else {
                &product_names
            };
            for (elem_idx, elem_name) in elem_names.iter().enumerate() {
                let ffi_series = read_relative_loop_series(sim, &format!("{loop_id}[{elem_name}]"))
                    .unwrap_or_else(|(c, m)| {
                        panic!("subscripted access {loop_id}[{elem_name}] failed: {c:?} {m}")
                    });
                assert_eq!(ffi_series.len(), step_count);
                for (s, &ffi_v) in ffi_series.iter().enumerate() {
                    let engine_v = engine_series[s * engine_stride + elem_idx];
                    assert_eq!(
                        ffi_v, engine_v,
                        "FFI rel-loop-score for {loop_id}[{elem_name}] at step {s} must match \
                         compute_rel_loop_scores ({ffi_v} vs {engine_v})"
                    );
                    // AC2.1: each loop is alone in its (per-element) partition,
                    // so the score is +1 once dynamics are nonzero -- NOT the
                    // pre-fix pooled ~0.5 the two loops would share if they
                    // cross-normalized.
                    if ffi_v != 0.0 {
                        assert_eq!(
                            ffi_v, 1.0,
                            "single-loop-per-partition rel score for {loop_id}[{elem_name}] at \
                             step {s} should be 1.0, not pooled"
                        );
                    }
                }
            }
        }

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// Build a tiny reinforcing-loop project (population grows proportionally to
/// itself) and open it via the protobuf FFI, returning `(project, model)`.
///
/// population[t] is a stock fed by `births = population * growth_rate`, so the
/// discovery finds a single reinforcing loop
/// `population -> births -> population` with a non-trivial importance series.
unsafe fn open_reinforcing_loop_model() -> (*mut SimlinProject, *mut SimlinModel) {
    let test_project = TestProject::new("main")
        .with_sim_time(0.0, 20.0, 1.0)
        .stock("population", "100", &["births"], &[], None)
        .flow("births", "population * growth_rate", None)
        .aux("growth_rate", "0.1", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    let mut err: *mut SimlinError = ptr::null_mut();
    let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
    assert!(err.is_null(), "project open should not error");
    assert!(!proj.is_null());

    let mut err_model: *mut SimlinError = ptr::null_mut();
    let model = simlin_project_get_model(proj, ptr::null(), &mut err_model);
    assert!(err_model.is_null(), "get_model should not error");
    assert!(!model.is_null());

    (proj, model)
}

/// Collect the C string array at `(ptr, count)` into owned Rust strings.
unsafe fn c_string_array(ptr: *mut *mut c_char, count: usize) -> Vec<String> {
    if ptr.is_null() || count == 0 {
        return Vec::new();
    }
    let slice = std::slice::from_raw_parts(ptr, count);
    slice
        .iter()
        .map(|&p| {
            assert!(!p.is_null(), "string entry must not be NULL");
            CStr::from_ptr(p).to_string_lossy().into_owned()
        })
        .collect()
}

#[test]
fn discover_loops_returns_loops_periods_and_importance() {
    unsafe {
        let (proj, model) = open_reinforcing_loop_model();

        let mut err: *mut SimlinError = ptr::null_mut();
        // budget_ms = 0 => unlimited; the model is tiny so this completes.
        let result = simlin_analyze_discover_loops(model, 0, &mut err);
        assert!(err.is_null(), "discovery should not error");
        assert!(!result.is_null(), "discovery result must not be NULL");

        let res = &*result;
        assert!(
            !res.truncated,
            "an unbudgeted run on a tiny model must not be truncated"
        );
        // The cross-agg reducer-loop recovery budget (GH #696) is a structural
        // completeness signal distinct from the wall-clock `truncated`; a tiny
        // scalar model has no cross-agg loops to recover, so it must be false.
        assert!(
            !res.agg_recovery_truncated,
            "a tiny scalar model must not report agg-recovery truncation"
        );
        assert!(
            res.loop_count > 0,
            "discovery should find at least one loop in a reinforcing model"
        );

        // Each discovered loop carries an id, a closed variable chain, and a
        // per-step importance series.
        let loops = std::slice::from_raw_parts(res.loops, res.loop_count);
        for lp in loops {
            let id = CStr::from_ptr(lp.id).to_string_lossy().into_owned();
            assert!(!id.is_empty(), "loop id must not be empty");
            assert!(
                lp.var_count >= 2,
                "loop {id} must have at least two variables in its chain"
            );
            let vars = c_string_array(lp.variables, lp.var_count);
            assert!(
                vars.iter().any(|v| v == "population"),
                "loop {id} should include population, got {vars:?}"
            );
            assert!(
                lp.importance_len > 0,
                "loop {id} must have a non-empty importance series"
            );
            let importance = std::slice::from_raw_parts(lp.importance, lp.importance_len);
            assert!(
                importance.iter().all(|v| v.is_finite()),
                "loop {id} importance series must be finite"
            );
        }

        // Dominant periods cover the simulation with valid bounds.
        assert!(
            res.period_count > 0,
            "a model with loops should produce at least one dominant period"
        );
        let periods = std::slice::from_raw_parts(res.periods, res.period_count);
        for p in periods {
            assert!(p.start <= p.end, "period start must not exceed its end");
            let names = c_string_array(p.dominant_loops, p.dominant_loop_count);
            assert!(
                !names.is_empty(),
                "a dominant period must name at least one loop"
            );
            // GH #998: each period says which cycle partition it describes;
            // this single-stock model has exactly partition 0.
            assert_eq!(
                p.partition, 0,
                "every period on this one-partition model must be tagged 0"
            );
        }

        // Partition metadata: the single-stock model has exactly one cycle
        // partition, every loop indexes it, and its stock list names the
        // model's stock.
        assert_eq!(
            res.partition_count, 1,
            "a single-stock model has exactly one cycle partition"
        );
        let partitions = std::slice::from_raw_parts(res.partitions, res.partition_count);
        let stocks = c_string_array(partitions[0].stocks, partitions[0].stock_count);
        assert_eq!(stocks, vec!["population".to_string()]);
        assert_eq!(
            partitions[0].loop_count, res.loop_count,
            "all returned loops belong to the single partition"
        );
        for lp in loops {
            assert_eq!(
                lp.partition, 0,
                "every loop must index the single (dense index 0) partition"
            );
        }

        simlin_free_discovery_result(result);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// AC6.1: the three completeness counters reach the C surface.
///
/// On an unbudgeted tiny model discovery is EXACT, so `enumeration_complete`
/// is set, `universe_loops` names the enumerated candidate universe rather
/// than the `-1` that means "the fallback sampled", and `retained_loops`
/// equals `loop_count` because the 200-loop cap cannot bind on a model whose
/// universe is a single cycle. The tripped arms are covered by
/// `discover_loops_tiny_budget_truncates` (fallback) and by the engine's own
/// `a_capped_run_reports_the_pre_cap_retained_count` (cap), which needs a
/// test-only cap override this FFI does not expose.
#[test]
fn discover_loops_reports_enumeration_completeness() {
    unsafe {
        let (proj, model) = open_reinforcing_loop_model();

        let mut err: *mut SimlinError = ptr::null_mut();
        let result = simlin_analyze_discover_loops(model, 0, &mut err);
        assert!(err.is_null(), "discovery should not error");
        assert!(!result.is_null());

        let res = &*result;
        assert!(
            res.enumeration_complete,
            "an unbudgeted run on a tiny model enumerates its whole universe"
        );
        // population -> births -> population is the model's only cycle.
        assert_eq!(
            res.universe_loops, 1,
            "the universe is the single reinforcing cycle"
        );
        assert_eq!(res.loop_count, 1);
        assert_eq!(
            res.retained_loops, res.loop_count,
            "nothing is capped away on a one-loop model"
        );

        simlin_free_discovery_result(result);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn discover_loops_tiny_budget_truncates() {
    unsafe {
        // A goal-seeking (balancing) model over many saved timesteps. Values
        // stay bounded (population converges toward the goal), and the large
        // step count makes candidate generation reliably take well over a
        // millisecond -- so a 1ms budget truncates rather than hanging.
        //
        // What the budget buys is split: the enumeration path gets half of it
        // and copying 200k steps of per-edge score rows exceeds that on its
        // own, so it is abandoned at the first block boundary past its half
        // -- a block being a fixed number of VALUES, so one edge's long
        // series is cut mid-copy rather than overrunning to the next edge.
        // The shortest-path fallback then runs on the remainder and stops at
        // the top of the first saved step it cannot afford. `truncated` is
        // therefore the FALLBACK's verdict, and it is reachable only because
        // the split leaves the fallback time to reach it -- an undivided
        // budget would have been spent entirely inside the abandoned
        // enumeration and the caller would get nothing at all.
        let test_project = TestProject::new("main")
            .with_sim_time(0.0, 200_000.0, 1.0)
            .stock("population", "10", &["adjustment"], &[], None)
            .flow("adjustment", "(goal - population) * 0.1", None)
            .aux("goal", "1000", None);
        let datamodel_project = test_project.build_datamodel();
        let project = engine_serde::serialize(&datamodel_project).unwrap();
        let buf = project.encode_to_vec();

        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(err.is_null());
        assert!(!proj.is_null());
        let mut err_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(proj, ptr::null(), &mut err_model);
        assert!(err_model.is_null());
        assert!(!model.is_null());

        err = ptr::null_mut();
        let result = simlin_analyze_discover_loops(model, 1, &mut err);
        assert!(
            err.is_null(),
            "discovery should not error even when truncated"
        );
        assert!(!result.is_null());

        let res = &*result;
        assert!(
            res.truncated,
            "a 1ms budget on a 200k-step sweep must report truncated discovery"
        );
        // The fallback generated whatever was found, so the report is a
        // sample: it names no universe (`-1`, the sentinel that keeps
        // "the fallback ran" distinct from "the universe is empty").
        assert!(
            !res.enumeration_complete,
            "a budget the enumeration cannot meet reports an incomplete enumeration"
        );
        assert_eq!(
            res.universe_loops, -1,
            "a sampled report has no universe count"
        );

        simlin_free_discovery_result(result);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn discover_loops_null_model_errors_without_panic() {
    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let result = simlin_analyze_discover_loops(ptr::null_mut(), 0, &mut err);
        assert!(result.is_null(), "null model must yield a null result");
        assert!(!err.is_null(), "null model must surface an error");
        simlin_error_free(err);

        // Freeing a null result is a no-op.
        simlin_free_discovery_result(ptr::null_mut());
    }
}

/// A model that CANNOT be analyzed for LTM at all (here a flow reading a
/// variable that does not exist, so nothing compiles) must surface
/// `analysis_error` non-NULL rather than returning a successful-looking
/// empty/sampled result:
/// `simlin_analyze_discover_loops` itself still succeeds (this is a
/// STRUCTURAL fact about the model, not an FFI error), but the discovery
/// result reports "analysis never ran" -- `enumeration_complete == false`
/// AND `universe_loops == -1`, the SAME shape a genuinely sampled fallback
/// run reports, which is exactly why `analysis_error` has to be the field a
/// caller checks first.
#[test]
fn discover_loops_reports_analysis_error_when_ltm_never_ran() {
    unsafe {
        let test_project = TestProject::new("main")
            .with_sim_time(0.0, 10.0, 1.0)
            .stock("population", "100", &["births"], &[], None)
            .flow("births", "population * nonexistent_variable", None);
        let datamodel_project = test_project.build_datamodel();
        let project = engine_serde::serialize(&datamodel_project).unwrap();
        let buf = project.encode_to_vec();

        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(err.is_null());
        assert!(!proj.is_null());
        let mut err_model: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(proj, ptr::null(), &mut err_model);
        assert!(err_model.is_null());
        assert!(!model.is_null());

        err = ptr::null_mut();
        let result = simlin_analyze_discover_loops(model, 0, &mut err);
        assert!(
            err.is_null(),
            "an unanalyzable model is a discovery RESULT, not an FFI error"
        );
        assert!(!result.is_null());

        let res = &*result;
        assert!(
            !res.analysis_error.is_null(),
            "an unresolved reference cannot be compiled for LTM analysis"
        );
        let msg = CStr::from_ptr(res.analysis_error)
            .to_string_lossy()
            .into_owned();
        // The message names the variable that failed to compile, never the
        // reference it could not resolve.
        assert!(
            msg.contains("births"),
            "analysis_error must name the failing variable (births), got: {msg}"
        );
        assert_eq!(res.loop_count, 0, "analysis never reached candidates");
        assert_eq!(res.period_count, 0);
        assert_eq!(res.partition_count, 0);
        assert_eq!(res.retained_loops, 0);
        assert!(
            !res.enumeration_complete,
            "analysis never ran, so this is false by construction (not a \
             genuine sample verdict)"
        );
        assert_eq!(
            res.universe_loops, -1,
            "the never-ran case reports the SAME -1 sentinel a sampled run \
             would -- analysis_error is what distinguishes them"
        );

        simlin_free_discovery_result(result);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// The healthy-model control for the test above: a model LTM CAN analyze
/// must leave `analysis_error` NULL.
#[test]
fn discover_loops_healthy_model_has_no_analysis_error() {
    unsafe {
        let (proj, model) = open_reinforcing_loop_model();

        let mut err: *mut SimlinError = ptr::null_mut();
        let result = simlin_analyze_discover_loops(model, 0, &mut err);
        assert!(err.is_null());
        assert!(!result.is_null());

        let res = &*result;
        assert!(
            res.analysis_error.is_null(),
            "a healthy, analyzable model must not report analysis_error"
        );

        simlin_free_discovery_result(result);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

// === LTM mode signal (Task A) and macro-internal link collapse (Task B) ===

/// Build a SMTH1-in-feedback-loop protobuf (mirrors the engine's
/// `smooth_polarity` fixture). SMTH1 expands to a stdlib module, so the causal
/// graph gains a `$⁚smoothed_level⁚0⁚smth1` synthetic node and a synthetic arg
/// helper -- exactly the macro/module internals Task B collapses.
fn build_smooth_feedback_protobuf() -> Vec<u8> {
    let test_project = TestProject::new("smooth_feedback")
        .with_sim_time(0.0, 10.0, 1.0)
        .aux("goal", "100", None)
        .stock("level", "50", &["adjustment"], &[], None)
        .aux("smoothed_level", "SMTH1(level, 3)", None)
        .aux("gap", "goal - smoothed_level", None)
        .flow("adjustment", "gap / 5", None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    project.encode_to_vec()
}

unsafe fn open_project_and_model(buf: &[u8]) -> (*mut SimlinProject, *mut SimlinModel) {
    let mut err: *mut SimlinError = ptr::null_mut();
    let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
    assert!(err.is_null());
    assert!(!proj.is_null());
    let mut err: *mut SimlinError = ptr::null_mut();
    let model = simlin_project_get_model(proj, ptr::null(), &mut err);
    assert!(err.is_null());
    assert!(!model.is_null());
    (proj, model)
}

unsafe fn snapshot_link_edges(links: *mut SimlinLinks) -> Vec<(String, String)> {
    let count = (*links).count;
    let slice = if count == 0 {
        &[][..]
    } else {
        std::slice::from_raw_parts((*links).links, count)
    };
    slice
        .iter()
        .map(|l| {
            let from = CStr::from_ptr(l.from).to_str().unwrap().to_string();
            let to = CStr::from_ptr(l.to).to_str().unwrap().to_string();
            (from, to)
        })
        .collect()
}

#[test]
fn ltm_mode_is_exhaustive_for_small_model() {
    let buf = build_smooth_feedback_protobuf();
    unsafe {
        let (proj, model) = open_project_and_model(&buf);
        let mut err: *mut SimlinError = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());

        let mut err: *mut SimlinError = ptr::null_mut();
        let mode = simlin_sim_get_ltm_mode(sim, &mut err);
        assert!(err.is_null());
        assert_eq!(mode, SimlinLtmMode::Exhaustive);

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn ltm_mode_is_disabled_when_ltm_off() {
    let buf = build_smooth_feedback_protobuf();
    unsafe {
        let (proj, model) = open_project_and_model(&buf);
        let mut err: *mut SimlinError = ptr::null_mut();
        let sim = simlin_sim_new(model, false, &mut err);
        assert!(err.is_null());

        let mut err: *mut SimlinError = ptr::null_mut();
        let mode = simlin_sim_get_ltm_mode(sim, &mut err);
        assert!(err.is_null());
        assert_eq!(mode, SimlinLtmMode::Disabled);

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn ltm_mode_null_sim_errors_without_panic() {
    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let mode = simlin_sim_get_ltm_mode(ptr::null_mut(), &mut err);
        assert_eq!(mode, SimlinLtmMode::Disabled);
        assert!(!err.is_null());
        simlin_error_free(err);
    }
}

#[test]
fn get_links_collapses_macro_internals_by_default() {
    let buf = build_smooth_feedback_protobuf();
    unsafe {
        let (proj, model) = open_project_and_model(&buf);
        let mut err: *mut SimlinError = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        // Default (include_internal = false): no synthetic node survives, and
        // the macro chain `level -> smth1 -> smoothed_level` collapses to one
        // composite edge `level -> smoothed_level`.
        let mut err: *mut SimlinError = ptr::null_mut();
        let collapsed_ptr = simlin_analyze_get_links(sim, false, &mut err);
        assert!(err.is_null());
        let collapsed = snapshot_link_edges(collapsed_ptr);
        simlin_free_links(collapsed_ptr);

        assert!(
            collapsed
                .iter()
                .all(|(f, t)| !f.starts_with('$') && !t.starts_with('$')),
            "collapsed view leaked a synthetic node: {collapsed:?}"
        );
        assert!(
            collapsed
                .iter()
                .any(|(f, t)| f == "level" && t == "smoothed_level"),
            "composite level -> smoothed_level edge missing: {collapsed:?}"
        );

        // Raw view (include_internal = true): synthetic macro nodes are
        // present, and there are strictly more edges than the collapsed view.
        let mut err: *mut SimlinError = ptr::null_mut();
        let raw_ptr = simlin_analyze_get_links(sim, true, &mut err);
        assert!(err.is_null());
        let raw = snapshot_link_edges(raw_ptr);
        simlin_free_links(raw_ptr);

        assert!(
            raw.iter()
                .any(|(f, t)| f.starts_with('$') || t.starts_with('$')),
            "raw view should expose a synthetic macro node: {raw:?}"
        );
        assert!(
            collapsed.len() < raw.len(),
            "collapsed view ({}) should have fewer edges than raw ({})",
            collapsed.len(),
            raw.len()
        );

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

#[test]
fn collapsed_macro_edge_carries_composite_score() {
    let buf = build_smooth_feedback_protobuf();
    unsafe {
        let (proj, model) = open_project_and_model(&buf);
        let mut err: *mut SimlinError = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());
        let mut err: *mut SimlinError = ptr::null_mut();
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        let mut err: *mut SimlinError = ptr::null_mut();
        let links_ptr = simlin_analyze_get_links(sim, false, &mut err);
        assert!(err.is_null());
        let count = (*links_ptr).count;
        let slice = std::slice::from_raw_parts((*links_ptr).links, count);
        let through = slice
            .iter()
            .find(|l| {
                let from = CStr::from_ptr(l.from).to_str().unwrap();
                let to = CStr::from_ptr(l.to).to_str().unwrap();
                from == "level" && to == "smoothed_level"
            })
            .expect("composite level -> smoothed_level edge");
        // The composite edge through the macro carries a score series (the
        // product path score), not a dropped/null one.
        assert!(!through.score.is_null());
        assert!(through.score_len > 0);
        simlin_free_links(links_ptr);

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// Build a datamodel with a 60-stock ring (forcing LTM discovery mode) plus a
/// small two-stock loop pinned by name, serialized to protobuf.
///
/// The ring's 60-node SCC trips the auto-flip gate, so exhaustive enumeration
/// is skipped and `simlin_analyze_get_loops` would normally report nothing.
/// The pinned `a<->b` loop is the LOOPSCORE escape hatch: it must still be
/// surfaced and readable through the FFI.
fn build_discovery_with_pin_protobuf() -> Vec<u8> {
    use simlin_base::datamodel;

    let mut builder = TestProject::new("discovery_pin").with_sim_time(0.0, 5.0, 0.25);
    const RING: usize = 60;
    for i in 0..RING {
        let next = (i + 1) % RING;
        builder = builder.flow(&format!("f{i}"), &format!("stock_{next} * 0.001"), None);
        builder = builder.stock(&format!("stock_{i}"), "10", &[&format!("f{i}")], &[], None);
    }
    builder = builder
        .stock("a", "100", &["to_a"], &[], None)
        .stock("b", "100", &["to_b"], &[], None)
        .flow("to_b", "a * 0.05", None)
        .flow("to_a", "b * 0.05", None);

    let mut datamodel_project = builder.build_datamodel();
    // Assign UIDs and pin the a<->b loop.
    let model = &mut datamodel_project.models[0];
    model.variables.rewrite(|variables| {
        for (i, var) in variables.iter_mut().enumerate() {
            let uid = (i as i32) + 1;
            match var {
                datamodel::Variable::Stock(s) => s.uid = Some(uid),
                datamodel::Variable::Flow(f) => f.uid = Some(uid),
                datamodel::Variable::Aux(a) => a.uid = Some(uid),
                datamodel::Variable::Module(m) => m.uid = Some(uid),
            }
        }
    });
    let pin_vars = ["a", "to_b", "b", "to_a"];
    let uids: Vec<i32> = pin_vars
        .iter()
        .map(|v| {
            let canon = simlin_base::canonicalize(v);
            model
                .variables
                .iter()
                .find(|var| simlin_base::canonicalize(var.get_ident()) == canon)
                .and_then(|var| match var {
                    datamodel::Variable::Stock(s) => s.uid,
                    datamodel::Variable::Flow(f) => f.uid,
                    datamodel::Variable::Aux(a) => a.uid,
                    datamodel::Variable::Module(m) => m.uid,
                })
                .unwrap()
        })
        .collect();
    model.loop_metadata.push(datamodel::LoopMetadata {
        uids,
        deleted: false,
        name: "ab loop".to_string(),
        description: String::new(),
    });

    let project = engine_serde::serialize(&datamodel_project).unwrap();
    project.encode_to_vec()
}

/// The pinned loop must surface through `simlin_analyze_get_loops` and be
/// readable by id via `simlin_analyze_get_relative_loop_score` even in
/// discovery mode, where exhaustive enumeration is skipped.
#[test]
fn pinned_loop_surfaces_through_ffi_in_discovery_mode() {
    let buf = build_discovery_with_pin_protobuf();
    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(err.is_null());
        assert!(!proj.is_null());

        let mut errm: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(proj, ptr::null(), &mut errm);
        assert!(errm.is_null());

        err = ptr::null_mut();
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(err.is_null());
        err = ptr::null_mut();
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        // Discovery mode is in effect (the 60-node ring tripped the gate).
        err = ptr::null_mut();
        let mode = simlin_sim_get_ltm_mode(sim, &mut err);
        assert!(err.is_null());
        assert_eq!(mode, SimlinLtmMode::Discovery);

        // The pinned loop is the ONLY loop reported (enumeration is skipped).
        err = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!loops.is_null());
        assert_eq!((*loops).count, 1, "only the pinned loop should surface");
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        let loop_id = CStr::from_ptr(loop_slice[0].id)
            .to_str()
            .unwrap()
            .to_string();
        assert_eq!(loop_id, "pin1");

        // The modeler-assigned loop name must come through the FFI so a caller
        // can recover the human-meaningful label instead of the bare pin id.
        assert!(
            !loop_slice[0].name.is_null(),
            "pinned loop must carry its assigned name through the FFI"
        );
        let loop_name = CStr::from_ptr(loop_slice[0].name).to_str().unwrap();
        assert_eq!(loop_name, "ab loop");

        // Its relative loop score is readable by id and finite & non-zero.
        let mut step_count: usize = 0;
        err = ptr::null_mut();
        simlin_sim_get_stepcount(sim, &mut step_count, &mut err);
        assert!(err.is_null());
        let id_c = CString::new(loop_id).unwrap();
        let mut scores = vec![0.0_f64; step_count];
        let mut written: usize = 0;
        err = ptr::null_mut();
        simlin_analyze_get_relative_loop_score(
            sim,
            id_c.as_ptr(),
            scores.as_mut_ptr(),
            scores.len(),
            &mut written,
            &mut err,
        );
        assert!(err.is_null(), "pinned loop rel score must be readable");
        assert_eq!(written, scores.len());
        for s in &scores {
            assert!(s.is_finite(), "no NaN from the API");
        }
        // The pin is the only loop, so its rel score is +/-1 once active.
        let nonzero: Vec<f64> = scores.iter().copied().filter(|s| *s != 0.0).collect();
        assert!(
            !nonzero.is_empty(),
            "pinned loop should have non-zero score"
        );

        // Element count for the scalar pinned loop is 1.
        let id_c2 = CString::new("pin1").unwrap();
        let mut count: usize = 0;
        err = ptr::null_mut();
        simlin_analyze_get_loop_element_count(sim, id_c2.as_ptr(), &mut count, &mut err);
        assert!(err.is_null());
        assert_eq!(count, 1, "scalar pinned loop has 1 element slot");

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// Pinning a loop through the `setLoopName` patch primitive must make the
/// assigned name recoverable through `simlin_analyze_get_loops`, while an
/// enumerated loop with no assigned name reports a NULL name.
#[test]
fn loop_name_round_trips_through_set_loop_name_patch() {
    // A small reinforcing stock-and-flow loop: population -> births -> population.
    let test_project = TestProject::new("loop_name_patch")
        .with_sim_time(0.0, 10.0, 1.0)
        .stock("population", "100", &["births"], &[], None)
        .flow("births", "population * 0.02", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(err.is_null());
        assert!(!proj.is_null());

        let mut errm: *mut SimlinError = ptr::null_mut();
        let model = simlin_project_get_model(proj, ptr::null(), &mut errm);
        assert!(errm.is_null());
        assert!(!model.is_null());

        // Before pinning, the enumerated loop must carry no assigned name.
        err = ptr::null_mut();
        let loops_before = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!loops_before.is_null());
        assert!((*loops_before).count > 0, "model has at least one loop");
        let before_slice = std::slice::from_raw_parts((*loops_before).loops, (*loops_before).count);
        assert!(
            before_slice[0].name.is_null(),
            "an enumerated loop with no assigned name must report a NULL name"
        );
        simlin_free_loops(loops_before);

        // Pin the population->births loop with a human-meaningful name through
        // the same `setLoopName` patch path pysimlin's set_loop_name uses.
        let patch_json = r#"{
            "models": [{
                "name": "main",
                "ops": [
                    {
                        "type": "setLoopName",
                        "payload": {
                            "variables": ["population", "births"],
                            "name": "Growth engine"
                        }
                    }
                ]
            }]
        }"#;
        let patch_bytes = patch_json.as_bytes();
        let mut collected: *mut SimlinError = ptr::null_mut();
        err = ptr::null_mut();
        simlin_project_apply_patch(
            proj,
            patch_bytes.as_ptr(),
            patch_bytes.len(),
            false,
            true,
            &mut collected,
            &mut err,
        );
        assert!(err.is_null(), "setLoopName patch should succeed");
        if !collected.is_null() {
            simlin_error_free(collected);
        }

        // After pinning, the loop name must come through the FFI.
        err = ptr::null_mut();
        let loops_after = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!loops_after.is_null());
        let after_slice = std::slice::from_raw_parts((*loops_after).loops, (*loops_after).count);
        let named = after_slice
            .iter()
            .find(|l| !l.name.is_null())
            .expect("the pinned loop must surface with a name");
        let name = CStr::from_ptr(named.name).to_str().unwrap();
        assert_eq!(name, "Growth engine");

        simlin_free_loops(loops_after);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// Build a logistic-growth project whose single feedback loop genuinely
/// flips polarity over the run, open it, and return `(project, model, sim)`
/// with the sim run to completion under LTM.
///
/// The stock's net flow is `r * stock * (1 - stock / K)`: the loop
/// `stock -> net -> stock` is REINFORCING while `stock < K/2` (the
/// `stock -> net` link has positive slope) and BALANCING once `stock > K/2`
/// (negative slope), so the per-step `loop_score` series straddles zero --
/// the runtime sign genuinely flips mid-run.  Structurally the `stock -> net`
/// link is Unknown (the parabola has no fixed sign), so the loop is
/// structurally Undetermined.  This is exactly the surface that #679 calls
/// out: the structural and runtime polarity disagree.
///
/// `K = 1000`, `init = 100` (well below `K/2 = 500`), `r = 0.8` over
/// `t in [0, 20]` so the trajectory climbs through the inflection and
/// saturates, spending time on BOTH arms.
unsafe fn setup_logistic_sign_flip_sim() -> (*mut SimlinProject, *mut SimlinModel, *mut SimlinSim) {
    let test_project = TestProject::new("logistic")
        .with_sim_time(0.0, 20.0, 0.125)
        .aux("r", "0.8", None)
        .aux("k", "1000", None)
        .stock("stock", "100", &["net"], &[], None)
        .flow("net", "r * stock * (1 - stock / k)", None);

    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    let mut err: *mut SimlinError = ptr::null_mut();
    let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
    assert!(!proj.is_null());
    assert!(err.is_null());

    let model = simlin_project_get_model(proj, ptr::null(), &mut err);
    assert!(!model.is_null());
    assert!(err.is_null());

    let sim = simlin_sim_new(model, true, &mut err);
    assert!(!sim.is_null());
    assert!(err.is_null());

    simlin_sim_run_to_end(sim, &mut err);
    assert!(err.is_null());

    (proj, model, sim)
}

/// #679: the structural loops surface (`simlin_analyze_get_loops`) and the
/// runtime surface (`simlin_analyze_get_loops_runtime`) disagree exactly when
/// the runtime loop score expresses a sign the static analysis could not.
///
/// For the logistic fixture: structurally the single loop is Undetermined
/// (confidence 0.0) because the `stock -> net` parabola link has no fixed
/// sign.  At runtime the `loop_score` straddles zero (reinforcing while the
/// stock climbs through `K/2`, balancing as it saturates), so the runtime
/// surface reclassifies it from the dominance ratio.  A smooth logistic's
/// per-step scores shrink to zero as it saturates, so the balancing arm never
/// overwhelms the reinforcing arm past the 0.99 gate -- the loop stays
/// Undetermined but now carries a STRICTLY INTERMEDIATE confidence in `(0, 1)`
/// that only a genuinely sign-straddling series can produce.  This is the
/// third #679-described outcome (the Rux/Bux outcomes are the same code path
/// with a more lopsided series); the point is that the runtime surface
/// reports a value the structural surface (a hard 0.0/1.0) can never express.
/// The loop id is stable across the two surfaces.
#[test]
fn runtime_loops_reclassify_sign_flipping_loop() {
    unsafe {
        let (proj, model, sim) = setup_logistic_sign_flip_sim();
        let mut err: *mut SimlinError = ptr::null_mut();

        // Structural surface: a single Undetermined loop, confidence 0.0.
        let structural = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!structural.is_null());
        assert_eq!(
            (*structural).count,
            1,
            "logistic model has one feedback loop"
        );
        let struct_slice = std::slice::from_raw_parts((*structural).loops, (*structural).count);
        let struct_loop = &struct_slice[0];
        let struct_id = CStr::from_ptr(struct_loop.id).to_str().unwrap().to_string();
        // The FFI polarity enum is not `Debug` (it is a cbindgen ABI type), so
        // render it to a label locally for assertion messages.
        let polarity_label = |p: SimlinLoopPolarity| -> &'static str {
            match p {
                SimlinLoopPolarity::Reinforcing => "R",
                SimlinLoopPolarity::Balancing => "B",
                SimlinLoopPolarity::MostlyReinforcing => "Rux",
                SimlinLoopPolarity::MostlyBalancing => "Bux",
                SimlinLoopPolarity::Undetermined => "U",
            }
        };
        assert!(
            struct_loop.polarity == SimlinLoopPolarity::Undetermined,
            "the parabolic stock->net link is structurally Unknown, so the loop is Undetermined"
        );
        assert_eq!(
            struct_loop.polarity_confidence, 0.0,
            "an Undetermined structural loop has confidence 0.0"
        );

        // Runtime surface: same loop id, but reclassified from the loop_score
        // series.  The trajectory spends time on both the reinforcing and the
        // balancing arm, so the label is no longer the bare Undetermined of
        // the structural surface AND the confidence is a genuine ratio.
        err = ptr::null_mut();
        let runtime = simlin_analyze_get_loops_runtime(sim, &mut err);
        assert!(err.is_null());
        assert!(!runtime.is_null());
        assert_eq!(
            (*runtime).count,
            1,
            "same single loop on the runtime surface"
        );
        let rt_slice = std::slice::from_raw_parts((*runtime).loops, (*runtime).count);
        let rt_loop = &rt_slice[0];
        let rt_id = CStr::from_ptr(rt_loop.id).to_str().unwrap().to_string();
        assert_eq!(
            rt_id, struct_id,
            "the loop id is stable across reclassification"
        );

        // The runtime score genuinely flips sign, so the classification is one
        // of the mixed-sign outcomes (Rux/Bux when one arm dominates >= 0.99,
        // else U) -- the Rux/Bux variants are *only* reachable on this surface.
        assert!(
            matches!(
                rt_loop.polarity,
                SimlinLoopPolarity::MostlyReinforcing
                    | SimlinLoopPolarity::MostlyBalancing
                    | SimlinLoopPolarity::Undetermined
            ),
            "a sign-flipping runtime loop_score classifies as Rux/Bux or U, got {}",
            polarity_label(rt_loop.polarity)
        );
        // The confidence is a STRICTLY intermediate dominance ratio in (0, 1):
        // a value strictly between the structural 0.0/1.0 sentinels is only
        // reachable when the loop_score series carries BOTH signs (a pure
        // single-signed series scores exactly 1.0, an all-zero/NaN one is left
        // untouched at the structural 0.0).  This is the direct evidence that
        // the runtime series genuinely straddles zero.
        assert!(
            rt_loop.polarity_confidence > 0.0 && rt_loop.polarity_confidence < 1.0,
            "the sign-straddling loop_score must yield a strictly intermediate \
             confidence (got {}), proving both runtime signs are present",
            rt_loop.polarity_confidence
        );

        // The two surfaces must actually DIFFER -- either the label changed,
        // or (for a borderline U-stays-U) the confidence moved off 0.0.  A
        // run where neither moved would mean reclassification silently no-op'd.
        let surfaces_differ = rt_loop.polarity != struct_loop.polarity
            || rt_loop.polarity_confidence != struct_loop.polarity_confidence;
        assert!(
            surfaces_differ,
            "runtime reclassification must change the label or the confidence \
             (#679 raison d'etre); got polarity {} conf {} on both",
            polarity_label(rt_loop.polarity),
            rt_loop.polarity_confidence
        );

        simlin_free_loops(structural);
        simlin_free_loops(runtime);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// #679: the runtime loops surface must be able to report a DEFINITE
/// `MostlyReinforcing` (Rux) / `MostlyBalancing` (Bux) with its real
/// confidence -- the sibling test above
/// (`runtime_loops_reclassify_sign_flipping_loop`) only pins that a
/// sign-straddling series leaves the {Rux, Bux, U} family, while the two
/// tests below pin each outcome itself through the C ABI.
///
/// The fixture (shared shape with the engine's
/// `exhaustive_competing_sign_flip_reclassifies_to_rux` / `_bux`): a stock
/// with an inflow loop `f_in = s*<inflow gain>` and an outflow loop
/// `f_out = s*<outflow gain>`, where the `flipping` loop's gain is `g`
/// (+0.02, flipped to -0.02 for t in [100, 102)) and the other loop's is `d`
/// (0.01, raised to 2 in that window so it carries the partition while the
/// flipping loop's sign is wrong). The classifier reads the partition-RELATIVE
/// series: the flipping loop's share is 2/3 at each of its roughly 430
/// same-sign steps and ~0.0099 at its 8 opposite-sign steps, so the
/// confidence is ~0.9994 -- above the 0.99 gate, strictly below 1.0.
/// Structurally the flipping loop is single-signed (the bare co-factor `g`
/// is positive by the SD labeling convention -- exactly the kind of quantity
/// the convention can be wrong about, since its value flips sign mid-run),
/// so `Mostly*` through this surface both remains the label the issue says
/// was unreachable AND demonstrates runtime evidence downgrading a
/// conventional structural sign.
///
/// Returns the flipping loop's (structural polarity, structural confidence,
/// runtime polarity, runtime confidence) and asserts its id is the same on
/// both surfaces.
fn competing_sign_flip_through_the_c_abi(
    flipping: &str,
) -> (SimlinLoopPolarity, f64, SimlinLoopPolarity, f64) {
    let (inflow_gain, outflow_gain, flow) = if flipping == "inflow" {
        ("g", "d", "f_in")
    } else {
        ("d", "g", "f_out")
    };
    let test_project = TestProject::new("competing_sign_flip")
        .with_sim_time(0.0, 110.0, 0.25)
        .aux(
            "g",
            "IF TIME < 100 OR TIME >= 102 THEN 0.02 ELSE -0.02",
            None,
        )
        .aux("d", "IF TIME < 100 OR TIME >= 102 THEN 0.01 ELSE 2", None)
        .stock("s", "100", &["f_in"], &["f_out"], None)
        .flow("f_in", &format!("s * {inflow_gain}"), None)
        .flow("f_out", &format!("s * {outflow_gain}"), None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(!proj.is_null());
        assert!(err.is_null());
        let model = simlin_project_get_model(proj, ptr::null(), &mut err);
        assert!(!model.is_null());
        assert!(err.is_null());
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(!sim.is_null());
        assert!(err.is_null());
        simlin_sim_run_to_end(sim, &mut err);
        assert!(err.is_null());

        let is_flipping_loop = |l: &SimlinLoop| {
            std::slice::from_raw_parts(l.variables, l.var_count)
                .iter()
                .any(|v| CStr::from_ptr(*v).to_str().unwrap() == flow)
        };

        let structural = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!structural.is_null());
        assert_eq!((*structural).count, 2, "an inflow loop and an outflow loop");
        let struct_loop = std::slice::from_raw_parts((*structural).loops, 2)
            .iter()
            .find(|l| is_flipping_loop(l))
            .expect("the flipping loop");

        err = ptr::null_mut();
        let runtime = simlin_analyze_get_loops_runtime(sim, &mut err);
        assert!(err.is_null());
        assert!(!runtime.is_null());
        assert_eq!((*runtime).count, 2);
        let rt_loop = std::slice::from_raw_parts((*runtime).loops, 2)
            .iter()
            .find(|l| is_flipping_loop(l))
            .expect("the flipping loop");

        // The loop id is stable across the two surfaces.
        let struct_id = CStr::from_ptr(struct_loop.id).to_str().unwrap();
        let rt_id = CStr::from_ptr(rt_loop.id).to_str().unwrap();
        assert_eq!(struct_id, rt_id);

        let out = (
            struct_loop.polarity,
            struct_loop.polarity_confidence,
            rt_loop.polarity,
            rt_loop.polarity_confidence,
        );

        simlin_free_loops(structural);
        simlin_free_loops(runtime);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
        out
    }
}

/// The Rux arm through the C ABI: the inflow loop flips, and is
/// `MostlyReinforcing` at the real (>= 0.99, < 1.0) confidence against a
/// structural Reinforcing/1.0 baseline.
#[test]
fn runtime_loops_report_definite_rux() {
    let (structural, structural_confidence, runtime, confidence) =
        competing_sign_flip_through_the_c_abi("inflow");
    assert!(structural == SimlinLoopPolarity::Reinforcing);
    assert_eq!(structural_confidence, 1.0);
    assert!(
        runtime == SimlinLoopPolarity::MostlyReinforcing,
        "an overwhelmingly-positive mixed-sign relative series must surface as \
         MostlyReinforcing through the C ABI (confidence {confidence})"
    );
    assert!(
        (0.99..1.0).contains(&confidence),
        "the Rux confidence is the real dominance ratio (>= the 0.99 gate, \
         strictly < 1.0 because both signs are present); got {confidence}"
    );
}

/// The Bux arm through the C ABI: the outflow loop flips, and is
/// `MostlyBalancing` at the same confidence against a structural
/// Balancing/1.0 baseline (an outflow's link to its stock is Negative).
#[test]
fn runtime_loops_report_definite_bux() {
    let (structural, structural_confidence, runtime, confidence) =
        competing_sign_flip_through_the_c_abi("outflow");
    assert!(structural == SimlinLoopPolarity::Balancing);
    assert_eq!(structural_confidence, 1.0);
    assert!(
        runtime == SimlinLoopPolarity::MostlyBalancing,
        "an overwhelmingly-negative mixed-sign relative series must surface as \
         MostlyBalancing through the C ABI (confidence {confidence})"
    );
    assert!(
        (0.99..1.0).contains(&confidence),
        "the Bux confidence is the real dominance ratio (>= the 0.99 gate, \
         strictly < 1.0 because both signs are present); got {confidence}"
    );
}

/// The runtime loops FFI requires a run sim: calling it on a freshly-created
/// (un-run) sim reports an error and returns NULL rather than panicking.
#[test]
fn runtime_loops_without_run_errors() {
    let test_project = TestProject::new("unrun")
        .with_sim_time(0.0, 5.0, 1.0)
        .stock("population", "100", &["births"], &[], None)
        .flow("births", "population * 0.1", None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let mut err: *mut SimlinError = ptr::null_mut();
        let proj = simlin_project_open_protobuf(buf.as_ptr(), buf.len(), &mut err);
        assert!(!proj.is_null());
        let model = simlin_project_get_model(proj, ptr::null(), &mut err);
        assert!(!model.is_null());
        let sim = simlin_sim_new(model, true, &mut err);
        assert!(!sim.is_null());
        assert!(err.is_null());

        // No run -> no Results -> error, NULL return, no panic.
        err = ptr::null_mut();
        let runtime = simlin_analyze_get_loops_runtime(sim, &mut err);
        assert!(runtime.is_null(), "un-run sim must not return loops");
        assert!(!err.is_null(), "un-run sim must report an error");
        simlin_error_free(err);

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// GH #685: the structural loop surface must carry cycle-partition metadata.
/// Two loops sharing one population stock land in ONE partition, and every
/// loop's `partition` field indexes the `partitions` array.
#[test]
fn test_get_loops_carries_cycle_partition() {
    unsafe {
        let (proj, model, sim) = setup_two_loop_sim();

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err as *mut *mut SimlinError);
        assert!(err.is_null());
        assert!(!loops.is_null());
        assert!((*loops).count >= 2, "two loops on a shared stock expected");

        // Both loops share the single cycle partition (population).
        assert_eq!(
            (*loops).partition_count,
            1,
            "two loops on one stock SCC => exactly one partition"
        );
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
        for l in loop_slice {
            assert_eq!(
                l.partition, 0,
                "every loop on the shared stock must index partition 0"
            );
        }
        // The partition's stock set is `population`, and its loop_count matches.
        let part_slice = std::slice::from_raw_parts((*loops).partitions, (*loops).partition_count);
        let stocks = std::slice::from_raw_parts(part_slice[0].stocks, part_slice[0].stock_count);
        let stock_names: Vec<&str> = stocks
            .iter()
            .map(|s| CStr::from_ptr(*s).to_str().unwrap())
            .collect();
        assert!(
            stock_names.iter().any(|s| s.contains("population")),
            "partition stock set must contain population, got {stock_names:?}"
        );
        assert_eq!(part_slice[0].loop_count, (*loops).count);

        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// GH #746: the runtime id join must be sound for a feedback cycle through an
/// ARRAYED variable.  Pre-fix, `model_detected_loops` reported one
/// variable-level loop per cycle while the scored surface enumerated the
/// pool/growth cycle as an A2A loop plus the feeder cycle PER ELEMENT, both
/// numbering from the shared `r{n}` namespace -- so the detected pool/growth
/// loop's id resolved to a per-slot FEEDER loop's scalar series: reading
/// `simlin_analyze_get_relative_loop_score("{id}[a]")` for it errored ("not
/// arrayed") and `simlin_analyze_get_loops_runtime` classified it from the
/// wrong series.  Post-fix the detected surface shares the scored surface's
/// loop builder, so ids biject for every model shape.
#[test]
fn gh746_arrayed_cycle_runtime_join_is_sound() {
    let test_project = TestProject::new("gh746_arrayed_ffi")
        .with_sim_time(0.0, 6.0, 1.0)
        .named_dimension("r1", &["a", "b"])
        .named_dimension("r2", &["x", "y"])
        .array_aux("matrix[r1,r2]", "2")
        .array_stock("pool[r1]", "100", &["growth"], &[], None)
        .array_flow(
            "growth[r1]",
            "0.01 * pool[r1] + SUM(matrix[r1,*] * scale)",
            None,
        )
        .aux("scale", "0.001 * SUM(pool[*]) + 0.01", None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);

        // The structural surface enumerates the SAME loop set the scored
        // surface emits series for: the pool/growth A2A loop plus one feeder
        // loop per r1 element (pre-fix: two variable-level loops).
        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!loops.is_null());
        assert_eq!(
            (*loops).count,
            3,
            "one A2A pool/growth loop + one feeder loop per r1 element"
        );
        let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);

        // Find the A2A pool/growth loop: the one whose variable list does not
        // mention the scalar feeder `scale`.
        let a2a = loop_slice
            .iter()
            .find(|l| {
                let vars = c_string_array(l.variables, l.var_count);
                !vars.iter().any(|v| v == "scale")
            })
            .expect("the pool/growth A2A loop must be detected");
        let a2a_id = CStr::from_ptr(a2a.id).to_str().unwrap().to_string();

        // Its id must join the ARRAYED loop-score series: an
        // element-subscripted query resolves.  Pre-fix this id landed on a
        // feeder loop's scalar series and the subscripted query errored.
        let by_element = read_relative_loop_series(sim, &format!("{a2a_id}[a]"));
        assert!(
            by_element.is_ok(),
            "the A2A loop id must accept an element-subscripted rel-score query \
             (proof it joined the arrayed series); got {by_element:?}"
        );

        // Every loop's id resolves to SOME series (bijection: no silent
        // absence either).
        for l in loop_slice {
            let id = CStr::from_ptr(l.id).to_str().unwrap().to_string();
            let series = read_relative_loop_series(sim, &id);
            assert!(
                series.is_ok(),
                "loop {id} must have a relative-score series; got {series:?}"
            );
        }

        // The runtime surface classifies every loop from its OWN series: all
        // hops here are positive, so every loop stays in the reinforcing
        // family.
        err = ptr::null_mut();
        let runtime = simlin_analyze_get_loops_runtime(sim, &mut err);
        assert!(err.is_null());
        assert!(!runtime.is_null());
        assert_eq!((*runtime).count, (*loops).count);
        let rt_slice = std::slice::from_raw_parts((*runtime).loops, (*runtime).count);
        for l in rt_slice {
            let id = CStr::from_ptr(l.id).to_str().unwrap();
            assert!(
                matches!(
                    l.polarity,
                    SimlinLoopPolarity::Reinforcing | SimlinLoopPolarity::MostlyReinforcing
                ),
                "loop {id} must classify reinforcing from its own runtime series"
            );
        }

        simlin_free_loops(runtime);
        simlin_free_loops(loops);
        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// The runtime classifier reads the loop-score slot width off the SIM's own
/// compile-era snapshot (`SimState::loop_partitions`), never off the current
/// revision: after an edit that widens an A2A loop's dimension, the current
/// derivation's width would make `reclassify_loops_from_results` read the
/// column after the loop's last slot as one of its scores.
///
/// The fixture makes that column's content deterministic. The layout lays the
/// LTM section out in name order, so `$⁚ltm⁚loop_score⁚b1` (the balancing
/// `pop`/`deaths` loop, two slots of `-1`) is immediately followed by
/// `$⁚ltm⁚loop_score⁚r1` (the reinforcing `cash`/`interest` loop, two slots of
/// `+1`); the test pins that adjacency before patching so it cannot pass by
/// the neighbour happening to agree. Moving `pop`/`deaths` onto the unused
/// 3-element `Big` dimension makes the CURRENT derivation report `b1` three
/// slots wide (pinned through a fresh sim) while the old sim's results carry
/// two: a width taken from the current revision concatenates `r1[x]`'s
/// positive scores into `b1`'s sample set and downgrades it from `Balancing`
/// at confidence 1.0 to `Undetermined`; a width taken from the snapshot keeps
/// the pre-patch classification.
#[test]
fn runtime_loops_read_slot_width_from_the_sims_own_snapshot() {
    let test_project = TestProject::new("stale_partition_width")
        .with_sim_time(0.0, 5.0, 1.0)
        .named_dimension("Region", &["a", "b"])
        .named_dimension("Big", &["x", "y", "z"])
        .array_stock("pop[Region]", "100", &[], &["deaths"], None)
        .array_flow("deaths[Region]", "pop * 0.1", None)
        .array_stock("cash[Region]", "100", &["interest"], &[], None)
        .array_flow("interest[Region]", "cash * 0.1", None);
    let datamodel_project = test_project.build_datamodel();
    let project = engine_serde::serialize(&datamodel_project).unwrap();
    let buf = project.encode_to_vec();

    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);
        let mut err: *mut SimlinError = ptr::null_mut();

        // Identify the two loops by their member variables rather than by
        // hard-coded ids.
        let structural = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        assert!(!structural.is_null());
        assert_eq!(
            (*structural).count,
            2,
            "one balancing and one reinforcing loop"
        );
        let loop_id_containing = |var: &str| -> String {
            let slice = std::slice::from_raw_parts((*structural).loops, (*structural).count);
            let l = slice
                .iter()
                .find(|l| {
                    c_string_array(l.variables, l.var_count)
                        .iter()
                        .any(|v| v == var)
                })
                .unwrap_or_else(|| panic!("a loop through {var} must be detected"));
            CStr::from_ptr(l.id).to_str().unwrap().to_string()
        };
        let balancing_id = loop_id_containing("pop");
        let reinforcing_id = loop_id_containing("cash");
        simlin_free_loops(structural);

        // Precondition: the reinforcing loop's slots directly follow the
        // balancing loop's, so a width one too wide reads a `+1` column.
        let loop_score_offset = |id: &str| -> usize {
            let name = CString::new(format!("$\u{205A}ltm\u{205A}loop_score\u{205A}{id}")).unwrap();
            let mut off: usize = 0;
            let mut err: *mut SimlinError = ptr::null_mut();
            simlin_sim_get_offset(sim, name.as_ptr(), &mut off, &mut err);
            expect_no_error(err, "loop_score offset lookup");
            off
        };
        assert_eq!(
            loop_score_offset(&reinforcing_id),
            loop_score_offset(&balancing_id) + 2,
            "the LTM layout is name-ordered, so `{reinforcing_id}`'s slots must \
             immediately follow `{balancing_id}`'s two slots"
        );

        let runtime_polarity_of = |id: &str| -> (SimlinLoopPolarity, f64) {
            let mut err: *mut SimlinError = ptr::null_mut();
            let runtime = simlin_analyze_get_loops_runtime(sim, &mut err);
            expect_no_error(err, "get_loops_runtime");
            assert!(!runtime.is_null());
            let slice = std::slice::from_raw_parts((*runtime).loops, (*runtime).count);
            let l = slice
                .iter()
                .find(|l| CStr::from_ptr(l.id).to_str().unwrap() == id)
                .unwrap_or_else(|| panic!("loop {id} must be on the runtime surface"));
            let out = (l.polarity, l.polarity_confidence);
            simlin_free_loops(runtime);
            out
        };
        let before = runtime_polarity_of(&balancing_id);
        assert!(
            before.0 == SimlinLoopPolarity::Balancing && before.1 == 1.0,
            "before the edit the outflow loop classifies Balancing at 1.0, got {}",
            before.1
        );

        // Widen the balancing loop: `pop`/`deaths` move from the 2-element
        // `Region` onto the 3-element `Big`.
        let patch_json = r#"{
            "models": [{
                "name": "main",
                "ops": [
                    {
                        "type": "upsertStock",
                        "payload": { "stock": {
                            "name": "pop",
                            "inflows": [],
                            "outflows": ["deaths"],
                            "arrayedEquation": { "dimensions": ["Big"], "equation": "100" }
                        } }
                    },
                    {
                        "type": "upsertFlow",
                        "payload": { "flow": {
                            "name": "deaths",
                            "arrayedEquation": { "dimensions": ["Big"], "equation": "pop * 0.1" }
                        } }
                    }
                ]
            }]
        }"#;
        let patch_bytes = patch_json.as_bytes();
        let mut collected: *mut SimlinError = ptr::null_mut();
        simlin_project_apply_patch(
            proj,
            patch_bytes.as_ptr(),
            patch_bytes.len(),
            false,
            true,
            &mut collected,
            &mut err,
        );
        if !collected.is_null() {
            simlin_error_free(collected);
        }
        expect_no_error(err, "widening patch");

        // Premise: the current derivation now carries the balancing loop three
        // slots wide under the same id, while the old sim's snapshot keeps two.
        let element_count = |sim: *mut SimlinSim| -> usize {
            let id = CString::new(balancing_id.as_str()).unwrap();
            let mut n: usize = 0;
            let mut err: *mut SimlinError = ptr::null_mut();
            simlin_analyze_get_loop_element_count(sim, id.as_ptr(), &mut n, &mut err);
            expect_no_error(err, "loop element count");
            n
        };
        let fresh = simlin_sim_new(model, true, &mut err);
        expect_no_error(err, "sim_new on the widened model");
        assert_eq!(element_count(fresh), 3, "the edited model's loop is 3 wide");
        simlin_sim_unref(fresh);
        assert_eq!(element_count(sim), 2, "the old sim's snapshot stays 2 wide");

        // The old sim's classification is unchanged by an edit it never ran.
        let after = runtime_polarity_of(&balancing_id);
        assert!(
            after == before,
            "the runtime classification must come from the sim's own results \
             and slot widths: before {:?}, after the widening edit {:?}",
            (polarity_label(before.0), before.1),
            (polarity_label(after.0), after.1)
        );

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}

/// The FFI polarity enum is a cbindgen ABI type without `Debug`; render it
/// for assertion messages.
fn polarity_label(p: SimlinLoopPolarity) -> &'static str {
    match p {
        SimlinLoopPolarity::Reinforcing => "R",
        SimlinLoopPolarity::Balancing => "B",
        SimlinLoopPolarity::MostlyReinforcing => "Rux",
        SimlinLoopPolarity::MostlyBalancing => "Bux",
        SimlinLoopPolarity::Undetermined => "U",
    }
}

// The FFI relative-loop-score accessor reads the engine's one normalization
// owner (`ltm_post::compute_rel_loop_scores`), so on a COUPLED arrayed model
// every `(loop, slot)` of a partition divides by the same partition sum.
// `test/cross_element_ltm` is the hand-computed case (the engine-side twin is
// `ltm_relative_scores::cross_element_loops_normalize_over_the_whole_partition`):
// one partition holds both regions; the births loop scores +1 at both slots,
// the NYC migration_out loop -0.5, the cross-element migration_in loop +0.5,
// every other loop 0; so the shares are 1/3, 1/3, -1/6 and +1/6 and their
// magnitudes sum to 1.

/// The FFI loop whose variable set is exactly `vars`; returns its id.
unsafe fn ffi_loop_id_with_variables(loops: *mut SimlinLoops, vars: &[&str]) -> String {
    let want: std::collections::HashSet<&str> = vars.iter().copied().collect();
    let loop_slice = std::slice::from_raw_parts((*loops).loops, (*loops).count);
    let mut seen = Vec::new();
    for l in loop_slice {
        let names: Vec<String> = std::slice::from_raw_parts(l.variables, l.var_count)
            .iter()
            .map(|v| CStr::from_ptr(*v).to_str().unwrap().to_string())
            .collect();
        let id = CStr::from_ptr(l.id).to_str().unwrap().to_string();
        if names
            .iter()
            .map(String::as_str)
            .collect::<std::collections::HashSet<_>>()
            == want
        {
            return id;
        }
        seen.push((id, names));
    }
    panic!("no loop over {vars:?}; loops: {seen:?}");
}

#[test]
fn test_cross_element_rel_scores_share_one_partition_denominator_via_ffi() {
    let xml = std::fs::read_to_string("../../test/cross_element_ltm/cross_element.stmx").unwrap();
    let project = simlin_formats::open_xmile(&mut std::io::BufReader::new(xml.as_bytes()))
        .expect("the cross_element fixture parses");
    let pb = engine_serde::serialize(&project).unwrap();
    let buf = pb.encode_to_vec();

    unsafe {
        let (proj, model, sim) = open_arrayed_sim_with_ltm(&buf);

        let mut err: *mut SimlinError = ptr::null_mut();
        let loops = simlin_analyze_get_loops(model, &mut err);
        assert!(err.is_null());
        let births = ffi_loop_id_with_variables(loops, &["population", "births"]);
        let out_loop = ffi_loop_id_with_variables(
            loops,
            &["population", "migration_pressure", "migration_out"],
        );
        let cross = ffi_loop_id_with_variables(
            loops,
            &[
                "population[nyc]",
                "migration_pressure[boston]",
                "migration_in[nyc]",
            ],
        );
        simlin_free_loops(loops);

        let read = |id: &str| {
            read_relative_loop_series(sim, id)
                .unwrap_or_else(|(c, m)| panic!("reading {id} failed: {c:?} {m}"))
        };
        let births_nyc = read(&format!("{births}[NYC]"));
        let births_boston = read(&format!("{births}[Boston]"));
        let births_bare = read(&births);
        let out_nyc = read(&format!("{out_loop}[NYC]"));
        let out_boston = read(&format!("{out_loop}[Boston]"));
        let out_bare = read(&out_loop);
        let cross_series = read(&cross);

        // The ratios are time-invariant on this fixture (both populations
        // grow at exactly 2% per step), so every step from the first active
        // one reads the same shares.
        for step in [2usize, 10, 30] {
            let close = |got: f64, want: f64, what: &str| {
                assert!(
                    (got - want).abs() < 1e-9,
                    "step {step}: {what} = {got}, expected {want}"
                );
            };
            close(births_nyc[step], 1.0 / 3.0, "births[NYC]");
            close(births_boston[step], 1.0 / 3.0, "births[Boston]");
            close(births_bare[step], 1.0 / 3.0, "births (bare id, argmax-abs)");
            close(out_nyc[step], -1.0 / 6.0, "migration_out loop[NYC]");
            close(out_boston[step], 0.0, "migration_out loop[Boston]");
            close(out_bare[step], -1.0 / 6.0, "migration_out loop (bare id)");
            close(
                cross_series[step],
                1.0 / 6.0,
                "cross-element migration_in loop",
            );
        }

        simlin_sim_unref(sim);
        simlin_model_unref(model);
        simlin_project_unref(proj);
    }
}
