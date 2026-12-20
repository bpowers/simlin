// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What the XMILE reader reports it does not keep
//! ([`crate::xmile::project_from_reader_with_warnings`]).

use crate::xmile::{project_from_reader, project_from_reader_with_warnings};

/// A Stella file holding one of each kind of thing the reader does not keep,
/// each called what Stella shows it by (a name, a title, a label, the
/// variable it sets or plots, its text), and written the ways that most
/// test a reader that skips them: a text box with text on both sides of a
/// child element, an entity without a name, and story mode twice.
const FILE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0" xmlns:isee="http://iseesystems.com/XMILE">
    <header>
        <name>losses</name>
        <vendor>isee systems, inc.</vendor>
        <product version="3.0" lang="en">Stella Architect</product>
    </header>
    <sim_specs method="Euler" time_units="Months">
        <start>1</start>
        <stop>13</stop>
        <dt>0.25</dt>
    </sim_specs>
    <isee:prefs show_module_prefix="true" layer="model"/>
    <model_units/>
    <model>
        <variables>
            <stock name="Population">
                <eqn>100</eqn>
                <inflow>births</inflow>
            </stock>
            <flow name="births">
                <eqn>Population * birth_rate</eqn>
            </flow>
            <aux name="birth rate">
                <eqn>0.1</eqn>
            </aux>
            <gf name="effect table">
                <xscale min="0" max="1"/>
                <ypts>0,1</ypts>
            </gf>
            <group name="Sector 1">
                <entity name="Population"/>
                <entity name="births"/>
            </group>
            <isee:dependencies>
                <var name="births">
                    <in>Population</in>
                </var>
            </isee:dependencies>
        </variables>
        <views>
            <style color="black"/>
            <view type="stock_flow" page_width="800" page_height="600">
                <style color="black"/>
                <stock x="200" y="200" name="Population"/>
                <flow x="120" y="200" name="births">
                    <pts>
                        <pt x="50" y="200"/>
                        <pt x="177.5" y="200"/>
                    </pts>
                </flow>
                <aux x="100" y="300" name="birth rate"/>
                <stacked_container uid="1" x="400" y="100" width="300" height="200">
                    <graph type="time_series" title=" " isee:page_title="Population over time">
                        <plot index="0"><entity name="Population"/></plot>
                    </graph>
                </stacked_container>
                <stacked_container uid="8" x="400" y="300">
                    <graph type="bar"><plot index="0"><entity name="births"/></plot></graph>
                </stacked_container>
                <text_box uid="2" x="400" y="400" width="200" height="50">Read me first</text_box>
            </view>
            <view type="interface" page_width="800" page_height="600">
                <style/>
                <slider uid="3" x="10" y="10" width="200" height="50" min="0" max="1" title="Birth Rate">
                    <entity name="birth_rate"/>
                    <reset_to after="never">0</reset_to>
                </slider>
                <slider uid="4" x="10" y="80" width="200" height="50" min="0" max="1">
                    <entity name="Population"/>
                </slider>
                <slider uid="5" x="10" y="150" width="200" height="50"><entity/></slider>
                <text_box uid="6" x="300" y="10" width="200" height="50">Text <b>around</b> a child</text_box>
                <button uid="7" x="300" y="100" width="80" height="30" label="Run"/>
                <isee:annotation uid="9" x="250" y="10" launcher_label="?">
                    <popup x="260" y="20"><text>Why the birth rate matters</text></popup>
                </isee:annotation>
            </view>
            <view type="interface" page_width="800" page_height="600">
                <style/>
            </view>
            <isee:templates>
                <view type="interface"/>
            </isee:templates>
            <isee:stories>
                <isee:story name="Introduction"/>
                <isee:story name="Policy"><isee:chapter>text</isee:chapter></isee:story>
            </isee:stories>
            <isee:stories/>
        </views>
    </model>
</xmile>
"#;

#[test]
fn a_file_reports_each_kind_of_element_it_holds_but_the_project_does_not() {
    let (project, warnings) =
        project_from_reader_with_warnings(&mut FILE.as_bytes()).expect("the file opens");
    let messages: Vec<&str> = warnings.iter().map(|w| w.message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "1 graphical function in the model is not kept: 'effect table'",
            "1 group's member list in the model is not kept: 'Sector 1'",
            "2 graphs and tables on the diagram are not kept: 'Population over time' and 'births'",
            "1 text box on the diagram is not kept: 'Read me first'",
            "3 sliders on interface page 1 are not kept, such as 'Birth Rate' and 'Population'",
            "1 text box on interface page 1 is not kept: 'Text a child'",
            "1 button on interface page 1 is not kept: 'Run'",
            "1 annotation on interface page 1 is not kept: 'Why the birth rate matters'",
            "2 stories in story mode are not kept: 'Introduction' and 'Policy'",
        ]
    );

    // Reporting reads the same project the plain open does, and the
    // elements it skips cost the model nothing it reads.
    assert!(project == project_from_reader(&mut FILE.as_bytes()).unwrap());
    let model = project.get_model("main").expect("one model");
    let mut idents: Vec<&str> = model.variables.iter().map(|v| v.get_ident()).collect();
    idents.sort_unstable();
    assert_eq!(idents, ["Population", "birth rate", "births"]);
}

#[test]
fn a_file_of_only_what_the_project_keeps_reports_nothing() {
    let file = r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
    <header><name>kept</name><vendor>test</vendor><product version="1">test</product></header>
    <sim_specs><start>0</start><stop>10</stop><dt>1</dt></sim_specs>
    <model>
        <variables><aux name="a"><eqn>1</eqn></aux></variables>
        <views>
            <view><style/><aux x="10" y="10" name="a"/></view>
            <view type="interface"><style/></view>
        </views>
    </model>
</xmile>"#;
    let (_, warnings) = project_from_reader_with_warnings(&mut file.as_bytes()).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// STELLA 10 wrote a draft of XMILE that holds a model's variables in the
/// model itself. They are read (`simulate::corpus`, `draft_*`, runs these files
/// against Stella's output); where they are drawn is not, and is reported, as
/// is what is reported of any variable.
#[test]
fn a_draft_files_diagram_is_reported_and_its_variables_are_read() {
    let file = std::fs::read_to_string("../../test/test-models/samples/teacup/teacup_legacy.stmx")
        .expect("the sample");
    assert_eq!(report(&file), ["1 diagram in the model is not kept"]);
    let project = project_from_reader(&mut file.as_bytes()).unwrap();
    assert_eq!(project.models[0].variables.len(), 4);
    assert!(project.models[0].views.is_empty());

    let odd_table = "<aux name=\"odd\"><eqn>1</eqn>\
                     <gf type=\"stepwise\"><xpts>0,1</xpts><ypts>0,1</ypts></gf></aux></model>";
    assert_eq!(
        report(&format!(
            "{}{odd_table}</xmile>",
            &file[..file.rfind("</model>").unwrap()]
        )),
        [
            "1 diagram in the model is not kept",
            "1 graphical function type in the model is not one the reader knows, so its \
             function is read as continuous: 'type=\"stepwise\" on odd'"
        ]
    );
}

/// Every part of an XMILE file may be left out, so any XML could be read as a
/// project of nothing.
#[test]
fn a_file_with_no_model_is_refused() {
    let header =
        "<header><name>n</name><vendor>v</vendor><product version=\"1\">p</product></header>";
    for file in [
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><g/></svg>".to_string(),
        format!("<xmile version=\"1.0\">{header}</xmile>"),
        format!(
            "<xmile version=\"1.0\">{header}<sim_specs><start>0</start><stop>1</stop></sim_specs></xmile>"
        ),
    ] {
        for refused in [
            project_from_reader(&mut file.as_bytes()).err(),
            project_from_reader_with_warnings(&mut file.as_bytes()).err(),
        ] {
            let reason = refused
                .unwrap_or_else(|| panic!("{file} opens"))
                .to_string();
            assert!(reason.contains("the file holds no <model>"), "{reason}");
        }
    }
    // A model with nothing in it yet is a model.
    let empty = format!("<xmile version=\"1.0\">{header}<model/></xmile>");
    assert_eq!(
        project_from_reader(&mut empty.as_bytes())
            .unwrap()
            .models
            .len(),
        1
    );
}

/// A connection's `to` is the name of an input within the module (XMILE 1.0
/// section 4.7.1, whose example this is); Stella writes the module's name
/// before it. Either is the module's input.
#[test]
fn a_connection_names_an_input_within_its_module_with_or_without_the_modules_name() {
    for to in ["Input", "Sub_Model.Input"] {
        let file = format!(
            r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>v</vendor><product version="1">p</product></header>
<sim_specs><start>0</start><stop>1</stop></sim_specs>
<model><variables>
<module name="Sub Model"><connect to="{to}" from=".Root_Model_Output"/></module>
<aux name="Root_Model_Output" access="output"><eqn>7</eqn></aux>
<aux name="x"><eqn>Sub_Model.Output</eqn></aux>
</variables></model>
<model name="Sub Model"><variables>
<aux name="Input" access="input"><eqn>1</eqn></aux>
<aux name="Output" access="output"><eqn>Input * 2</eqn></aux>
</variables></model></xmile>"#
        );
        assert_eq!(after_one_step(&file), 14.0, "{file}");
    }
}

/// A file of one auxiliary, drawn, with `variables` added among its
/// variables and `views` among its views after the diagram, whose own
/// objects `diagram` adds to.
fn file_with(variables: &str, diagram: &str, views: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0" xmlns:isee="http://iseesystems.com/XMILE">
<header><name>t</name><vendor>isee systems, inc.</vendor><product version="3.0" lang="en">Stella Architect</product></header>
<sim_specs method="Euler" time_units="Months"><start>0</start><stop>10</stop><dt>1</dt></sim_specs>
<model>
<variables><aux name="a"><eqn>1</eqn></aux>{variables}</variables>
<views><view><aux x="1" y="1" name="a"/>{diagram}</view>{views}</views>
</model></xmile>"#
    )
}

/// The reporting open of `file` reads what the plain open reads, and its
/// warnings.
fn report(file: &str) -> Vec<String> {
    let plain = project_from_reader(&mut file.as_bytes()).expect("the plain open");
    let (project, warnings) =
        project_from_reader_with_warnings(&mut file.as_bytes()).expect("the reporting open");
    assert!(project == plain, "the report changed the project of {file}");
    warnings.into_iter().map(|w| w.message).collect()
}

#[test]
fn ill_formed_content_the_read_skips_opens_and_is_reported_without_a_label() {
    // Each file opens without the report, so each opens with it, and each
    // unread element is counted. What does not unescape names nothing.
    let text_box = "1 text box on the diagram is not kept";
    let cases: [(&str, &str, &str, &[&str]); 13] = [
        (
            "",
            "<text_box uid=\"2\">caf&nbsp;e</text_box>",
            "",
            &[text_box],
        ),
        (
            "",
            "<text_box uid=\"2\" label=\"a &bogus; b\"/>",
            "",
            &[text_box],
        ),
        (
            "",
            "",
            "<isee:stories><isee:story name=\"x &bogus;\"/></isee:stories>",
            &["1 story in story mode is not kept"],
        ),
        (
            "<gf name=\"t &bogus;\"><xscale min=\"0\" max=\"1\"/><ypts>0,1</ypts></gf>",
            "",
            "",
            &["1 graphical function in the model is not kept"],
        ),
        ("", "<text_box>&#0;</text_box>", "", &[text_box]),
        ("", "<text_box>&#xD800;</text_box>", "", &[text_box]),
        ("", "<text_box title=\"a & b\"/>", "", &[text_box]),
        (
            "",
            "<stacked_container><graph title=\"&nbsp;\"/></stacked_container>",
            "",
            &["1 graph or table on the diagram is not kept"],
        ),
        (
            "",
            "<text_box><entity name=\"&nbsp;\"/></text_box>",
            "",
            &[text_box],
        ),
        (
            "",
            "<text_box><other>&nbsp;</other></text_box>",
            "",
            &[text_box],
        ),
        (
            "",
            "",
            "<view type=\"interface\"><text_box>&nbsp;</text_box></view>",
            &["1 text box on the interface page is not kept"],
        ),
        // What the report leaves out is not looked at.
        ("", "<style>&nbsp;</style>", "", &[]),
        (
            "<isee:dependencies><var name=\"&nbsp;\"/></isee:dependencies>",
            "",
            "",
            &[],
        ),
    ];
    for (variables, diagram, views, expected) in cases {
        let file = file_with(variables, diagram, views);
        assert_eq!(report(&file), expected, "{variables}{diagram}{views}");
    }

    // A file the read refuses, the report refuses the same way.
    let file = file_with("", "<text_box>a & b</text_box>", "");
    let plain = project_from_reader(&mut file.as_bytes()).err();
    let reporting = project_from_reader_with_warnings(&mut file.as_bytes()).err();
    assert!(plain.is_some());
    assert_eq!(format!("{plain:?}"), format!("{reporting:?}"));

    // The same elements, well formed, are named.
    let file = file_with(
        "",
        "<text_box>caf&#233; &amp; bar</text_box><text_box title=\"a &amp; b\"/>",
        "",
    );
    assert_eq!(
        report(&file),
        ["2 text boxes on the diagram are not kept: 'café & bar' and 'a & b'"]
    );
}

#[test]
fn an_element_nested_ten_thousand_deep_opens_on_a_small_stack() {
    // A secondary thread's usual stack. The label is read no deeper than a
    // Stella graph's plotted variable, so the title at the bottom is not
    // reached.
    const STACK: usize = 512 * 1024;
    const DEPTH: usize = 10_000;
    for tag in ["graph", "zz"] {
        let nested = format!(
            "<text_box>{}<{tag} title=\"deep\"/>{}</text_box>",
            format!("<{tag}>").repeat(DEPTH),
            format!("</{tag}>").repeat(DEPTH)
        );
        let file = file_with("", &nested, "");
        let warnings = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(move || report(&file))
            .expect("a thread")
            .join()
            .expect("the open returns");
        assert_eq!(warnings, ["1 text box on the diagram is not kept"], "{tag}");
    }
}

#[test]
fn a_file_of_many_pages_and_many_kinds_reports_each_once() {
    // Twenty thousand unnamed interface pages, each numbered among its
    // kind, and as many distinct kinds of element on the diagram.
    const MANY: usize = 20_000;
    let pages = "<view type=\"interface\"><text_box>t</text_box></view>".repeat(MANY);
    let kinds: String = (0..MANY).map(|i| format!("<t{i}>x</t{i}>")).collect();
    let warnings = report(&file_with("", &kinds, &pages));
    assert_eq!(warnings.len(), 2 * MANY);
    assert_eq!(warnings[0], "1 t0 on the diagram is not kept: 'x'");
    assert_eq!(
        warnings[MANY - 1],
        format!("1 t{} on the diagram is not kept: 'x'", MANY - 1)
    );
    assert_eq!(
        warnings[MANY],
        "1 text box on interface page 1 is not kept: 't'"
    );
    assert_eq!(
        warnings[2 * MANY - 1],
        format!("1 text box on interface page {MANY} is not kept: 't'")
    );
}

/// An auxiliary `name` whose graphical function carries `attributes`.
fn table(name: &str, attributes: &str) -> String {
    format!(
        "<aux name=\"{name}\"><eqn>0.5</eqn>\
         <gf {attributes}><xpts>0,1,2</xpts><ypts>0,10,10</ypts></gf></aux>"
    )
}

/// The kind the reader gave `variable`'s graphical function.
fn kind_of(file: &str, variable: &str) -> simlin_base::datamodel::GraphicalFunctionKind {
    let project = project_from_reader(&mut file.as_bytes()).expect("the file opens");
    match project.models[0]
        .variables
        .iter()
        .find(|v| v.get_ident() == variable)
        .expect("the variable is read")
    {
        simlin_base::datamodel::Variable::Aux(aux) => {
            aux.gf.as_ref().expect("its table is read").kind
        }
        _ => unreachable!("the fixtures are auxiliaries"),
    }
}

const NO_WARNINGS: [&str; 0] = [];

#[test]
fn a_graphical_functions_type_is_read_whatever_its_case_or_padding() {
    use simlin_base::datamodel::GraphicalFunctionKind::*;
    // Every kind, in XMILE's own spelling (1.0 section 3.1.4) and in the
    // spellings a hand or another tool gives it.
    let rows = [
        ("continuous", Continuous),
        ("extrapolate", Extrapolate),
        ("discrete", Discrete),
        ("Continuous", Continuous),
        ("EXTRAPOLATE", Extrapolate),
        ("Discrete", Discrete),
        ("DISCRETE", Discrete),
        (" discrete ", Discrete),
        ("continuous ", Continuous),
    ];
    for (spelled, kind) in rows {
        let file = file_with(&table("t", &format!("type=\"{spelled}\"")), "", "");
        assert!(kind_of(&file, "t") == kind, "type=\"{spelled}\"");
        assert_eq!(report(&file), NO_WARNINGS, "type=\"{spelled}\"");
    }
    // No type at all is the default kind.
    let file = file_with(&table("t", ""), "", "");
    assert!(kind_of(&file, "t") == Continuous);
    assert_eq!(report(&file), NO_WARNINGS);
}

#[test]
fn a_graphical_function_type_the_reader_does_not_know_opens_as_continuous_and_is_reported() {
    use simlin_base::datamodel::GraphicalFunctionKind::Continuous;
    for unknown in ["stepwise", "", "discrete,", "disc rete"] {
        let attribute = format!("type=\"{unknown}\"");
        let file = file_with(&table("effect", &attribute), "", "");
        assert!(kind_of(&file, "effect") == Continuous, "{attribute}");
        assert_eq!(
            report(&file),
            [format!(
                "1 graphical function type in the model is not one the reader knows, so its \
                 function is read as continuous: '{attribute} on effect'"
            )],
            "{attribute}"
        );
    }

    // Several, a flow's and a per-element one among them, are one warning.
    let per_element = "<aux name=\"by place\"><dimensions><dim name=\"D\"/></dimensions>\
                       <element subscript=\"a\"><eqn>1</eqn>\
                       <gf type=\"spline\"><xpts>0,1</xpts><ypts>0,1</ypts></gf></element></aux>";
    let flow = "<flow name=\"f\"><eqn>1</eqn>\
                <gf type=\"bogus\"><xpts>0,1</xpts><ypts>0,1</ypts></gf></flow>";
    let variables = format!(
        "{}{per_element}{flow}",
        table("effect", "type=\"stepwise\"")
    );
    let file = file_with(&variables, "", "").replace(
        "<model>",
        "<dimensions><dim name=\"D\"><elem name=\"a\"/></dim></dimensions><model>",
    );
    assert_eq!(
        report(&file),
        [
            "3 graphical function types in the model are not ones the reader knows, so their \
             functions are read as continuous: 'type=\"stepwise\" on effect', \
             'type=\"spline\" on by place', and 'type=\"bogus\" on f'"
        ]
    );
}

/// A conveyor's attributes are kept whatever they are, so what is not kept is an
/// element that the reader does not know, and what one element of an arrayed
/// conveyor has of its own.
#[test]
fn what_a_conveyor_has_and_simlin_has_not_is_reported() {
    let known = "<len>3</len><capacity>4</capacity><in_limit>5</in_limit>\
                 <sample>1</sample><arrest>0</arrest>";
    let belt = |own: &str, option: &str| {
        let stock = format!(
            "<stock name=\"belt\"><dimensions><dim name=\"D\"/></dimensions>\
             <element subscript=\"a\"><eqn>0</eqn>{own}</element>\
             <outflow>out</outflow><conveyor fifo=\"true\">{known}{option}</conveyor></stock>\
             <flow name=\"out\"><dimensions><dim name=\"D\"/></dimensions></flow>"
        );
        file_with(&stock, "", "").replace(
            "<model>",
            "<dimensions><dim name=\"D\"><elem name=\"a\"/></dim></dimensions><model>",
        )
    };
    assert_eq!(report(&belt("", "")), NO_WARNINGS);
    assert_eq!(
        report(&belt("", "<fifo/>")),
        [
            "1 conveyor option in the model is not one Simlin has, so the model runs without it: \
          'fifo on belt'"
        ]
    );
    for own in ["<len>2</len>", "<conveyor><len>2</len></conveyor>"] {
        let tag = if own.starts_with("<len") {
            "len"
        } else {
            "conveyor"
        };
        assert_eq!(
            report(&belt(own, "")),
            [format!(
                "1 conveyor option of one element in the model is not kept, so every element \
                 has the conveyor's own: '{tag} on belt[a]'"
            )]
        );
    }
}

/// `<gf discrete="...">` is a draft-format spelling (the corpus's
/// `test_lookups_no-indirect.xmile`, written by go-xmile, has
/// `discrete="false"`), not XMILE 1.0's. What `discrete="true"` asks for is
/// unverified, so the reader does not act on it and reports it, and
/// `discrete="false"` asks for nothing the default is not. The table is read
/// by its `type`, the default kind when the type names none, and the warning
/// says which: a row for every combination of a `type` (none, each kind the
/// reader knows, one it does not) and a `discrete` (none, false, true).
#[test]
fn a_graphical_functions_warning_says_the_kind_it_is_read_as() {
    use simlin_base::datamodel::GraphicalFunctionKind::{self, *};
    let default = |attributes: &[&str]| -> Vec<String> {
        let listed: Vec<String> = attributes
            .iter()
            .map(|a| format!("'{a} on effect'"))
            .collect();
        match listed.as_slice() {
            [one] => vec![format!(
                "1 graphical function type in the model is not one the reader knows, so its \
                 function is read as continuous: {one}"
            )],
            [one, two] => vec![format!(
                "2 graphical function types in the model are not ones the reader knows, so \
                 their functions are read as continuous: {one} and {two}"
            )],
            _ => unreachable!("a row reports at most two attributes"),
        }
    };
    let by_type = |kind: &str| {
        vec![format!(
            "1 graphical function type in the model is not one the reader acts on; its \
             function is read as {kind}, as its type says: 'discrete=\"true\" on effect'"
        )]
    };
    let none: Vec<String> = Vec::new();
    let rows: [(&str, GraphicalFunctionKind, Vec<String>); 15] = [
        ("", Continuous, none.clone()),
        ("discrete=\"false\"", Continuous, none.clone()),
        (
            "discrete=\"true\"",
            Continuous,
            default(&["discrete=\"true\""]),
        ),
        ("type=\"continuous\"", Continuous, none.clone()),
        (
            "type=\"continuous\" discrete=\"false\"",
            Continuous,
            none.clone(),
        ),
        (
            "type=\"continuous\" discrete=\"true\"",
            Continuous,
            by_type("continuous"),
        ),
        ("type=\"extrapolate\"", Extrapolate, none.clone()),
        (
            "type=\"extrapolate\" discrete=\"false\"",
            Extrapolate,
            none.clone(),
        ),
        (
            "type=\"extrapolate\" discrete=\"true\"",
            Extrapolate,
            by_type("extrapolate"),
        ),
        ("type=\"discrete\"", Discrete, none.clone()),
        (
            "type=\"discrete\" discrete=\"false\"",
            Discrete,
            none.clone(),
        ),
        (
            "type=\"discrete\" discrete=\"true\"",
            Discrete,
            by_type("discrete"),
        ),
        (
            "type=\"stepwise\"",
            Continuous,
            default(&["type=\"stepwise\""]),
        ),
        (
            "type=\"stepwise\" discrete=\"false\"",
            Continuous,
            default(&["type=\"stepwise\""]),
        ),
        (
            "type=\"stepwise\" discrete=\"true\"",
            Continuous,
            default(&["type=\"stepwise\"", "discrete=\"true\""]),
        ),
    ];
    // Every kind the reader knows has its rows.
    for kind in [Continuous, Extrapolate, Discrete] {
        let named = match kind {
            Continuous => "continuous",
            Extrapolate => "extrapolate",
            Discrete => "discrete",
        };
        assert!(
            rows.iter()
                .any(|(attributes, _, _)| attributes.contains(&format!("type=\"{named}\""))),
            "{named} has rows"
        );
    }
    for (attributes, read_as, warned) in rows {
        let file = file_with(&table("effect", attributes), "", "");
        assert!(kind_of(&file, "effect") == read_as, "<gf {attributes}>");
        assert_eq!(report(&file), warned, "<gf {attributes}>");
    }
}

/// Where a variable can hold a `<gf>`.
#[derive(Clone, Copy, Debug)]
enum TablePlace {
    /// Directly under the variable.
    Own,
    /// Under one of its `<element>`s.
    Element,
}

/// What holds a variable.
#[derive(Clone, Copy, Debug)]
enum Owner {
    Model,
    Macro,
}

/// A variable `<{tag} name="v">` holding a table of an unknown type at
/// `place`, in a file where `owner` holds it.
fn file_with_a_table_at(owner: Owner, tag: &str, place: TablePlace) -> String {
    let gf = "<gf type=\"stepwise\"><xpts>0,1</xpts><ypts>0,1</ypts></gf>";
    let body = match place {
        TablePlace::Own => format!("<eqn>1</eqn>{gf}"),
        TablePlace::Element => format!(
            "<dimensions><dim name=\"D\"/></dimensions>\
             <element subscript=\"a\"><eqn>1</eqn>{gf}</element>"
        ),
    };
    let variable = format!("<{tag} name=\"v\">{body}</{tag}>");
    let (model_variables, macros) = match owner {
        Owner::Model => (variable, String::new()),
        Owner::Macro => (
            String::new(),
            format!(
                "<macro name=\"m\"><parm>x</parm><eqn>v</eqn>\
                 <variables>{variable}</variables></macro>"
            ),
        ),
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>test</vendor><product version="1">test</product></header>
<sim_specs><start>0</start><stop>10</stop><dt>1</dt></sim_specs>
<dimensions><dim name="D"><elem name="a"/></dim></dimensions>
<model><variables><aux name="a"><eqn>1</eqn></aux>{model_variables}</variables></model>
{macros}</xmile>"#
    )
}

/// How many tables the reader gave the variable `v`, wherever it is: its own
/// and each element's.
fn tables_read_on_v(project: &simlin_base::datamodel::Project) -> usize {
    use simlin_base::datamodel::{Equation, Variable};
    let per_element = |equation: &Equation| match equation {
        Equation::Arrayed(_, elements, _, _) => {
            elements.iter().filter(|(_, _, _, gf)| gf.is_some()).count()
        }
        Equation::Scalar(_) | Equation::ApplyToAll(..) => 0,
    };
    project
        .models
        .iter()
        .flat_map(|model| model.variables.iter())
        .filter(|variable| variable.get_ident() == "v")
        .map(|variable| match variable {
            Variable::Stock(stock) => per_element(&stock.equation),
            Variable::Flow(flow) => usize::from(flow.gf.is_some()) + per_element(&flow.equation),
            Variable::Aux(aux) => usize::from(aux.gf.is_some()) + per_element(&aux.equation),
            Variable::Module(_) => 0,
        })
        .sum()
}

/// Wherever the reader reads a graphical function -- a variable's own, an
/// element's, in a model or in a macro's body -- an unknown type on it is
/// reported, naming the variable; wherever it does not, nothing is. The rows
/// are every variable tag the reader reads (`VARIABLES`) at every place a
/// table can sit, under each owner, and what the reader reads decides each
/// row's expectation, so the report cannot drift from the reader.
#[test]
fn an_unknown_graphical_function_type_is_reported_wherever_the_reader_reads_one() {
    let mut reported = 0;
    for owner in [Owner::Model, Owner::Macro] {
        for tag in super::VARIABLES {
            let tag = std::str::from_utf8(tag).expect("the tags are ASCII");
            for place in [TablePlace::Own, TablePlace::Element] {
                let row = format!("{owner:?}, <{tag}>, {place:?}");
                let file = file_with_a_table_at(owner, tag, place);
                let Ok(plain) = project_from_reader(&mut file.as_bytes()) else {
                    // A variable the reader cannot read with a table there
                    // fails the plain open, and so the reporting one.
                    assert!(
                        project_from_reader_with_warnings(&mut file.as_bytes()).is_err(),
                        "{row}"
                    );
                    continue;
                };
                let warnings = report(&file);
                let place = match owner {
                    Owner::Model => "in the model",
                    Owner::Macro => "in macro 'm'",
                };
                let expected: Vec<String> = if tables_read_on_v(&plain) > 0 {
                    reported += 1;
                    vec![format!(
                        "1 graphical function type {place} is not one the reader knows, so its \
                         function is read as continuous: 'type=\"stepwise\" on v'"
                    )]
                } else {
                    Vec::new()
                };
                assert_eq!(warnings, expected, "{row}");
            }
        }
    }
    // A flow's and an auxiliary's own, and a stock's, a flow's and an
    // auxiliary's per element, in a model and in a macro.
    assert_eq!(reported, 10);
}

/// Where `x' = x`, from 1, is after one step of 1: what tells the methods
/// apart in what a person sees.
fn after_one_step(file: &str) -> f64 {
    use simlin_engine::db::{
        LtmOverlay, SimlinDb, compile_project_incremental, sync_from_datamodel_incremental,
    };
    let project = project_from_reader(&mut file.as_bytes()).expect("the file opens");
    let mut db = SimlinDb::default();
    let sync = sync_from_datamodel_incremental(&mut db, &project, None);
    let compiled = compile_project_incremental(&db, sync.project, "main", LtmOverlay::Off)
        .expect("the model compiles");
    let mut vm = simlin_engine::Vm::new(compiled).expect("the VM builds");
    vm.run_to_end().expect("the model runs");
    let series = simlin_engine::test_common::collect_results(&vm.into_results());
    *series["x"].last().expect("the run saves its end")
}

const EULER: f64 = 2.0;
const RK2: f64 = 2.5;
const RK4: f64 = 65.0 / 24.0;

/// A file whose own settings and whose model's hold the attributes `file`
/// and `model` give (None: that place has no settings).
fn growth(file: Option<&str>, model: Option<&str>) -> String {
    let specs = |attributes: Option<&str>| {
        attributes.map_or(String::new(), |attributes| {
            format!("<sim_specs {attributes}><start>0</start><stop>1</stop><dt>1</dt></sim_specs>")
        })
    };
    format!(
        r#"<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>v</vendor><product version="1">p</product></header>
{}<model>{}<variables>
<stock name="x"><eqn>1</eqn><inflow>grow</inflow></stock><flow name="grow"><eqn>x</eqn></flow>
</variables></model></xmile>"#,
        specs(file),
        specs(model)
    )
}

#[test]
fn a_file_runs_by_the_first_integration_method_it_names_that_simlin_has() {
    let rows = [
        // No method is XMILE's default (1.0 section 2.3).
        ("", EULER),
        ("method=\"\"", EULER),
        ("method=\"euler\"", EULER),
        ("method=\"rk2\"", RK2),
        ("method=\"rk4\"", RK4),
        // Stella's spellings.
        ("method=\"Euler\"", EULER),
        ("method=\"RK4\"", RK4),
        // A list names the fallbacks: "gear, rk4" is Gear "if the product
        // supports it. Otherwise, use rk4" (section 3.4.1).
        ("method=\"gear, rk4\"", RK4),
        ("method=\"gear,rk45 , RK2,rk4\"", RK2),
        ("method=\"rk2, rk4\"", RK2),
        ("method=\"euler, rk4\"", EULER),
    ];
    for (attributes, expected) in rows {
        // The file's settings, and the model's own over them.
        for file in [
            growth(Some(attributes), None),
            growth(Some("method=\"euler\""), Some(attributes)),
            growth(None, Some(attributes)),
        ] {
            let end = after_one_step(&file);
            assert!((end - expected).abs() < 1e-9, "{file}: {end}");
            assert_eq!(report(&file), NO_WARNINGS, "{file}");
        }
    }
}

/// A model's own settings "override specific global defaults" (XMILE 1.0
/// section 2.3), so what they do not say is as the file's settings have it.
#[test]
fn a_models_own_settings_leave_the_files_method_where_they_name_none() {
    let settings = "method=\"rk4\" time_units=\"Months\" isee:save_interval=\"1\"";
    let file = growth(Some(settings), Some(""))
        .replace(
            "<dt>1</dt></sim_specs><variables>",
            "</sim_specs><variables>",
        )
        .replace("<dt>1</dt>", "<dt>0.5</dt>");
    let project = project_from_reader(&mut file.as_bytes()).expect("the file opens");
    let own = project.models[0]
        .sim_specs
        .as_ref()
        .expect("the model's settings");
    assert!(*own == project.sim_specs, "{own:?}");
    assert_eq!(own.save_step, Some(simlin_base::datamodel::Dt::Dt(1.0)));
    // Two steps of a half, each multiplying by RK4's reading of e^0.5.
    let step: f64 = 1.0 + 0.5 + 0.125 + 0.125 / 6.0 + 0.0625 / 24.0;
    assert!((after_one_step(&file) - step * step).abs() < 1e-9);
}

#[test]
fn a_file_naming_only_methods_simlin_does_not_have_opens_and_says_it_runs_by_eulers() {
    for unknown in ["gear", "rk45", "gear, rk45", "Cycle time"] {
        let attribute = format!("method=\"{unknown}\"");
        for file in [
            growth(Some(&attribute), None),
            growth(Some("method=\"rk4\""), Some(&attribute)),
        ] {
            assert_eq!(after_one_step(&file), EULER, "{file}");
            assert_eq!(
                report(&file),
                [format!(
                    "1 integration method in the file is not one Simlin has, so the model runs \
                     by Euler's method: '{unknown}'"
                )],
                "{file}"
            );
        }
    }
}
