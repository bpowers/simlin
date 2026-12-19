// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use crate::project_io;
use buffa::{EnumValue, MessageField};
use simlin_base::common::{Error, ErrorCode, ErrorKind, Result};
use simlin_base::datamodel::{
    Aux, Compat, Conveyor, DataSource, DataSourceKind, Dimension, DimensionElements,
    DimensionMapping, Dt, Equation, Extension, Flow, GraphicalFunction, GraphicalFunctionKind,
    GraphicalFunctionScale, Leakage, LoopMetadata, MacroSpec, Model, ModelGroup, Module,
    ModuleReference, Project, Queue, Rect, SimMethod, SimSpecs, Source, SpreadFlow, Stock,
    StockFlow, Unit, Variable, View, ViewElement, Visibility, view_element,
};

/// Repair a pre-#559 2022-era stored identifier so it survives the
/// salsa-boundary re-canonicalization unchanged (issue #690).
///
/// The 2022 XMILE reader stored *canonical* identifiers in `project_io`, and
/// that era's `canonicalize` left a literal period as a raw ASCII `.`. So a
/// quoted-literal-period name like `"Goal 1.5 for Temperature"` was persisted
/// in an ident field as `goal_1.5_for_temperature`. HEAD instead stores
/// display names and canonicalizes at the salsa boundary, where `canonicalize`
/// maps a raw unquoted `.` to the `·` (U+00B7) *module-hierarchy separator*.
/// Re-canonicalizing such a stored ident therefore corrupts it
/// (`goal_1·5_for_temperature`), and `model.rs` then splits the `·` into a
/// phantom submodule path that fails to resolve (`DoesNotExist` ->
/// `NotSimulatable`).
///
/// A name stored in quotes is left as it is: `canonicalize` reads a period
/// inside them as part of the name, and a name rewritten there would no longer
/// be the one the project's equations are written with.
///
/// In a stored `project_io` IDENT field any other raw `.` can ONLY be a
/// literal-period artifact: a genuine module separator is already stored as `·` (module
/// separators originate in equation TEXT, which is stored verbatim and
/// canonicalized at parse time, never in an ident field). So mapping the raw
/// `.` to the canonical-stable literal-period sentinel U+2024 (the same form a
/// quoted reference canonicalizes to today, see `LITERAL_PERIOD_SENTINEL` in
/// `common.rs`) is unambiguous and makes the stored ident -- and every quoted
/// equation reference to it -- resolve. It is idempotent (the sentinel form
/// has no raw `.`, so a second application is a no-op) and a no-op on the
/// common case (and on empty idents).
///
/// IMPORTANT: this is applied ONLY to ident-typed fields, NEVER to equation
/// text / documentation / units / graphical-function data, and NEVER to a
/// `ModuleReference` `src`/`dst`, where a raw `.` IS the genuine module/self
/// separator (`hares.area` -> `hares·area`, `self.bar` -> `self·bar`) and so
/// must keep its `·` mapping.
fn migrate_stored_ident(s: String) -> String {
    let quoted = s.len() > 1 && s.starts_with('"') && s.ends_with('"');
    if s.contains('.') && !quoted {
        s.replace('.', "\u{2024}")
    } else {
        s
    }
}

/// The error for a stored project that lacks something every writer writes: a
/// `ProtobufDecode` whose reason says what is missing. The reader refuses
/// such a project rather than invent the missing piece, and never panics on
/// one: bytes that decode are not thereby a project.
fn unreadable(reason: &str) -> Error {
    Error::new(
        ErrorKind::Import,
        ErrorCode::ProtobufDecode,
        Some(reason.to_string()),
    )
}

/// Puts where in the project a flaw was found ahead of its reason:
/// `model 'main': variable 'births': there is no equation`.
fn within(place: String) -> impl FnOnce(Error) -> Error {
    move |mut err| {
        err.details = Some(match err.details.take() {
            Some(reason) => format!("{place}: {reason}"),
            None => place,
        });
        err
    }
}

/// A variable's equation as stored, refused when the variable was stored
/// without one.
fn variable_equation(
    equation: Option<project_io::variable::Equation>,
    ident: &str,
) -> Result<Equation> {
    equation
        .ok_or_else(|| unreadable("there is no equation"))
        .and_then(Equation::try_from)
        .map_err(within(format!("variable '{ident}'")))
}

/// A variable's own graphical function as stored, when it has one.
fn variable_gf(
    gf: Option<project_io::GraphicalFunction>,
    ident: &str,
) -> Result<Option<GraphicalFunction>> {
    gf.map(GraphicalFunction::try_from)
        .transpose()
        .map_err(within(format!("variable '{ident}'")))
}

impl From<Dt> for project_io::Dt {
    fn from(dt: Dt) -> Self {
        match dt {
            Dt::Dt(value) => project_io::Dt {
                value,
                is_reciprocal: false,
            },
            Dt::Reciprocal(value) => project_io::Dt {
                value,
                is_reciprocal: true,
            },
        }
    }
}

impl From<project_io::Dt> for Dt {
    fn from(dt: project_io::Dt) -> Self {
        if dt.is_reciprocal {
            Dt::Reciprocal(dt.value)
        } else {
            Dt::Dt(dt.value)
        }
    }
}

#[test]
fn test_dt_roundtrip() {
    let cases: &[Dt] = &[Dt::Dt(7.7), Dt::Reciprocal(7.7)];
    for expected in cases {
        let expected = expected.clone();
        let actual = Dt::from(project_io::Dt::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<SimMethod> for project_io::SimMethod {
    fn from(sim_method: SimMethod) -> Self {
        match sim_method {
            SimMethod::Euler => project_io::SimMethod::Euler,
            SimMethod::RungeKutta2 => project_io::SimMethod::RungeKutta2,
            SimMethod::RungeKutta4 => project_io::SimMethod::RungeKutta4,
        }
    }
}

impl From<project_io::SimMethod> for SimMethod {
    fn from(sim_method: project_io::SimMethod) -> Self {
        match sim_method {
            project_io::SimMethod::Euler => SimMethod::Euler,
            project_io::SimMethod::RungeKutta2 => SimMethod::RungeKutta2,
            project_io::SimMethod::RungeKutta4 => SimMethod::RungeKutta4,
        }
    }
}

#[test]
fn test_sim_method_roundtrip() {
    let cases: &[SimMethod] = &[
        SimMethod::Euler,
        SimMethod::RungeKutta2,
        SimMethod::RungeKutta4,
    ];
    for &expected in cases {
        let actual = SimMethod::from(project_io::SimMethod::from(expected));
        assert_eq!(expected, actual);
    }

    // protobuf enums are open, which we should just treat as Euler
    assert_eq!(
        SimMethod::Euler,
        SimMethod::from(
            EnumValue::<project_io::SimMethod>::from(666)
                .as_known()
                .unwrap_or_default()
        )
    );
}

impl From<SimSpecs> for project_io::SimSpecs {
    fn from(sim_specs: SimSpecs) -> Self {
        project_io::SimSpecs {
            start: sim_specs.start,
            stop: sim_specs.stop,
            dt: MessageField::some(project_io::Dt::from(sim_specs.dt)),
            save_step: sim_specs.save_step.map(project_io::Dt::from).into(),
            sim_method: project_io::SimMethod::from(sim_specs.sim_method).into(),
            time_units: sim_specs.time_units,
        }
    }
}

impl From<project_io::SimSpecs> for SimSpecs {
    fn from(sim_specs: project_io::SimSpecs) -> Self {
        SimSpecs {
            start: sim_specs.start,
            stop: sim_specs.stop,
            dt: Dt::from(sim_specs.dt.into_option().unwrap_or(project_io::Dt {
                value: 1.0,
                is_reciprocal: false,
            })),
            save_step: sim_specs.save_step.map(Dt::from),
            sim_method: SimMethod::from(sim_specs.sim_method.as_known().unwrap_or_default()),
            time_units: sim_specs.time_units.filter(|s| !s.is_empty()),
        }
    }
}

#[test]
fn test_sim_specs_roundtrip() {
    let cases: &[SimSpecs] = &[
        SimSpecs {
            start: 127.0,
            stop: 129.9,
            dt: Dt::Reciprocal(4.0),
            save_step: Some(Dt::Dt(1.0)),
            sim_method: SimMethod::Euler,
            time_units: Some("years".to_string()),
        },
        SimSpecs {
            start: 127.0,
            stop: 129.9,
            dt: Dt::Dt(5.0),
            save_step: None,
            sim_method: SimMethod::RungeKutta4,
            time_units: None,
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = SimSpecs::from(project_io::SimSpecs::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<GraphicalFunctionKind> for project_io::graphical_function::Kind {
    fn from(kind: GraphicalFunctionKind) -> Self {
        match kind {
            GraphicalFunctionKind::Continuous => project_io::graphical_function::Kind::Continuous,
            GraphicalFunctionKind::Discrete => project_io::graphical_function::Kind::Discrete,
            GraphicalFunctionKind::Extrapolate => project_io::graphical_function::Kind::Extrapolate,
        }
    }
}

impl From<project_io::graphical_function::Kind> for GraphicalFunctionKind {
    fn from(kind: project_io::graphical_function::Kind) -> Self {
        match kind {
            project_io::graphical_function::Kind::Continuous => GraphicalFunctionKind::Continuous,
            project_io::graphical_function::Kind::Discrete => GraphicalFunctionKind::Discrete,
            project_io::graphical_function::Kind::Extrapolate => GraphicalFunctionKind::Extrapolate,
        }
    }
}

#[test]
fn test_graphical_function_kind_roundtrip() {
    let cases: &[GraphicalFunctionKind] = &[
        GraphicalFunctionKind::Discrete,
        GraphicalFunctionKind::Continuous,
        GraphicalFunctionKind::Extrapolate,
    ];
    for expected in cases {
        let expected = *expected;
        let actual =
            GraphicalFunctionKind::from(project_io::graphical_function::Kind::from(expected));
        assert_eq!(expected, actual);
    }

    assert_eq!(
        project_io::graphical_function::Kind::Continuous,
        EnumValue::<project_io::graphical_function::Kind>::from(666)
            .as_known()
            .unwrap_or_default()
    );
}

impl From<GraphicalFunctionScale> for project_io::graphical_function::Scale {
    fn from(scale: GraphicalFunctionScale) -> Self {
        project_io::graphical_function::Scale {
            min: scale.min,
            max: scale.max,
        }
    }
}

impl From<project_io::graphical_function::Scale> for GraphicalFunctionScale {
    fn from(scale: project_io::graphical_function::Scale) -> Self {
        GraphicalFunctionScale {
            min: scale.min,
            max: scale.max,
        }
    }
}

#[test]
fn test_graphical_function_scale_roundtrip() {
    let cases: &[GraphicalFunctionScale] = &[GraphicalFunctionScale {
        min: 1.0,
        max: 129.0,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual = GraphicalFunctionScale::from(project_io::graphical_function::Scale::from(
            expected.clone(),
        ));
        assert_eq!(expected, actual);
    }
}

impl From<GraphicalFunction> for project_io::GraphicalFunction {
    fn from(gf: GraphicalFunction) -> Self {
        project_io::GraphicalFunction {
            kind: project_io::graphical_function::Kind::from(gf.kind).into(),
            x_points: gf.x_points.unwrap_or_default(),
            y_points: gf.y_points,
            x_scale: MessageField::some(project_io::graphical_function::Scale::from(gf.x_scale)),
            y_scale: MessageField::some(project_io::graphical_function::Scale::from(gf.y_scale)),
        }
    }
}

/// A graphical function stored without one of its scales is refused. Every
/// writer writes both, and the reader does not derive one: the x scale is what
/// places the points when no x points are stored.
impl TryFrom<project_io::GraphicalFunction> for GraphicalFunction {
    type Error = Error;

    fn try_from(gf: project_io::GraphicalFunction) -> Result<Self> {
        let x_scale = gf
            .x_scale
            .into_option()
            .ok_or_else(|| unreadable("the graphical function has no x scale"))?;
        let y_scale = gf
            .y_scale
            .into_option()
            .ok_or_else(|| unreadable("the graphical function has no y scale"))?;
        Ok(GraphicalFunction {
            kind: GraphicalFunctionKind::from(gf.kind.as_known().unwrap_or_default()),
            x_points: if gf.x_points.is_empty() {
                None
            } else {
                Some(gf.x_points)
            },
            y_points: gf.y_points,
            x_scale: GraphicalFunctionScale::from(x_scale),
            y_scale: GraphicalFunctionScale::from(y_scale),
        })
    }
}

#[test]
fn test_graphical_function_roundtrip() {
    let cases: &[GraphicalFunction] = &[
        GraphicalFunction {
            kind: GraphicalFunctionKind::Continuous,
            x_points: None,
            y_points: vec![1.0, 2.0, 3.0],
            x_scale: GraphicalFunctionScale { min: 1.0, max: 7.0 },
            y_scale: GraphicalFunctionScale { min: 2.0, max: 8.0 },
        },
        GraphicalFunction {
            kind: GraphicalFunctionKind::Continuous,
            x_points: Some(vec![9.0, 9.1, 9.2]),
            y_points: vec![1.0, 2.0, 3.0],
            x_scale: GraphicalFunctionScale { min: 1.0, max: 7.0 },
            y_scale: GraphicalFunctionScale { min: 2.0, max: 8.0 },
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            GraphicalFunction::try_from(project_io::GraphicalFunction::from(expected.clone()))
                .unwrap();
        assert_eq!(expected, actual);
    }
}

fn data_source_to_proto(ds: &DataSource) -> project_io::variable::DataSource {
    let kind = match ds.kind {
        DataSourceKind::Data => project_io::variable::data_source::Kind::Data,
        DataSourceKind::Constants => project_io::variable::data_source::Kind::Constants,
        DataSourceKind::Lookups => project_io::variable::data_source::Kind::Lookups,
        DataSourceKind::Subscript => project_io::variable::data_source::Kind::Subscript,
    };
    project_io::variable::DataSource {
        kind: kind.into(),
        file: ds.file.clone(),
        tab_or_delimiter: ds.tab_or_delimiter.clone(),
        row_or_col: ds.row_or_col.clone(),
        cell: ds.cell.clone(),
    }
}

fn data_source_from_proto(ds: project_io::variable::DataSource) -> DataSource {
    let kind = match ds.kind.as_known() {
        Some(project_io::variable::data_source::Kind::Data) => DataSourceKind::Data,
        Some(project_io::variable::data_source::Kind::Constants) => DataSourceKind::Constants,
        Some(project_io::variable::data_source::Kind::Lookups) => DataSourceKind::Lookups,
        Some(project_io::variable::data_source::Kind::Subscript) => DataSourceKind::Subscript,
        None => DataSourceKind::Data,
    };
    DataSource {
        kind,
        file: ds.file,
        tab_or_delimiter: ds.tab_or_delimiter,
        row_or_col: ds.row_or_col,
        cell: ds.cell,
    }
}

fn conveyor_to_proto(c: &Conveyor) -> project_io::variable::Conveyor {
    project_io::variable::Conveyor {
        transit_time: c.transit_time.clone(),
        capacity: c.capacity.clone(),
        inflow_limit: c.inflow_limit.clone(),
        sample: c.sample.clone(),
        arrest: c.arrest.clone(),
        discrete: c.discrete,
        batch_integrity: c.batch_integrity,
        one_at_a_time: c.one_at_a_time,
        exponential_leak: c.exponential_leak,
        ignore_earlier_zone_losses: c.ignore_earlier_zone_losses,
        other_options: c.other_options.clone(),
    }
}

fn conveyor_from_proto(c: project_io::variable::Conveyor) -> Conveyor {
    Conveyor {
        transit_time: c.transit_time,
        capacity: c.capacity,
        inflow_limit: c.inflow_limit,
        sample: c.sample,
        arrest: c.arrest,
        discrete: c.discrete,
        batch_integrity: c.batch_integrity,
        one_at_a_time: c.one_at_a_time,
        exponential_leak: c.exponential_leak,
        ignore_earlier_zone_losses: c.ignore_earlier_zone_losses,
        other_options: c.other_options,
    }
}

fn leakage_to_proto(l: &Leakage) -> project_io::variable::Leakage {
    project_io::variable::Leakage {
        fraction: l.fraction.clone(),
        integers: l.integers,
        zone_start: l.zone_start.clone(),
        zone_end: l.zone_end.clone(),
    }
}

fn leakage_from_proto(l: project_io::variable::Leakage) -> Leakage {
    Leakage {
        fraction: l.fraction,
        integers: l.integers,
        zone_start: l.zone_start,
        zone_end: l.zone_end,
    }
}

fn spreadflow_to_proto(s: &SpreadFlow) -> project_io::variable::SpreadFlow {
    use SpreadFlow::*;
    use project_io::variable::spread_flow::Method;
    let (method, distrib_eq) = match s {
        Beginning => (Method::Beginning, None),
        Even => (Method::Even, None),
        Dest => (Method::Dest, None),
        Dist(eq) => (Method::Dist, Some(eq.clone())),
        Source => (Method::Source, None),
    };
    project_io::variable::SpreadFlow {
        method: method.into(),
        distrib_eq,
    }
}

fn spreadflow_from_proto(s: project_io::variable::SpreadFlow) -> SpreadFlow {
    use SpreadFlow::*;
    use project_io::variable::spread_flow::Method;
    match s.method.as_known().unwrap_or(Method::Beginning) {
        Method::Beginning => Beginning,
        Method::Even => Even,
        Method::Dest => Dest,
        Method::Dist => Dist(s.distrib_eq.unwrap_or_default()),
        Method::Source => Source,
    }
}

fn queue_to_proto(_q: &Queue) -> project_io::variable::Queue {
    // A queue has no options (XMILE §4.2); the message is a bare marker.
    project_io::variable::Queue {}
}

fn queue_from_proto(_q: project_io::variable::Queue) -> Queue {
    Queue {}
}

fn compat_to_proto(compat: &Compat) -> Option<project_io::variable::Compat> {
    if compat.is_empty() {
        return None;
    }
    Some(project_io::variable::Compat {
        active_initial: compat.active_initial.clone(),
        non_negative: Some(compat.non_negative),
        can_be_module_input: Some(compat.can_be_module_input),
        visibility: Some(project_io::variable::Visibility::from(compat.visibility).into()),
        data_source: compat.data_source.as_ref().map(data_source_to_proto).into(),
        conveyor: compat.conveyor.as_ref().map(conveyor_to_proto).into(),
        leakage: compat.leakage.as_ref().map(leakage_to_proto).into(),
        spreadflow: compat.spreadflow.as_ref().map(spreadflow_to_proto).into(),
        queue: compat.queue.as_ref().map(queue_to_proto).into(),
        overflow: compat.overflow,
    })
}

fn compat_from_proto(
    proto_compat: impl Into<Option<project_io::variable::Compat>>,
    legacy_ai: Option<String>,
    legacy_nn: bool,
    legacy_cbmi: bool,
    legacy_vis: EnumValue<project_io::variable::Visibility>,
) -> Compat {
    let legacy_vis = Visibility::from(legacy_vis.as_known().unwrap_or_default());
    match proto_compat.into() {
        Some(c) => Compat {
            active_initial: c.active_initial.or(legacy_ai),
            non_negative: c.non_negative.unwrap_or(legacy_nn),
            can_be_module_input: c.can_be_module_input.unwrap_or(legacy_cbmi),
            visibility: c
                .visibility
                .and_then(|v| v.as_known())
                .map(Visibility::from)
                .unwrap_or(legacy_vis),
            data_source: c.data_source.map(data_source_from_proto),
            conveyor: c.conveyor.map(conveyor_from_proto),
            leakage: c.leakage.map(leakage_from_proto),
            spreadflow: c.spreadflow.map(spreadflow_from_proto),
            queue: c.queue.map(queue_from_proto),
            overflow: c.overflow,
        },
        None => Compat {
            active_initial: legacy_ai,
            non_negative: legacy_nn,
            can_be_module_input: legacy_cbmi,
            visibility: legacy_vis,
            data_source: None,
            conveyor: None,
            leakage: None,
            spreadflow: None,
            queue: None,
            overflow: false,
        },
    }
}

impl From<Equation> for project_io::variable::Equation {
    fn from(eqn: Equation) -> Self {
        project_io::variable::Equation {
            equation: Some(match eqn {
                Equation::Scalar(equation) => project_io::variable::equation::Equation::Scalar(
                    project_io::variable::ScalarEquation {
                        equation,
                        initial_equation: None,
                    },
                ),
                Equation::ApplyToAll(dimension_names, equation) => {
                    project_io::variable::equation::Equation::ApplyToAll(
                        project_io::variable::ApplyToAllEquation {
                            dimension_names,
                            equation,
                            initial_equation: None,
                        },
                    )
                }
                Equation::Arrayed(dimension_names, elements, default_eq, has_except_default) => {
                    // Written true or false: the reader takes an absent flag
                    // beside a default to mean the default applies, as the
                    // protos that predate the flag meant, so a false left out
                    // would read back as true.
                    project_io::variable::equation::Equation::Arrayed(
                        project_io::variable::ArrayedEquation {
                            dimension_names,
                            elements: elements
                                .into_iter()
                                .map(|(subscript, equation, initial_equation, gf)| {
                                    project_io::variable::arrayed_equation::Element {
                                        subscript,
                                        equation,
                                        initial_equation,
                                        gf: gf.map(project_io::GraphicalFunction::from).into(),
                                    }
                                })
                                .collect(),
                            has_except_default: Some(has_except_default),
                            default_equation: default_eq,
                        },
                    )
                }
            }),
        }
    }
}

/// Extract the legacy `initial_equation` from a proto equation message.
/// Used for backward-compatible deserialization of old protobuf data.
fn extract_legacy_initial_equation(eqn: &project_io::variable::Equation) -> Option<String> {
    match eqn.equation.as_ref()? {
        project_io::variable::equation::Equation::Scalar(s) => s.initial_equation.clone(),
        project_io::variable::equation::Equation::ApplyToAll(a) => a.initial_equation.clone(),
        project_io::variable::equation::Equation::Arrayed(_) => None,
    }
}

/// An equation message whose kind is unset is refused: it is either no
/// equation at all or a kind a later schema added, and reading it as an empty
/// scalar would lose it on the next save.
impl TryFrom<project_io::variable::Equation> for Equation {
    type Error = Error;

    fn try_from(eqn: project_io::variable::Equation) -> Result<Self> {
        // `dimension_names` and each element's `subscript` are STRUCTURED ident
        // references (dimension/element names), not free equation text, and are
        // matched symmetrically through `canonicalize` against the dimension
        // DECLARATION (`get_dimensions` in variable.rs). They must be migrated
        // exactly like the declaration so a pre-#559 raw-`.` literal period
        // resolves on both sides (#690); migrating only one side yields
        // `fig·_3 != fig‥_3` -> `BadDimensionName` / a 0.0 element fallback. The
        // equation/initial-equation strings ARE free text and stay untouched.
        // A multi-dim subscript is the comma-joined element-name list the xmile
        // reader stores; every `.` in it is a literal period within a leaf name
        // (commas separate names), so migrating the whole string is correct and
        // preserves the commas.
        let Some(equation) = eqn.equation else {
            return Err(unreadable("the equation is of no kind this reader knows"));
        };
        Ok(match equation {
            project_io::variable::equation::Equation::Scalar(scalar) => {
                Equation::Scalar(scalar.equation)
            }
            project_io::variable::equation::Equation::ApplyToAll(a2a) => Equation::ApplyToAll(
                a2a.dimension_names
                    .into_iter()
                    .map(migrate_stored_ident)
                    .collect(),
                a2a.equation,
            ),
            project_io::variable::equation::Equation::Arrayed(arrayed) => {
                // Infer from default_equation presence for legacy protos
                // that predate the has_except_default field.
                let has_except = arrayed
                    .has_except_default
                    .unwrap_or(arrayed.default_equation.is_some());
                Equation::Arrayed(
                    arrayed
                        .dimension_names
                        .into_iter()
                        .map(migrate_stored_ident)
                        .collect(),
                    arrayed
                        .elements
                        .into_iter()
                        .map(|e| {
                            Ok((
                                // Migrated like the declaration (#690), then
                                // stored as the element key's canonical
                                // spelling (`from_subscript`, the one owner).
                                simlin_base::common::CanonicalElementName::from_subscript(
                                    &migrate_stored_ident(e.subscript),
                                )
                                .as_str()
                                .to_string(),
                                e.equation,
                                e.initial_equation,
                                e.gf.into_option()
                                    .map(GraphicalFunction::try_from)
                                    .transpose()?,
                            ))
                        })
                        .collect::<Result<Vec<_>>>()?,
                    arrayed.default_equation,
                    has_except,
                )
            }
        })
    }
}

#[test]
fn test_equation_roundtrip() {
    let cases: &[_] = &[
        Equation::Scalar("a+1".to_string()),
        Equation::ApplyToAll(vec!["a".to_string(), "b".to_string()], "c+2".to_string()),
        Equation::Arrayed(
            vec!["d".to_string()],
            vec![
                ("e".to_string(), "3".to_string(), None, None),
                (
                    "f".to_string(),
                    "7+1".to_string(),
                    Some("l".to_string()),
                    None,
                ),
            ],
            None,
            false,
        ),
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            Equation::try_from(project_io::variable::Equation::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

/// A default that applies only where an :EXCEPT: equation coexists with
/// others (the MDL importer's rule) is stored with the flag false when an
/// EXCEPT equation is the variable's only definition: `g[DimA] :EXCEPT: [A1] =
/// 7` leaves g[A1] undefined. The flag must survive, or the reader's inference
/// for protos that predate it makes the default fill g[A1].
#[test]
fn a_default_that_does_not_apply_still_does_not_after_a_round_trip() {
    let eq = Equation::Arrayed(
        vec!["dim_a".to_string()],
        vec![
            ("a2".to_string(), "7".to_string(), None, None),
            ("a3".to_string(), "7".to_string(), None, None),
        ],
        Some("7".to_string()),
        false,
    );
    let proto = project_io::variable::Equation::from(eq.clone());
    let Some(project_io::variable::equation::Equation::Arrayed(arrayed)) = &proto.equation else {
        panic!("expected Arrayed proto");
    };
    assert_eq!(arrayed.has_except_default, Some(false));
    assert_eq!(Equation::try_from(proto).unwrap(), eq);
}

#[test]
fn test_has_except_default_proto_roundtrip() {
    let eq = Equation::Arrayed(
        vec!["dim_a".to_string()],
        vec![("a1".to_string(), "10".to_string(), None, None)],
        None,
        true,
    );
    let proto = project_io::variable::Equation::from(eq.clone());
    let arrayed = match &proto.equation {
        Some(project_io::variable::equation::Equation::Arrayed(a)) => a,
        _ => panic!("expected Arrayed proto"),
    };
    assert_eq!(arrayed.has_except_default, Some(true));

    let roundtripped = Equation::try_from(proto).unwrap();
    assert_eq!(roundtripped, eq);
}

/// The protobuf reader stores a per-element subscript as the element key's
/// canonical spelling (`CanonicalElementName::from_subscript`), like the JSON
/// and XMILE readers: a stored `"NYC, Young"` reads back as `nyc,young`.
#[test]
fn arrayed_element_subscripts_deserialize_to_the_canonical_key() {
    let proto = project_io::variable::Equation {
        equation: Some(project_io::variable::equation::Equation::Arrayed(
            project_io::variable::ArrayedEquation {
                dimension_names: vec!["Region".to_string(), "Age".to_string()],
                elements: vec![
                    project_io::variable::arrayed_equation::Element {
                        subscript: "NYC, Young".to_string(),
                        equation: "100".to_string(),
                        initial_equation: None,
                        gf: MessageField::none(),
                    },
                    project_io::variable::arrayed_equation::Element {
                        subscript: " boston ,old".to_string(),
                        equation: "80".to_string(),
                        initial_equation: None,
                        gf: MessageField::none(),
                    },
                ],
                default_equation: None,
                has_except_default: None,
            },
        )),
    };
    let Equation::Arrayed(_, elements, _, _) = Equation::try_from(proto).unwrap() else {
        panic!("expected Arrayed");
    };
    let keys: Vec<&str> = elements.iter().map(|(k, _, _, _)| k.as_str()).collect();
    assert_eq!(keys, ["nyc,young", "boston,old"]);
}

#[test]
fn test_has_except_default_absent_defaults_to_false() {
    let proto = project_io::variable::Equation {
        equation: Some(project_io::variable::equation::Equation::Arrayed(
            project_io::variable::ArrayedEquation {
                dimension_names: vec!["dim_a".to_string()],
                elements: vec![project_io::variable::arrayed_equation::Element {
                    subscript: "a1".to_string(),
                    equation: "5".to_string(),
                    initial_equation: None,
                    gf: MessageField::none(),
                }],
                has_except_default: None,
                default_equation: None,
            },
        )),
    };
    let eq = Equation::try_from(proto).unwrap();
    match eq {
        Equation::Arrayed(_, _, _, has_except_default) => {
            assert!(!has_except_default, "absent field should default to false");
        }
        _ => panic!("expected Arrayed"),
    }
}

#[test]
fn test_legacy_proto_with_default_equation_infers_has_except() {
    // Old protos that predate has_except_default but contain default_equation
    // should infer has_except_default = true, matching the JSON loader behavior.
    let proto = project_io::variable::Equation {
        equation: Some(project_io::variable::equation::Equation::Arrayed(
            project_io::variable::ArrayedEquation {
                dimension_names: vec!["dim_a".to_string()],
                elements: vec![project_io::variable::arrayed_equation::Element {
                    subscript: "a1".to_string(),
                    equation: "5".to_string(),
                    initial_equation: None,
                    gf: MessageField::none(),
                }],
                has_except_default: None,
                default_equation: Some("10".to_string()),
            },
        )),
    };
    let eq = Equation::try_from(proto).unwrap();
    match eq {
        Equation::Arrayed(_, _, default_eq, has_except_default) => {
            assert_eq!(default_eq.as_deref(), Some("10"));
            assert!(
                has_except_default,
                "legacy proto with default_equation should infer has_except_default = true"
            );
        }
        _ => panic!("expected Arrayed"),
    }
}

#[test]
fn test_legacy_initial_equation_deserialization() {
    // Old protos with initial_equation on ScalarEquation should be readable
    let proto_eqn = project_io::variable::Equation {
        equation: Some(project_io::variable::equation::Equation::Scalar(
            project_io::variable::ScalarEquation {
                equation: "a+1".to_string(),
                initial_equation: Some("392".to_string()),
            },
        )),
    };
    let legacy = extract_legacy_initial_equation(&proto_eqn);
    assert_eq!(legacy, Some("392".to_string()));

    // Equation conversion ignores the legacy field
    let eqn = Equation::try_from(proto_eqn).unwrap();
    assert_eq!(eqn, Equation::Scalar("a+1".to_string()));
}

impl From<Visibility> for project_io::variable::Visibility {
    fn from(visibility: Visibility) -> Self {
        match visibility {
            Visibility::Private => project_io::variable::Visibility::Private,
            Visibility::Public => project_io::variable::Visibility::Public,
        }
    }
}

impl From<project_io::variable::Visibility> for Visibility {
    fn from(visibility: project_io::variable::Visibility) -> Self {
        match visibility {
            project_io::variable::Visibility::Private => Visibility::Private,
            project_io::variable::Visibility::Public => Visibility::Public,
        }
    }
}

#[test]
fn test_visibility_roundtrip() {
    let cases: &[Visibility] = &[Visibility::Private, Visibility::Public];
    for expected in cases {
        let expected = *expected;
        let actual = Visibility::from(project_io::variable::Visibility::from(expected));
        assert_eq!(expected, actual);
    }

    assert_eq!(
        project_io::variable::Visibility::Private,
        EnumValue::<project_io::variable::Visibility>::from(666)
            .as_known()
            .unwrap_or_default()
    );
}

impl From<Stock> for project_io::variable::Stock {
    fn from(stock: Stock) -> Self {
        let compat = compat_to_proto(&stock.compat);
        project_io::variable::Stock {
            ident: stock.ident,
            equation: MessageField::some(stock.equation.into()),
            documentation: stock.documentation,
            units: stock.units.unwrap_or_default(),
            inflows: stock.inflows,
            outflows: stock.outflows,
            non_negative: stock.compat.non_negative,
            can_be_module_input: stock.compat.can_be_module_input,
            visibility: project_io::variable::Visibility::from(stock.compat.visibility).into(),
            uid: stock.uid.unwrap_or_default(),
            compat: compat.into(),
        }
    }
}

impl TryFrom<project_io::variable::Stock> for Stock {
    type Error = Error;

    fn try_from(stock: project_io::variable::Stock) -> Result<Self> {
        let legacy_ai = stock
            .equation
            .as_option()
            .and_then(extract_legacy_initial_equation);
        let compat = compat_from_proto(
            stock.compat,
            legacy_ai,
            stock.non_negative,
            stock.can_be_module_input,
            stock.visibility,
        );
        let equation = variable_equation(stock.equation.into_option(), &stock.ident)?;
        Ok(Stock {
            // ident-typed fields: migrate a pre-#559 raw-`.` literal period to
            // the sentinel so re-canonicalization can't mistake it for `·`
            // (#690). inflows/outflows are flow variable names (idents).
            ident: migrate_stored_ident(stock.ident),
            equation,
            documentation: stock.documentation,
            units: if stock.units.is_empty() {
                None
            } else {
                Some(stock.units)
            },
            inflows: stock
                .inflows
                .into_iter()
                .map(migrate_stored_ident)
                .collect(),
            outflows: stock
                .outflows
                .into_iter()
                .map(migrate_stored_ident)
                .collect(),
            compat,
            ai_state: None,
            uid: if stock.uid == 0 {
                None
            } else {
                Some(stock.uid)
            },
        })
    }
}

#[test]
fn test_stock_roundtrip() {
    let cases: &[Stock] = &[
        Stock {
            ident: "blerg".to_string(),
            equation: Equation::Scalar("1+3".to_string()),
            documentation: "this is deep stuff".to_string(),
            units: None,
            inflows: vec!["inflow".to_string()],
            outflows: vec![],
            compat: Compat {
                can_be_module_input: true,
                visibility: Visibility::Public,
                ..Compat::default()
            },
            ai_state: None,
            uid: Some(42),
        },
        Stock {
            ident: "blerg2".to_string(),
            equation: Equation::Scalar("1+3".to_string()),
            documentation: "this is deep stuff".to_string(),
            units: Some("flarbles".to_string()),
            inflows: vec!["inflow".to_string()],
            outflows: vec![],
            compat: Compat::default(),
            ai_state: None,
            uid: None,
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = Stock::try_from(project_io::variable::Stock::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

#[test]
fn test_stock_proto_legacy_fields_populated() {
    let stock = Stock {
        ident: "pop".to_string(),
        equation: Equation::Scalar("100".to_string()),
        documentation: String::new(),
        units: None,
        inflows: vec![],
        outflows: vec![],
        compat: Compat {
            non_negative: true,
            can_be_module_input: true,
            visibility: Visibility::Public,
            ..Compat::default()
        },
        ai_state: None,
        uid: None,
    };
    let proto = project_io::variable::Stock::from(stock);
    assert!(proto.non_negative);
    assert!(proto.can_be_module_input);
    assert_eq!(proto.visibility, project_io::variable::Visibility::Public);
}

#[test]
fn test_stock_proto_legacy_only_deserialization() {
    let proto = project_io::variable::Stock {
        ident: "pop".to_string(),
        equation: MessageField::some(project_io::variable::Equation {
            equation: Some(project_io::variable::equation::Equation::Scalar(
                project_io::variable::ScalarEquation {
                    equation: "100".to_string(),
                    initial_equation: None,
                },
            )),
        }),
        documentation: String::new(),
        units: String::new(),
        inflows: vec![],
        outflows: vec![],
        non_negative: true,
        can_be_module_input: true,
        visibility: project_io::variable::Visibility::Public.into(),
        uid: 0,
        compat: MessageField::none(),
    };
    let stock = Stock::try_from(proto).unwrap();
    assert!(stock.compat.non_negative);
    assert!(stock.compat.can_be_module_input);
    assert_eq!(stock.compat.visibility, Visibility::Public);
}

#[test]
fn test_queue_compat_proto_roundtrip() {
    // A queue stock: datamodel -> proto -> datamodel must survive byte-identical,
    // mirroring the conveyor proto contract. `is_empty()` must see the queue.
    let stock = Stock {
        ident: "waiting".to_string(),
        equation: Equation::Scalar("0".to_string()),
        documentation: String::new(),
        units: None,
        inflows: vec!["arrivals".to_string()],
        outflows: vec!["into_service".to_string(), "balk".to_string()],
        compat: Compat {
            queue: Some(Queue {}),
            ..Compat::default()
        },
        ai_state: None,
        uid: None,
    };
    assert!(
        !stock.compat.is_empty(),
        "queue must count as non-empty compat"
    );
    let actual = Stock::try_from(project_io::variable::Stock::from(stock.clone())).unwrap();
    assert_eq!(stock, actual);
    assert!(actual.compat.queue.is_some());

    // The overflow bool rides on the outflow's compat.
    let flow = Flow {
        ident: "balk".to_string(),
        equation: Equation::Scalar("0".to_string()),
        documentation: String::new(),
        units: None,
        gf: None,
        compat: Compat {
            overflow: true,
            ..Compat::default()
        },
        ai_state: None,
        uid: None,
    };
    assert!(
        !flow.compat.is_empty(),
        "overflow must count as non-empty compat"
    );
    let actual = Flow::try_from(project_io::variable::Flow::from(flow.clone())).unwrap();
    assert_eq!(flow, actual);
    assert!(actual.compat.overflow);
}

impl From<Flow> for project_io::variable::Flow {
    fn from(flow: Flow) -> Self {
        let compat = compat_to_proto(&flow.compat);
        project_io::variable::Flow {
            ident: flow.ident,
            equation: MessageField::some(flow.equation.into()),
            documentation: flow.documentation,
            units: flow.units.unwrap_or_default(),
            gf: flow.gf.map(project_io::GraphicalFunction::from).into(),
            non_negative: flow.compat.non_negative,
            can_be_module_input: flow.compat.can_be_module_input,
            visibility: project_io::variable::Visibility::from(flow.compat.visibility).into(),
            uid: flow.uid.unwrap_or_default(),
            compat: compat.into(),
        }
    }
}

impl TryFrom<project_io::variable::Flow> for Flow {
    type Error = Error;

    fn try_from(flow: project_io::variable::Flow) -> Result<Self> {
        let legacy_ai = flow
            .equation
            .as_option()
            .and_then(extract_legacy_initial_equation);
        let compat = compat_from_proto(
            flow.compat,
            legacy_ai,
            flow.non_negative,
            flow.can_be_module_input,
            flow.visibility,
        );
        let equation = variable_equation(flow.equation.into_option(), &flow.ident)?;
        let gf = variable_gf(flow.gf.into_option(), &flow.ident)?;
        Ok(Flow {
            // ident-typed field: migrate a pre-#559 raw-`.` literal period to
            // the sentinel so re-canonicalization can't mistake it for `·` (#690).
            ident: migrate_stored_ident(flow.ident),
            equation,
            documentation: flow.documentation,
            units: if flow.units.is_empty() {
                None
            } else {
                Some(flow.units)
            },
            gf,
            compat,
            ai_state: None,
            uid: if flow.uid == 0 { None } else { Some(flow.uid) },
        })
    }
}

#[test]
fn test_flow_roundtrip() {
    let cases: &[Flow] = &[
        Flow {
            ident: "blerg".to_string(),
            equation: Equation::Scalar("1+3".to_string()),
            documentation: "this is deep stuff".to_string(),
            units: None,
            gf: None,
            compat: Compat {
                can_be_module_input: true,
                ..Compat::default()
            },
            ai_state: None,
            uid: Some(100),
        },
        Flow {
            ident: "blerg2".to_string(),
            equation: Equation::Scalar("1+3".to_string()),
            documentation: "this is deep stuff".to_string(),
            units: Some("flarbles".to_string()),
            gf: Some(GraphicalFunction {
                kind: GraphicalFunctionKind::Extrapolate,
                x_points: Some(vec![9.3, 9.1, 9.2]),
                y_points: vec![1.0, 2.0, 6.0],
                x_scale: GraphicalFunctionScale {
                    min: 1.0,
                    max: 7.01,
                },
                y_scale: GraphicalFunctionScale {
                    min: 2.0,
                    max: 8.01,
                },
            }),
            compat: Compat {
                active_initial: Some("66".to_string()),
                visibility: Visibility::Public,
                ..Compat::default()
            },
            ai_state: None,
            uid: None,
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = Flow::try_from(project_io::variable::Flow::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

impl From<Aux> for project_io::variable::Aux {
    fn from(aux: Aux) -> Self {
        let compat = compat_to_proto(&aux.compat);
        project_io::variable::Aux {
            ident: aux.ident,
            equation: MessageField::some(aux.equation.into()),
            documentation: aux.documentation,
            units: aux.units.unwrap_or_default(),
            gf: aux.gf.map(project_io::GraphicalFunction::from).into(),
            can_be_module_input: aux.compat.can_be_module_input,
            visibility: project_io::variable::Visibility::from(aux.compat.visibility).into(),
            uid: aux.uid.unwrap_or_default(),
            compat: compat.into(),
        }
    }
}

impl TryFrom<project_io::variable::Aux> for Aux {
    type Error = Error;

    fn try_from(aux: project_io::variable::Aux) -> Result<Self> {
        let legacy_ai = aux
            .equation
            .as_option()
            .and_then(extract_legacy_initial_equation);
        let compat = compat_from_proto(
            aux.compat,
            legacy_ai,
            false,
            aux.can_be_module_input,
            aux.visibility,
        );
        let equation = variable_equation(aux.equation.into_option(), &aux.ident)?;
        let gf = variable_gf(aux.gf.into_option(), &aux.ident)?;
        Ok(Aux {
            // ident-typed field: migrate a pre-#559 raw-`.` literal period to
            // the sentinel so re-canonicalization can't mistake it for `·` (#690).
            ident: migrate_stored_ident(aux.ident),
            equation,
            documentation: aux.documentation,
            units: if aux.units.is_empty() {
                None
            } else {
                Some(aux.units)
            },
            gf,
            compat,
            ai_state: None,
            uid: if aux.uid == 0 { None } else { Some(aux.uid) },
        })
    }
}

#[test]
fn test_aux_roundtrip() {
    let cases: &[Aux] = &[
        Aux {
            ident: "blerg".to_string(),
            equation: Equation::Scalar("1+3".to_string()),
            documentation: "this is deep stuff".to_string(),
            units: None,
            gf: None,
            compat: Compat {
                active_initial: Some("11".to_string()),
                visibility: Visibility::Public,
                ..Compat::default()
            },
            ai_state: None,
            uid: Some(200),
        },
        Aux {
            ident: "blerg2".to_string(),
            equation: Equation::Scalar("1+3".to_string()),
            documentation: "this is deep stuff".to_string(),
            units: Some("flarbles".to_string()),
            gf: Some(GraphicalFunction {
                kind: GraphicalFunctionKind::Extrapolate,
                x_points: Some(vec![9.3, 9.1, 9.2]),
                y_points: vec![1.0, 2.0, 6.0],
                x_scale: GraphicalFunctionScale {
                    min: 1.0,
                    max: 7.01,
                },
                y_scale: GraphicalFunctionScale {
                    min: 2.0,
                    max: 8.01,
                },
            }),
            compat: Compat {
                can_be_module_input: true,
                ..Compat::default()
            },
            ai_state: None,
            uid: None,
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = Aux::try_from(project_io::variable::Aux::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

/// Regression for issue #690: a 2022-era blob stored a quoted-literal-period
/// name (e.g. `"Goal 1.5 for Temperature"`) as the *then*-canonical ident
/// `goal_1.5_for_temperature` -- a raw ASCII `.`. On deserialize the ident
/// field must be migrated to the literal-period sentinel (U+2024) form so the
/// salsa-boundary re-canonicalization does NOT mistake the period for the `·`
/// module separator (which would split it into a phantom submodule path and
/// fail with `DoesNotExist`/`NotSimulatable`). The resulting datamodel ident
/// must contain neither a raw `.` nor a `·`.
#[test]
fn test_aux_ident_literal_period_migrated_on_deserialize() {
    let proto = project_io::variable::Aux {
        ident: "goal_1.5_for_temperature".to_string(),
        equation: MessageField::some(project_io::variable::Equation {
            equation: Some(project_io::variable::equation::Equation::Scalar(
                project_io::variable::ScalarEquation {
                    equation: "1.5".to_string(),
                    initial_equation: None,
                },
            )),
        }),
        ..Default::default()
    };
    let aux = Aux::try_from(proto).unwrap();
    assert_eq!(aux.ident, "goal_1\u{2024}5_for_temperature");
    assert!(
        !aux.ident.contains('.'),
        "migrated ident still has a raw `.`: {:?}",
        aux.ident
    );
    assert!(
        !aux.ident.contains('·'),
        "migrated ident mis-mapped the literal period to the `·` module \
         separator: {:?}",
        aux.ident
    );
    // The equation text (a scalar literal `1.5`) is NOT an ident field and
    // must be left byte-for-byte untouched by the migration.
    match aux.equation {
        Equation::Scalar(eqn) => assert_eq!(eqn, "1.5"),
        other => panic!("expected scalar equation, got {other:?}"),
    }
}

/// Regression for issue #690 (symmetry): the structured dimension/element
/// REFERENCE fields inside an Equation -- `ApplyToAll`/`Arrayed`
/// `dimension_names` and each element's `subscript` -- must be migrated the
/// same way the matching DECLARATION (`Dimension.name`/elements) is. These are
/// structured ident lists (not free equation text), stored by 2022 in raw-`.`
/// canonical form and matched symmetrically through `canonicalize` on both
/// sides (`get_dimensions` in variable.rs compares `canonicalize(reference) ==
/// canonicalize(dim.name())`). Migrating only the declaration would corrupt the
/// reference asymmetrically (`fig·_3 != fig‥_3`) and yield `BadDimensionName`.
#[test]
fn test_equation_dimension_and_subscript_references_migrated_on_deserialize() {
    // ApplyToAll dimension_names reference.
    let a2a = Equation::try_from(project_io::variable::Equation {
        equation: Some(project_io::variable::equation::Equation::ApplyToAll(
            project_io::variable::ApplyToAllEquation {
                dimension_names: vec!["fig._3".to_string()],
                equation: "1".to_string(),
                initial_equation: None,
            },
        )),
    })
    .unwrap();
    match a2a {
        Equation::ApplyToAll(dims, _) => {
            assert_eq!(dims, vec!["fig\u{2024}_3".to_string()]);
            assert!(!dims[0].contains('.') && !dims[0].contains('·'));
        }
        other => panic!("expected ApplyToAll, got {other:?}"),
    }

    // Arrayed dimension_names + per-element subscript references. The subscript
    // is the comma-joined element-name list the xmile reader stores; every `.`
    // in it is a literal period within a leaf element name (commas separate
    // names), so migrating the whole string is correct and commas are kept.
    let arrayed = Equation::try_from(project_io::variable::Equation {
        equation: Some(project_io::variable::equation::Equation::Arrayed(
            project_io::variable::ArrayedEquation {
                dimension_names: vec!["fig._3".to_string()],
                elements: vec![project_io::variable::arrayed_equation::Element {
                    subscript: "elem_1.5".to_string(),
                    equation: "1.5".to_string(),
                    initial_equation: None,
                    gf: MessageField::none(),
                }],
                has_except_default: None,
                default_equation: None,
            },
        )),
    })
    .unwrap();
    match arrayed {
        Equation::Arrayed(dims, elements, _, _) => {
            assert_eq!(dims, vec!["fig\u{2024}_3".to_string()]);
            assert_eq!(elements[0].0, "elem_1\u{2024}5");
            assert!(!elements[0].0.contains('.') && !elements[0].0.contains('·'));
            // Equation text within the element is NOT migrated.
            assert_eq!(elements[0].1, "1.5");
        }
        other => panic!("expected Arrayed, got {other:?}"),
    }
}

impl From<ModuleReference> for project_io::variable::module::Reference {
    fn from(mod_ref: ModuleReference) -> Self {
        project_io::variable::module::Reference {
            src: mod_ref.src,
            dst: mod_ref.dst,
        }
    }
}

impl From<project_io::variable::module::Reference> for ModuleReference {
    fn from(mod_ref: project_io::variable::module::Reference) -> Self {
        ModuleReference {
            src: mod_ref.src,
            dst: mod_ref.dst,
        }
    }
}

#[test]
fn test_module_reference_roundtrip() {
    let cases: &[ModuleReference] = &[ModuleReference {
        src: "foo".to_string(),
        dst: "self.bar".to_string(),
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual = ModuleReference::from(project_io::variable::module::Reference::from(
            expected.clone(),
        ));
        assert_eq!(expected, actual);
    }
}

impl From<Module> for project_io::variable::Module {
    fn from(module: Module) -> Self {
        let compat = compat_to_proto(&module.compat);
        project_io::variable::Module {
            ident: module.ident,
            model_name: module.model_name,
            documentation: module.documentation,
            units: module.units.unwrap_or_default(),
            references: module
                .references
                .into_iter()
                .map(project_io::variable::module::Reference::from)
                .collect(),
            can_be_module_input: module.compat.can_be_module_input,
            visibility: project_io::variable::Visibility::from(module.compat.visibility).into(),
            uid: module.uid.unwrap_or_default(),
            compat: compat.into(),
        }
    }
}

impl From<project_io::variable::Module> for Module {
    fn from(module: project_io::variable::Module) -> Self {
        let compat = compat_from_proto(
            module.compat,
            None,
            false,
            module.can_be_module_input,
            module.visibility,
        );
        Module {
            // ident-typed fields: migrate a pre-#559 raw-`.` literal period to
            // the sentinel so re-canonicalization can't mistake it for `·`
            // (#690). NOTE: `references` (ModuleReference src/dst) are NOT
            // migrated -- a raw `.` there is the genuine module/self separator
            // (`hares.area` -> `hares·area`), which the parser maps to `·`.
            ident: migrate_stored_ident(module.ident),
            model_name: migrate_stored_ident(module.model_name),
            documentation: module.documentation,
            units: if module.units.is_empty() {
                None
            } else {
                Some(module.units)
            },
            references: module
                .references
                .into_iter()
                .map(ModuleReference::from)
                .collect(),
            ai_state: None,
            uid: if module.uid == 0 {
                None
            } else {
                Some(module.uid)
            },
            compat,
        }
    }
}

#[test]
fn test_module_roundtrip() {
    let cases: &[Module] = &[
        Module {
            ident: "blerg".to_string(),
            model_name: "blergers".to_string(),
            documentation: "this is deep stuff".to_string(),
            units: None,
            references: vec![ModuleReference {
                src: "foo".to_string(),
                dst: "self.bar".to_string(),
            }],
            ai_state: None,
            uid: Some(300),
            compat: Compat::default(),
        },
        Module {
            ident: "blerg2".to_string(),
            model_name: "blergers2".to_string(),
            documentation: "this is deeper stuff".to_string(),
            units: Some("flarbles".to_string()),
            references: vec![],
            ai_state: None,
            uid: None,
            compat: Compat {
                can_be_module_input: true,
                visibility: Visibility::Public,
                ..Compat::default()
            },
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = Module::from(project_io::variable::Module::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<Variable> for project_io::Variable {
    fn from(var: Variable) -> Self {
        let v = match var {
            Variable::Stock(stock) => {
                project_io::variable::V::Stock(project_io::variable::Stock::from(stock))
            }
            Variable::Flow(flow) => {
                project_io::variable::V::Flow(project_io::variable::Flow::from(flow))
            }
            Variable::Aux(aux) => {
                project_io::variable::V::Aux(project_io::variable::Aux::from(aux))
            }
            Variable::Module(module) => {
                project_io::variable::V::Module(project_io::variable::Module::from(module))
            }
        };
        project_io::Variable { v: Some(v) }
    }
}

/// A variable message whose kind is unset is refused: it is either no variable
/// at all or a kind a later schema added, and dropping it would lose it on the
/// next save and leave what reads it dangling.
impl TryFrom<project_io::Variable> for Variable {
    type Error = Error;

    fn try_from(var: project_io::Variable) -> Result<Self> {
        let Some(v) = var.v else {
            return Err(unreadable("a variable is of no kind this reader knows"));
        };
        Ok(match v {
            project_io::variable::V::Stock(stock) => Variable::Stock(Stock::try_from(stock)?),
            project_io::variable::V::Flow(flow) => Variable::Flow(Flow::try_from(flow)?),
            project_io::variable::V::Aux(aux) => Variable::Aux(Aux::try_from(aux)?),
            project_io::variable::V::Module(module) => Variable::Module(Module::from(module)),
        })
    }
}

#[test]
fn test_variable_roundtrip() {
    let cases: &[Variable] = &[
        Variable::Aux(Aux {
            ident: "blerg".to_string(),
            equation: Equation::Scalar("1+3".to_string()),
            documentation: "this is deep stuff".to_string(),
            units: None,
            gf: None,
            compat: Compat {
                visibility: Visibility::Public,
                ..Compat::default()
            },
            ai_state: None,
            uid: None,
        }),
        Variable::Module(Module {
            ident: "blerg2".to_string(),
            model_name: "blergers2".to_string(),
            documentation: "this is deeper stuff".to_string(),
            units: Some("flarbles".to_string()),
            references: vec![],
            compat: Compat {
                can_be_module_input: true,
                ..Compat::default()
            },
            ai_state: None,
            uid: None,
        }),
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = Variable::try_from(project_io::Variable::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::LabelSide> for view_element::LabelSide {
    fn from(label_side: project_io::view_element::LabelSide) -> Self {
        match label_side {
            project_io::view_element::LabelSide::Top => view_element::LabelSide::Top,
            project_io::view_element::LabelSide::Left => view_element::LabelSide::Left,
            project_io::view_element::LabelSide::Center => view_element::LabelSide::Center,
            project_io::view_element::LabelSide::Bottom => view_element::LabelSide::Bottom,
            project_io::view_element::LabelSide::Right => view_element::LabelSide::Right,
        }
    }
}

impl From<view_element::LabelSide> for project_io::view_element::LabelSide {
    fn from(label_side: view_element::LabelSide) -> Self {
        match label_side {
            view_element::LabelSide::Top => project_io::view_element::LabelSide::Top,
            view_element::LabelSide::Left => project_io::view_element::LabelSide::Left,
            view_element::LabelSide::Center => project_io::view_element::LabelSide::Center,
            view_element::LabelSide::Bottom => project_io::view_element::LabelSide::Bottom,
            view_element::LabelSide::Right => project_io::view_element::LabelSide::Right,
        }
    }
}

#[test]
fn test_label_side_roundtrip() {
    let cases: &[_] = &[
        view_element::LabelSide::Top,
        view_element::LabelSide::Left,
        view_element::LabelSide::Center,
        view_element::LabelSide::Bottom,
        view_element::LabelSide::Right,
    ];
    for expected in cases {
        let expected = *expected;
        let actual =
            view_element::LabelSide::from(project_io::view_element::LabelSide::from(expected));
        assert_eq!(expected, actual);
    }

    assert_eq!(
        project_io::view_element::LabelSide::Top,
        EnumValue::<project_io::view_element::LabelSide>::from(666)
            .as_known()
            .unwrap_or_default()
    );
}

fn view_compat_to_proto(
    compat: &Option<view_element::ViewElementCompat>,
) -> Option<project_io::view_element::ViewElementCompat> {
    compat
        .as_ref()
        .map(|c| project_io::view_element::ViewElementCompat {
            width: Some(c.width),
            height: Some(c.height),
            bits: Some(c.bits),
            shape: Some(c.shape),
            name_field: c.name_field.clone(),
            tail: c.tail.clone(),
        })
}

fn view_compat_from_proto(
    compat: impl Into<Option<project_io::view_element::ViewElementCompat>>,
) -> Option<view_element::ViewElementCompat> {
    compat.into().and_then(|c| {
        // Only produce Some if at least one field was explicitly set,
        // otherwise treat a default-valued proto message as absent.
        if c.width.is_none()
            && c.height.is_none()
            && c.bits.is_none()
            && c.shape.is_none()
            && c.name_field.is_none()
            && c.tail.is_none()
        {
            return None;
        }
        Some(view_element::ViewElementCompat {
            width: c.width.unwrap_or(0.0),
            height: c.height.unwrap_or(0.0),
            shape: c.shape.unwrap_or(0),
            bits: c.bits.unwrap_or(0),
            name_field: c.name_field,
            tail: c.tail,
        })
    })
}

impl From<project_io::view_element::Aux> for view_element::Aux {
    fn from(v: project_io::view_element::Aux) -> Self {
        view_element::Aux {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: view_element::LabelSide::from(v.label_side.as_known().unwrap_or_default()),
            compat: view_compat_from_proto(v.compat),
        }
    }
}

impl From<view_element::Aux> for project_io::view_element::Aux {
    fn from(v: view_element::Aux) -> Self {
        project_io::view_element::Aux {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: project_io::view_element::LabelSide::from(v.label_side).into(),
            compat: view_compat_to_proto(&v.compat).into(),
        }
    }
}

#[test]
fn test_view_element_aux_roundtrip() {
    let cases: &[_] = &[view_element::Aux {
        name: "var1".to_string(),
        uid: 123,
        x: 2.0,
        y: 3.0,
        label_side: view_element::LabelSide::Top,
        compat: None,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual = view_element::Aux::from(project_io::view_element::Aux::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::Stock> for view_element::Stock {
    fn from(v: project_io::view_element::Stock) -> Self {
        view_element::Stock {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: view_element::LabelSide::from(v.label_side.as_known().unwrap_or_default()),
            compat: view_compat_from_proto(v.compat),
        }
    }
}

impl From<view_element::Stock> for project_io::view_element::Stock {
    fn from(v: view_element::Stock) -> Self {
        project_io::view_element::Stock {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: project_io::view_element::LabelSide::from(v.label_side).into(),
            compat: view_compat_to_proto(&v.compat).into(),
        }
    }
}

#[test]
fn test_view_element_stock_roundtrip() {
    let cases: &[_] = &[view_element::Stock {
        name: "var2".to_string(),
        uid: 123,
        x: 2.0,
        y: 3.0,
        label_side: view_element::LabelSide::Top,
        compat: None,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            view_element::Stock::from(project_io::view_element::Stock::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::FlowPoint> for view_element::FlowPoint {
    fn from(v: project_io::view_element::FlowPoint) -> Self {
        view_element::FlowPoint {
            x: v.x,
            y: v.y,
            attached_to_uid: if v.attached_to_uid > 0 {
                Some(v.attached_to_uid)
            } else {
                None
            },
        }
    }
}

impl From<view_element::FlowPoint> for project_io::view_element::FlowPoint {
    fn from(v: view_element::FlowPoint) -> Self {
        project_io::view_element::FlowPoint {
            x: v.x,
            y: v.y,
            attached_to_uid: v.attached_to_uid.unwrap_or_default(),
        }
    }
}

#[test]
fn test_view_element_flow_point_roundtrip() {
    let cases: &[_] = &[
        view_element::FlowPoint {
            x: 2.0,
            y: 3.0,
            attached_to_uid: Some(31),
        },
        view_element::FlowPoint {
            x: 4.0,
            y: 5.0,
            attached_to_uid: None,
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = view_element::FlowPoint::from(project_io::view_element::FlowPoint::from(
            expected.clone(),
        ));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::Rect> for Rect {
    fn from(v: project_io::Rect) -> Self {
        Rect {
            x: v.x,
            y: v.y,
            width: v.width,
            height: v.height,
        }
    }
}

impl From<Rect> for project_io::Rect {
    fn from(v: Rect) -> Self {
        project_io::Rect {
            x: v.x,
            y: v.y,
            width: v.width,
            height: v.height,
        }
    }
}

#[test]
fn test_offset_roundtrip() {
    let cases: &[_] = &[Rect {
        x: 7.2,
        y: 8.1,
        width: 12.3,
        height: 34.5,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual = Rect::from(project_io::Rect::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::Flow> for view_element::Flow {
    fn from(v: project_io::view_element::Flow) -> Self {
        view_element::Flow {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: view_element::LabelSide::from(v.label_side.as_known().unwrap_or_default()),
            points: v
                .points
                .into_iter()
                .map(view_element::FlowPoint::from)
                .collect(),
            compat: view_compat_from_proto(v.compat),
            label_compat: view_compat_from_proto(v.label_compat),
        }
    }
}

impl From<view_element::Flow> for project_io::view_element::Flow {
    fn from(v: view_element::Flow) -> Self {
        project_io::view_element::Flow {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: project_io::view_element::LabelSide::from(v.label_side).into(),
            points: v
                .points
                .into_iter()
                .map(project_io::view_element::FlowPoint::from)
                .collect(),
            compat: view_compat_to_proto(&v.compat).into(),
            label_compat: view_compat_to_proto(&v.label_compat).into(),
        }
    }
}

#[test]
fn test_view_element_flow_roundtrip() {
    let cases: &[_] = &[view_element::Flow {
        name: "var2".to_string(),
        uid: 123,
        x: 2.0,
        y: 3.0,
        label_side: view_element::LabelSide::Top,
        points: vec![
            view_element::FlowPoint {
                x: 6.0,
                y: 7.0,
                attached_to_uid: Some(34),
            },
            view_element::FlowPoint {
                x: 8.0,
                y: 9.0,
                attached_to_uid: None,
            },
        ],
        compat: None,
        label_compat: None,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            view_element::Flow::from(project_io::view_element::Flow::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::Link> for view_element::Link {
    fn from(v: project_io::view_element::Link) -> Self {
        let polarity = match v.polarity.as_known().unwrap_or_default() {
            project_io::view_element::link::Polarity::Positive => {
                Some(view_element::LinkPolarity::Positive)
            }
            project_io::view_element::link::Polarity::Negative => {
                Some(view_element::LinkPolarity::Negative)
            }
            project_io::view_element::link::Polarity::Unspecified => None,
        };
        view_element::Link {
            uid: v.uid,
            from_uid: v.from_uid,
            to_uid: v.to_uid,
            shape: match v
                .shape
                .unwrap_or(project_io::view_element::link::Shape::IsStraight(true))
            {
                project_io::view_element::link::Shape::Arc(angle) => {
                    view_element::LinkShape::Arc(angle)
                }
                project_io::view_element::link::Shape::IsStraight(_) => {
                    view_element::LinkShape::Straight
                }
                project_io::view_element::link::Shape::MultiPoint(points) => {
                    view_element::LinkShape::MultiPoint(
                        points
                            .points
                            .into_iter()
                            .map(view_element::FlowPoint::from)
                            .collect(),
                    )
                }
            },
            polarity,
        }
    }
}

impl From<view_element::Link> for project_io::view_element::Link {
    fn from(v: view_element::Link) -> Self {
        let polarity = match v.polarity {
            Some(view_element::LinkPolarity::Positive) => {
                project_io::view_element::link::Polarity::Positive
            }
            Some(view_element::LinkPolarity::Negative) => {
                project_io::view_element::link::Polarity::Negative
            }
            None => project_io::view_element::link::Polarity::Unspecified,
        };
        project_io::view_element::Link {
            uid: v.uid,
            from_uid: v.from_uid,
            to_uid: v.to_uid,
            shape: match v.shape {
                view_element::LinkShape::Arc(angle) => {
                    Some(project_io::view_element::link::Shape::Arc(angle))
                }
                view_element::LinkShape::Straight => {
                    Some(project_io::view_element::link::Shape::IsStraight(true))
                }
                view_element::LinkShape::MultiPoint(points) => {
                    Some(project_io::view_element::link::Shape::MultiPoint(
                        project_io::view_element::link::LinkPoints {
                            points: points
                                .into_iter()
                                .map(project_io::view_element::FlowPoint::from)
                                .collect(),
                        },
                    ))
                }
            },
            polarity: polarity.into(),
        }
    }
}

#[test]
fn test_view_element_link_roundtrip() {
    let cases: &[_] = &[
        view_element::Link {
            uid: 123,
            from_uid: 21,
            to_uid: 22,
            shape: view_element::LinkShape::Straight,
            polarity: None,
        },
        view_element::Link {
            uid: 123,
            from_uid: 21,
            to_uid: 22,
            shape: view_element::LinkShape::Arc(351.0),
            polarity: Some(view_element::LinkPolarity::Positive),
        },
        view_element::Link {
            uid: 123,
            from_uid: 21,
            to_uid: 22,
            shape: view_element::LinkShape::MultiPoint(vec![
                view_element::FlowPoint {
                    x: 6.0,
                    y: 7.0,
                    attached_to_uid: Some(34),
                },
                view_element::FlowPoint {
                    x: 8.0,
                    y: 9.0,
                    attached_to_uid: None,
                },
            ]),
            polarity: Some(view_element::LinkPolarity::Negative),
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            view_element::Link::from(project_io::view_element::Link::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::Module> for view_element::Module {
    fn from(v: project_io::view_element::Module) -> Self {
        view_element::Module {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: view_element::LabelSide::from(v.label_side.as_known().unwrap_or_default()),
        }
    }
}

impl From<view_element::Module> for project_io::view_element::Module {
    fn from(v: view_element::Module) -> Self {
        project_io::view_element::Module {
            name: v.name,
            uid: v.uid,
            x: v.x,
            y: v.y,
            label_side: project_io::view_element::LabelSide::from(v.label_side).into(),
        }
    }
}

#[test]
fn test_view_element_module_roundtrip() {
    let cases: &[_] = &[view_element::Module {
        name: "var3".to_string(),
        uid: 123,
        x: 2.0,
        y: 3.0,
        label_side: view_element::LabelSide::Top,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            view_element::Module::from(project_io::view_element::Module::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::Alias> for view_element::Alias {
    fn from(v: project_io::view_element::Alias) -> Self {
        view_element::Alias {
            uid: v.uid,
            alias_of_uid: v.alias_of_uid,
            x: v.x,
            y: v.y,
            label_side: view_element::LabelSide::from(v.label_side.as_known().unwrap_or_default()),
            compat: view_compat_from_proto(v.compat),
        }
    }
}

impl From<view_element::Alias> for project_io::view_element::Alias {
    fn from(v: view_element::Alias) -> Self {
        project_io::view_element::Alias {
            uid: v.uid,
            alias_of_uid: v.alias_of_uid,
            x: v.x,
            y: v.y,
            label_side: project_io::view_element::LabelSide::from(v.label_side).into(),
            compat: view_compat_to_proto(&v.compat).into(),
        }
    }
}

#[test]
fn test_view_element_alias_roundtrip() {
    let cases: &[_] = &[view_element::Alias {
        uid: 123,
        alias_of_uid: 124,
        x: 2.0,
        y: 3.0,
        label_side: view_element::LabelSide::Top,
        compat: None,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            view_element::Alias::from(project_io::view_element::Alias::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl From<project_io::view_element::Cloud> for view_element::Cloud {
    fn from(v: project_io::view_element::Cloud) -> Self {
        view_element::Cloud {
            uid: v.uid,
            flow_uid: v.flow_uid,
            x: v.x,
            y: v.y,
            compat: view_compat_from_proto(v.compat),
        }
    }
}

impl From<view_element::Cloud> for project_io::view_element::Cloud {
    fn from(v: view_element::Cloud) -> Self {
        project_io::view_element::Cloud {
            uid: v.uid,
            flow_uid: v.flow_uid,
            x: v.x,
            y: v.y,
            compat: view_compat_to_proto(&v.compat).into(),
        }
    }
}

impl From<project_io::view_element::Group> for view_element::Group {
    fn from(v: project_io::view_element::Group) -> Self {
        view_element::Group {
            uid: v.uid,
            name: v.name,
            x: v.x,
            y: v.y,
            width: v.width,
            height: v.height,
            is_mdl_view_marker: v.is_mdl_view_marker,
        }
    }
}

impl From<view_element::Group> for project_io::view_element::Group {
    fn from(v: view_element::Group) -> Self {
        project_io::view_element::Group {
            uid: v.uid,
            name: v.name,
            x: v.x,
            y: v.y,
            width: v.width,
            height: v.height,
            is_mdl_view_marker: v.is_mdl_view_marker,
        }
    }
}

#[test]
fn test_view_element_cloud_roundtrip() {
    let cases: &[_] = &[view_element::Cloud {
        uid: 123,
        flow_uid: 124,
        x: 2.0,
        y: 3.0,
        compat: None,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            view_element::Cloud::from(project_io::view_element::Cloud::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

/// A view element message whose kind is unset is refused: it is either no
/// element at all or a kind a later schema added, and dropping it would lose
/// it on the next save.
impl TryFrom<project_io::ViewElement> for ViewElement {
    type Error = Error;

    fn try_from(v: project_io::ViewElement) -> Result<Self> {
        let Some(element) = v.element else {
            return Err(unreadable("a view element is of no kind this reader knows"));
        };
        Ok(match element {
            project_io::view_element::Element::Aux(v) => {
                ViewElement::Aux(view_element::Aux::from(v))
            }
            project_io::view_element::Element::Stock(v) => {
                ViewElement::Stock(view_element::Stock::from(v))
            }
            project_io::view_element::Element::Flow(v) => {
                ViewElement::Flow(view_element::Flow::from(v))
            }
            project_io::view_element::Element::Link(v) => {
                ViewElement::Link(view_element::Link::from(v))
            }
            project_io::view_element::Element::Module(v) => {
                ViewElement::Module(view_element::Module::from(v))
            }
            project_io::view_element::Element::Alias(v) => {
                ViewElement::Alias(view_element::Alias::from(v))
            }
            project_io::view_element::Element::Cloud(v) => {
                ViewElement::Cloud(view_element::Cloud::from(v))
            }
            project_io::view_element::Element::Group(v) => {
                ViewElement::Group(view_element::Group::from(v))
            }
        })
    }
}

impl From<ViewElement> for project_io::ViewElement {
    fn from(v: ViewElement) -> Self {
        project_io::ViewElement {
            element: Some(match v {
                ViewElement::Aux(v) => {
                    project_io::view_element::Element::Aux(project_io::view_element::Aux::from(v))
                }
                ViewElement::Stock(v) => project_io::view_element::Element::Stock(
                    project_io::view_element::Stock::from(v),
                ),
                ViewElement::Flow(v) => {
                    project_io::view_element::Element::Flow(project_io::view_element::Flow::from(v))
                }
                ViewElement::Link(v) => {
                    project_io::view_element::Element::Link(project_io::view_element::Link::from(v))
                }
                ViewElement::Module(v) => project_io::view_element::Element::Module(
                    project_io::view_element::Module::from(v),
                ),
                ViewElement::Alias(v) => project_io::view_element::Element::Alias(
                    project_io::view_element::Alias::from(v),
                ),
                ViewElement::Cloud(v) => project_io::view_element::Element::Cloud(
                    project_io::view_element::Cloud::from(v),
                ),
                ViewElement::Group(v) => project_io::view_element::Element::Group(
                    project_io::view_element::Group::from(v),
                ),
            }),
        }
    }
}

#[test]
fn test_view_element_roundtrip() {
    let cases: &[_] = &[
        ViewElement::Cloud(view_element::Cloud {
            uid: 123,
            flow_uid: 124,
            x: 2.0,
            y: 3.0,
            compat: None,
        }),
        ViewElement::Group(view_element::Group {
            uid: 200,
            name: "Economic Sector".to_string(),
            x: 150.0,
            y: 175.0,
            width: 200.0,
            height: 150.0,
            is_mdl_view_marker: false,
        }),
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual =
            ViewElement::try_from(project_io::ViewElement::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

impl From<View> for project_io::View {
    fn from(view: View) -> Self {
        match view {
            View::StockFlow(view) => {
                let (name, has_name) = match view.name {
                    Some(name) => (name, true),
                    None => (String::new(), false),
                };

                project_io::View {
                    kind: project_io::view::ViewType::StockFlow.into(),
                    elements: view
                        .elements
                        .into_iter()
                        .map(project_io::ViewElement::from)
                        .collect(),
                    view_box: MessageField::some(view.view_box.into()),
                    zoom: view.zoom,
                    use_lettered_polarity: view.use_lettered_polarity,
                    name,
                    has_name,
                    font: view.font,
                    sketch_compat: view.sketch_compat.map(sketch_compat_to_proto).into(),
                }
            }
        }
    }
}

impl TryFrom<project_io::View> for View {
    type Error = Error;

    fn try_from(view: project_io::View) -> Result<Self> {
        let project_io::View {
            elements,
            view_box,
            zoom,
            use_lettered_polarity,
            name,
            has_name,
            font,
            sketch_compat,
            // A view is a stock-and-flow view, the one kind there is.
            kind: _,
        } = view;

        let elements = elements
            .into_iter()
            .map(ViewElement::try_from)
            .collect::<Result<Vec<_>>>()?;
        Ok(View::StockFlow(StockFlow {
            name: if has_name || !name.is_empty() {
                Some(name)
            } else {
                None
            },
            elements: elements.into(),
            view_box: view_box.map(Rect::from).unwrap_or_default(),
            zoom: if simlin_base::float::approx_eq(zoom, 0.0) {
                1.0
            } else {
                zoom
            },
            use_lettered_polarity,
            font,
            sketch_compat: sketch_compat.into_option().map(sketch_compat_from_proto),
        }))
    }
}

fn sketch_compat_to_proto(
    compat: view_element::StockFlowSketchCompat,
) -> project_io::view::SketchCompat {
    use project_io::view::sketch_compat::{Link, Point, Segment};
    project_io::view::SketchCompat {
        segments: compat
            .segments
            .into_iter()
            .map(|s| Segment {
                x_offset: s.x_offset,
                y_offset: s.y_offset,
            })
            .collect(),
        links: compat
            .links
            .into_iter()
            .map(|l| Link {
                uid: l.uid,
                field4: l.field4,
                field10: l.field10,
                control_point: l.control_point.map(|(x, y)| Point { x, y }).into(),
            })
            .collect(),
    }
}

fn sketch_compat_from_proto(
    compat: project_io::view::SketchCompat,
) -> view_element::StockFlowSketchCompat {
    view_element::StockFlowSketchCompat {
        segments: compat
            .segments
            .into_iter()
            .map(|s| view_element::SketchSegmentCompat {
                x_offset: s.x_offset,
                y_offset: s.y_offset,
            })
            .collect(),
        links: compat
            .links
            .into_iter()
            .map(|l| view_element::LinkSketchCompat {
                uid: l.uid,
                field4: l.field4,
                field10: l.field10,
                control_point: l.control_point.into_option().map(|p| (p.x, p.y)),
            })
            .collect(),
    }
}

#[test]
fn test_view_roundtrip_preserves_explicit_empty_title() {
    let view = View::StockFlow(StockFlow {
        name: Some(String::new()),
        elements: vec![].into(),
        view_box: Rect::default(),
        zoom: 1.0,
        use_lettered_polarity: false,
        font: None,
        sketch_compat: None,
    });

    let roundtrip = View::try_from(project_io::View::from(view)).unwrap();
    let View::StockFlow(stock_flow) = roundtrip;
    assert_eq!(
        stock_flow.name,
        Some(String::new()),
        "explicit empty titles should not collapse to None"
    );
}

#[test]
fn test_view_roundtrip_preserves_absent_title() {
    let view = View::StockFlow(StockFlow {
        name: None,
        elements: vec![].into(),
        view_box: Rect::default(),
        zoom: 1.0,
        use_lettered_polarity: false,
        font: None,
        sketch_compat: None,
    });

    let roundtrip = View::try_from(project_io::View::from(view)).unwrap();
    let View::StockFlow(stock_flow) = roundtrip;
    assert_eq!(stock_flow.name, None);
}

#[test]
fn test_view_deserialize_keeps_nonempty_name_without_presence_flag() {
    let proto = project_io::View {
        kind: project_io::view::ViewType::StockFlow.into(),
        elements: vec![],
        view_box: MessageField::some(project_io::Rect::from(Rect::default())),
        zoom: 1.0,
        use_lettered_polarity: false,
        name: "Overview".to_string(),
        has_name: false,
        font: None,
        ..Default::default()
    };

    let view = View::try_from(proto).unwrap();
    let View::StockFlow(stock_flow) = view;
    assert_eq!(stock_flow.name.as_deref(), Some("Overview"));
}

impl From<Model> for project_io::Model {
    fn from(mut model: Model) -> Self {
        use simlin_base::canonicalize;

        // Sort ALL variables by their canonical identifier for deterministic ordering
        // This ensures consistent proto serialization regardless of file order or variable type
        model
            .variables
            .sort_by_cached_key(|a| canonicalize(a.get_ident()).into_owned());

        project_io::Model {
            name: model.name,
            variables: model
                .variables
                .into_iter()
                .map(project_io::Variable::from)
                .collect(),
            views: model
                .views
                .into_iter()
                .map(project_io::View::from)
                .collect(),
            loop_metadata: model
                .loop_metadata
                .into_iter()
                .map(project_io::LoopMetadata::from)
                .collect(),
            groups: model
                .groups
                .into_iter()
                .map(project_io::ModelGroup::from)
                .collect(),
            macro_spec: model.macro_spec.map(project_io::MacroSpec::from).into(),
            sim_specs: model.sim_specs.map(project_io::SimSpecs::from).into(),
        }
    }
}

impl From<LoopMetadata> for project_io::LoopMetadata {
    fn from(loop_metadata: LoopMetadata) -> Self {
        project_io::LoopMetadata {
            uids: loop_metadata.uids,
            deleted: loop_metadata.deleted,
            name: loop_metadata.name,
            description: loop_metadata.description,
        }
    }
}

impl From<project_io::LoopMetadata> for LoopMetadata {
    fn from(loop_metadata: project_io::LoopMetadata) -> Self {
        LoopMetadata {
            uids: loop_metadata.uids,
            deleted: loop_metadata.deleted,
            name: loop_metadata.name,
            description: loop_metadata.description,
        }
    }
}

impl From<MacroSpec> for project_io::MacroSpec {
    fn from(macro_spec: MacroSpec) -> Self {
        project_io::MacroSpec {
            parameters: macro_spec.parameters,
            primary_output: macro_spec.primary_output,
            additional_outputs: macro_spec.additional_outputs,
        }
    }
}

impl From<project_io::MacroSpec> for MacroSpec {
    fn from(macro_spec: project_io::MacroSpec) -> Self {
        // parameters / primary_output / additional_outputs are variable idents
        // of the macro body: migrate a pre-#559 raw-`.` literal period to the
        // sentinel so re-canonicalization can't mistake it for `·` (#690).
        MacroSpec {
            parameters: macro_spec
                .parameters
                .into_iter()
                .map(migrate_stored_ident)
                .collect(),
            primary_output: migrate_stored_ident(macro_spec.primary_output),
            additional_outputs: macro_spec
                .additional_outputs
                .into_iter()
                .map(migrate_stored_ident)
                .collect(),
        }
    }
}

impl From<ModelGroup> for project_io::ModelGroup {
    fn from(group: ModelGroup) -> Self {
        project_io::ModelGroup {
            name: group.name,
            doc: group.doc.unwrap_or_default(),
            parent: group.parent.unwrap_or_default(),
            members: group.members,
            run_enabled: group.run_enabled,
        }
    }
}

impl From<project_io::ModelGroup> for ModelGroup {
    fn from(group: project_io::ModelGroup) -> Self {
        ModelGroup {
            name: group.name,
            doc: if group.doc.is_empty() {
                None
            } else {
                Some(group.doc)
            },
            parent: if group.parent.is_empty() {
                None
            } else {
                Some(group.parent)
            },
            members: group.members,
            run_enabled: group.run_enabled,
        }
    }
}

#[test]
fn test_model_group_roundtrip() {
    let cases: &[ModelGroup] = &[
        ModelGroup::default(),
        ModelGroup {
            name: "Control Panel".to_string(),
            doc: None,
            parent: None,
            members: vec!["alpha".to_string(), "beta".to_string()],
            run_enabled: false,
        },
        ModelGroup {
            name: "Financial Sector".to_string(),
            doc: Some("Economic variables".to_string()),
            parent: Some("Control Panel".to_string()),
            members: vec!["revenue".to_string(), "cost".to_string()],
            run_enabled: true,
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = ModelGroup::from(project_io::ModelGroup::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

impl TryFrom<project_io::Model> for Model {
    type Error = Error;

    fn try_from(model: project_io::Model) -> Result<Self> {
        use simlin_base::canonicalize;

        let in_this_model = || within(format!("model '{}'", model.name));
        let mut variables = model
            .variables
            .into_iter()
            .map(Variable::try_from)
            .collect::<Result<Vec<Variable>>>()
            .map_err(in_this_model())?;
        let views = model
            .views
            .into_iter()
            .map(View::try_from)
            .collect::<Result<Vec<View>>>()
            .map_err(in_this_model())?;
        // Sort variables by canonical identifier for deterministic ordering
        variables.sort_by_cached_key(|a| canonicalize(a.get_ident()).into_owned());

        Ok(Model {
            // ident-typed field: migrate a pre-#559 raw-`.` literal period to
            // the sentinel so re-canonicalization can't mistake it for `·` (#690).
            name: migrate_stored_ident(model.name),
            sim_specs: model.sim_specs.into_option().map(SimSpecs::from),
            variables: variables.into(),
            views,
            loop_metadata: model
                .loop_metadata
                .into_iter()
                .map(LoopMetadata::from)
                .collect(),
            groups: model.groups.into_iter().map(ModelGroup::from).collect(),
            macro_spec: model.macro_spec.map(MacroSpec::from),
        })
    }
}

#[test]
fn test_model_with_loop_metadata_roundtrip() {
    let cases: &[Model] = &[Model {
        name: "test_model".to_string(),
        sim_specs: None,
        variables: vec![Variable::Stock(Stock {
            ident: "stock1".to_string(),
            equation: Equation::Scalar("1".to_string()),
            documentation: "".to_string(),
            units: None,
            inflows: vec![],
            outflows: vec![],
            compat: Compat::default(),
            ai_state: None,
            uid: Some(1),
        })]
        .into(),
        views: vec![],
        loop_metadata: vec![
            LoopMetadata {
                uids: vec![1, 2, 3, 1],
                deleted: false,
                name: "Reinforcing Loop".to_string(),
                description: "This is a reinforcing feedback loop".to_string(),
            },
            LoopMetadata {
                uids: vec![4, 5, 6, 4],
                deleted: true,
                name: "Balancing Loop".to_string(),
                description: "This is a balancing feedback loop".to_string(),
            },
        ],
        groups: vec![],
        macro_spec: None,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual = Model::try_from(project_io::Model::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

/// macros.AC1.4 (protobuf half): a macro-bearing model -- one whose
/// `macro_spec` is `Some` with non-empty parameters, a primary output, and
/// additional outputs, plus a body variable -- round-trips losslessly through
/// `project_io::Model`. The `None` case confirms ordinary models are
/// unaffected.
#[test]
fn test_model_with_macro_spec_roundtrip() {
    let cases: &[Model] = &[
        Model {
            name: "smooth_macro".to_string(),
            sim_specs: None,
            variables: vec![Variable::Aux(Aux {
                ident: "result".to_string(),
                equation: Equation::Scalar("input * gain".to_string()),
                documentation: "".to_string(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(1),
                compat: Compat::default(),
            })]
            .into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: Some(MacroSpec {
                parameters: vec!["input".to_string(), "gain".to_string()],
                primary_output: "result".to_string(),
                additional_outputs: vec!["residual".to_string()],
            }),
        },
        // A non-macro model must still round-trip with macro_spec: None.
        Model {
            name: "ordinary_model".to_string(),
            sim_specs: None,
            variables: vec![Variable::Aux(Aux {
                ident: "x".to_string(),
                equation: Equation::Scalar("1".to_string()),
                documentation: "".to_string(),
                units: None,
                gf: None,
                ai_state: None,
                uid: Some(1),
                compat: Compat::default(),
            })]
            .into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: None,
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = Model::try_from(project_io::Model::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

#[test]
fn test_model_with_groups_roundtrip() {
    let cases: &[Model] = &[Model {
        name: "test_model_with_groups".to_string(),
        sim_specs: None,
        variables: vec![Variable::Stock(Stock {
            ident: "stock1".to_string(),
            equation: Equation::Scalar("1".to_string()),
            documentation: "".to_string(),
            units: None,
            inflows: vec![],
            outflows: vec![],
            compat: Compat::default(),
            ai_state: None,
            uid: Some(1),
        })]
        .into(),
        views: vec![],
        loop_metadata: vec![],
        groups: vec![
            ModelGroup {
                name: "Control Panel".to_string(),
                doc: None,
                parent: None,
                members: vec!["stock1".to_string()],
                run_enabled: false,
            },
            ModelGroup {
                name: "Financial Sector".to_string(),
                doc: Some("Economic variables".to_string()),
                parent: Some("Control Panel".to_string()),
                members: vec![],
                run_enabled: true,
            },
        ],
        macro_spec: None,
    }];
    for expected in cases {
        let expected = expected.clone();
        let actual = Model::try_from(project_io::Model::from(expected.clone())).unwrap();
        assert_eq!(expected, actual);
    }
}

impl From<Dimension> for project_io::Dimension {
    fn from(dimension: Dimension) -> Self {
        // Keep maps_to for backward compat with simple positional mappings
        let maps_to = dimension.maps_to().map(|s| s.to_owned());
        let mappings = dimension
            .mappings
            .iter()
            .map(|m| project_io::dimension::DimensionMapping {
                target: m.target.clone(),
                entries: m
                    .element_map
                    .iter()
                    .map(
                        |(from, to)| project_io::dimension::dimension_mapping::ElementMapEntry {
                            from_element: from.clone(),
                            to_element: to.clone(),
                        },
                    )
                    .collect(),
            })
            .collect();
        let dim = match dimension.elements {
            DimensionElements::Indexed(size) => {
                project_io::dimension::Dimension::Size(project_io::dimension::DimensionSize {
                    size,
                })
            }
            DimensionElements::Named(elements) => project_io::dimension::Dimension::Elements(
                project_io::dimension::DimensionElements { elements },
            ),
        };
        project_io::Dimension {
            name: dimension.name,
            obsolete_elements: vec![],
            dimension: Some(dim),
            maps_to,
            mappings,
            parent: dimension.parent,
        }
    }
}

impl From<project_io::Dimension> for Dimension {
    fn from(dimension: project_io::Dimension) -> Self {
        // Dimension and element names are leaf idents: migrate a pre-#559
        // raw-`.` literal period to the sentinel so re-canonicalization can't
        // mistake it for the `·` module separator (#690).
        let elements = if let Some(dim) = dimension.dimension {
            match dim {
                project_io::dimension::Dimension::Elements(elements) => DimensionElements::Named(
                    elements
                        .elements
                        .into_iter()
                        .map(migrate_stored_ident)
                        .collect(),
                ),
                project_io::dimension::Dimension::Size(size) => {
                    DimensionElements::Indexed(size.size)
                }
            }
        } else {
            // originally we ignored dimensions with only indexes -- treat that as a fallback
            DimensionElements::Named(
                dimension
                    .obsolete_elements
                    .into_iter()
                    .map(migrate_stored_ident)
                    .collect(),
            )
        };

        // Prefer the new `mappings` repeated field; fall back to the legacy
        // `maps_to` scalar for backward compatibility with old protos. The
        // mapping target is a dimension ident and the element-map endpoints are
        // element idents, so all are migrated like the dimension name above.
        let mappings = if !dimension.mappings.is_empty() {
            dimension
                .mappings
                .into_iter()
                .map(|m| DimensionMapping {
                    target: migrate_stored_ident(m.target),
                    element_map: m
                        .entries
                        .into_iter()
                        .map(|e| {
                            (
                                migrate_stored_ident(e.from_element),
                                migrate_stored_ident(e.to_element),
                            )
                        })
                        .collect(),
                })
                .collect()
        } else if let Some(target) = dimension.maps_to {
            vec![DimensionMapping {
                target: migrate_stored_ident(target),
                element_map: vec![],
            }]
        } else {
            vec![]
        };

        let parent = dimension.parent.map(migrate_stored_ident);

        Dimension {
            name: migrate_stored_ident(dimension.name),
            elements,
            mappings,
            parent,
        }
    }
}

impl From<project_io::source::Extension> for Extension {
    fn from(ext: project_io::source::Extension) -> Self {
        match ext {
            project_io::source::Extension::Unspecified => Extension::Unspecified,
            project_io::source::Extension::Xmile => Extension::Xmile,
            project_io::source::Extension::Vensim => Extension::Vensim,
        }
    }
}

impl From<Extension> for project_io::source::Extension {
    fn from(ext: Extension) -> Self {
        match ext {
            Extension::Unspecified => project_io::source::Extension::Unspecified,
            Extension::Xmile => project_io::source::Extension::Xmile,
            Extension::Vensim => project_io::source::Extension::Vensim,
        }
    }
}

impl From<Source> for project_io::Source {
    fn from(source: Source) -> Self {
        project_io::Source {
            extension: project_io::source::Extension::from(source.extension).into(),
            content: source.content,
        }
    }
}

impl From<project_io::Source> for Source {
    fn from(source: project_io::Source) -> Self {
        Source {
            extension: source.extension.as_known().unwrap_or_default().into(),
            content: source.content,
        }
    }
}

impl From<Unit> for project_io::Unit {
    fn from(unit: Unit) -> Self {
        project_io::Unit {
            name: unit.name,
            equation: unit.equation.unwrap_or_default(),
            disabled: unit.disabled,
            alias: unit.aliases,
        }
    }
}

impl From<project_io::Unit> for Unit {
    fn from(unit: project_io::Unit) -> Self {
        Unit {
            name: unit.name,
            equation: if unit.equation.is_empty() {
                None
            } else {
                Some(unit.equation)
            },
            disabled: unit.disabled,
            aliases: unit.alias,
        }
    }
}

impl From<Project> for project_io::Project {
    fn from(project: Project) -> Self {
        project_io::Project {
            name: project.name,
            sim_specs: MessageField::some(project_io::SimSpecs::from(project.sim_specs)),
            dimensions: project
                .dimensions
                .into_iter()
                .map(project_io::Dimension::from)
                .collect(),
            units: project
                .units
                .into_iter()
                .map(project_io::Unit::from)
                .collect(),
            models: project
                .models
                .into_iter()
                .map(project_io::Model::from)
                .collect(),
            source: project.source.map(project_io::Source::from).into(),
        }
    }
}

/// A project stored without simulation specs is refused: there is no run to
/// give it, and every writer writes them. An empty buffer decodes to such a
/// message.
impl TryFrom<project_io::Project> for Project {
    type Error = Error;

    fn try_from(project: project_io::Project) -> Result<Self> {
        let sim_specs = project
            .sim_specs
            .into_option()
            .ok_or_else(|| unreadable("the project has no simulation specs"))?;
        let models = project
            .models
            .into_iter()
            .map(Model::try_from)
            .collect::<Result<Vec<Model>>>()?;
        Ok(Project {
            name: project.name,
            sim_specs: SimSpecs::from(sim_specs),
            dimensions: project
                .dimensions
                .into_iter()
                .map(Dimension::from)
                .collect(),
            units: project.units.into_iter().map(Unit::from).collect(),
            models,
            source: project.source.map(|source| source.into()),
            // ISEE's AI information (this record and each variable's
            // `ai_state`) is not stored: keeping ISEE's provenance record is
            // outside the engine's scope, and the schema has no field for it.
            ai_information: None,
        })
    }
}

pub fn serialize(project: &Project) -> Result<project_io::Project> {
    Ok(project_io::Project::from(project.clone()))
}

/// The project a stored message holds, or a `ProtobufDecode` error saying what
/// the message lacks.
///
/// Total: any message that decodes is either read or refused, never a panic.
/// Bytes that decode are not thereby a project (an empty buffer decodes to the
/// default message), and a host opening stored bytes must get an error it can
/// show. A message is refused when it lacks what every writer writes and the
/// reader has no reading for: the project's simulation specs, a variable's
/// kind or equation, an equation's kind, a view element's kind, a graphical
/// function's scales. Every other absent field has the reading the schema
/// gives it.
pub fn deserialize(project: project_io::Project) -> Result<Project> {
    Project::try_from(project)
}

pub fn deserialize_view(view: project_io::View) -> Result<View> {
    View::try_from(view)
}

pub fn deserialize_graphical_function(
    gf: project_io::GraphicalFunction,
) -> Result<GraphicalFunction> {
    GraphicalFunction::try_from(gf)
}

#[cfg(test)]
fn make_test_project(variables: Vec<Variable>, dimensions: Vec<Dimension>) -> Project {
    use simlin_base::datamodel::{self, SimMethod};
    Project {
        name: "test".to_string(),
        sim_specs: SimSpecs {
            start: 0.0,
            stop: 1.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        },
        dimensions,
        units: vec![],
        models: vec![datamodel::Model {
            name: "main".to_string(),
            sim_specs: None,
            variables: variables.into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: None,
        }],
        source: Default::default(),
        ai_information: None,
    }
}

/// End-to-end regression for issue #690. A 2022-era blob stored a
/// quoted-literal-period variable name as its *then*-canonical ident with a
/// raw `.` (`goal_1.5_for_temperature`), and stored equation references to it
/// as the quoted display form (`"Goal 1.5 for Temperature"`). At HEAD, without
/// load-time ident migration, deserializing the blob and compiling it silently
/// fails to simulate: the salsa-boundary re-canonicalization turns the stored
/// ident's raw `.` into the `·` module separator, which `model.rs` splits into
/// a phantom submodule path -> `DoesNotExist` -> `NotSimulatable`.
///
/// The fix migrates the raw-`.` ident field to the literal-period sentinel on
/// deserialize, so both the period-named variable AND its quoted referrer
/// (which canonicalizes to the same sentinel form) resolve, and the model
/// compiles and simulates. This test drives the *real* protobuf-deserialize
/// path (`Project::from(project_io::Project)`) that the migration lives on.
#[test]
fn test_quoted_period_ident_simulates_after_deserialize_690() {
    use simlin_engine::test_common::TestProject;

    // The variable's stored ident is the pre-#559 2022 canonical form with a
    // raw `.`; its referrer uses the quoted display form, exactly as a 2022
    // XMILE blob would have persisted them.
    let stored_ident = "goal_1.5_for_temperature";
    let datamodel = make_test_project(
        vec![
            Variable::Aux(Aux {
                ident: stored_ident.to_string(),
                equation: Equation::Scalar("1.5".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: Compat::default(),
                ai_state: None,
                uid: None,
            }),
            Variable::Aux(Aux {
                ident: "referrer".to_string(),
                equation: Equation::Scalar("\"Goal 1.5 for Temperature\" * 2".to_string()),
                documentation: String::new(),
                units: None,
                gf: None,
                compat: Compat::default(),
                ai_state: None,
                uid: None,
            }),
        ],
        vec![],
    );

    // Round-trip through protobuf: this is where the load-time ident migration
    // fires (and where a 2022 blob enters the engine).
    let reloaded = deserialize(serialize(&datamodel).unwrap()).unwrap();

    // Sanity: the stored ident's raw `.` was migrated to the sentinel, not the
    // `·` module separator.
    let main = reloaded.get_model("main").unwrap();
    let migrated_ident = main
        .variables
        .iter()
        .map(|v| v.get_ident())
        .find(|id| id.contains('\u{2024}'))
        .expect("period-named ident should be migrated to the sentinel form");
    assert_eq!(migrated_ident, "goal_1\u{2024}5_for_temperature");
    assert!(!migrated_ident.contains('.'));
    assert!(!migrated_ident.contains('·'));

    // The whole point of #690: it must COMPILE and SIMULATE with no
    // DoesNotExist/NotSimulatable error, and the period-named variable must
    // produce its expected value (1.5), with the referrer reading it (3.0).
    let project = TestProject::from_datamodel(reloaded);
    project.assert_compiles_incremental();
    project.assert_vm_scalar_result("goal_1\u{2024}5_for_temperature", 1.5);
    project.assert_vm_scalar_result("referrer", 3.0);
}

/// The migration is idempotent and round-trip stable (#690 step 5): once a
/// blob is loaded (its ident is now the sentinel form), serializing it back to
/// protobuf and re-loading is a fixed point. The sentinel survives the
/// round-trip and a second `migrate_stored_ident` is a no-op (the sentinel
/// form has no raw `.`), so the model still compiles and simulates identically.
#[test]
fn test_quoted_period_ident_deserialize_is_idempotent_690() {
    use simlin_engine::test_common::TestProject;

    let datamodel = make_test_project(
        vec![Variable::Aux(Aux {
            ident: "goal_1.5_for_temperature".to_string(),
            equation: Equation::Scalar("1.5".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: Compat::default(),
            ai_state: None,
            uid: None,
        })],
        vec![],
    );

    // First load migrates the raw `.` to the sentinel.
    let once = deserialize(serialize(&datamodel).unwrap()).unwrap();
    // Re-serialize the migrated model and load it again: a fixed point.
    let twice = deserialize(serialize(&once).unwrap()).unwrap();
    assert_eq!(once, twice, "deserialize is not idempotent after migration");

    let migrated = once.get_model("main").unwrap().variables[0].get_ident();
    assert_eq!(migrated, "goal_1\u{2024}5_for_temperature");

    // Still simulates after the second round-trip.
    let project = TestProject::from_datamodel(twice);
    project.assert_vm_scalar_result("goal_1\u{2024}5_for_temperature", 1.5);
}

/// Guardrail for the `ModuleReference` carve-out (#690): a raw `.` in a stored
/// `src`/`dst` is the genuine module/self separator, not a literal period, so
/// it must NOT be migrated to the sentinel. `hares.area` -> stays `hares.area`
/// in the datamodel (the parser later canonicalizes it to `hares·area`).
/// Migrating it would break module input resolution.
#[test]
fn test_module_reference_src_dst_not_migrated_690() {
    let proto = project_io::variable::module::Reference {
        src: ".area".to_string(),
        dst: "hares.area".to_string(),
    };
    let mod_ref = ModuleReference::from(proto);
    // Preserved verbatim -- the period is NOT rewritten to the sentinel.
    assert_eq!(mod_ref.src, ".area");
    assert_eq!(mod_ref.dst, "hares.area");
    assert!(!mod_ref.src.contains('\u{2024}'));
    assert!(!mod_ref.dst.contains('\u{2024}'));
}

/// End-to-end regression for issue #690 (dimension-name symmetry): a 2022 model
/// with a literal-period DIMENSION name "Fig. 3" (stored canonical `fig._3`)
/// plus an Apply-to-All variable over it. The dimension DECLARATION and the
/// equation's `dimension_names` REFERENCE must migrate consistently, or
/// `get_dimensions` (variable.rs) sees `canonicalize(declaration)=fig‥_3 !=
/// canonicalize(reference)=fig·_3` and fails with `BadDimensionName`.
#[test]
fn test_period_dimension_name_simulates_after_deserialize_690() {
    use simlin_engine::test_common::TestProject;

    // 2022 canonical stored form of the dimension "Fig. 3" and its elements.
    let dim_name = "fig._3";
    let datamodel = make_test_project(
        vec![Variable::Aux(Aux {
            ident: "arr".to_string(),
            // Apply-to-All over the period-named dimension: the reference must
            // migrate symmetrically with the declaration below.
            equation: Equation::ApplyToAll(vec![dim_name.to_string()], "7".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: Compat::default(),
            ai_state: None,
            uid: None,
        })],
        vec![Dimension {
            name: dim_name.to_string(),
            elements: DimensionElements::Named(vec!["a1".to_string(), "a2".to_string()]),
            mappings: vec![],
            parent: None,
        }],
    );

    let reloaded = deserialize(serialize(&datamodel).unwrap()).unwrap();

    // Both the dimension declaration and the A2A reference migrated to the
    // sentinel, so they still match.
    assert_eq!(reloaded.dimensions[0].name, "fig\u{2024}_3");
    match &reloaded.get_model("main").unwrap().variables[0] {
        Variable::Aux(a) => match &a.equation {
            Equation::ApplyToAll(dims, _) => assert_eq!(dims[0], "fig\u{2024}_3"),
            other => panic!("expected ApplyToAll, got {other:?}"),
        },
        other => panic!("expected Aux, got {other:?}"),
    }

    let project = TestProject::from_datamodel(reloaded);
    project.assert_compiles_incremental();
    // Each element of the A2A is 7 (no BadDimensionName).
    project.assert_vm_scalar_result("arr[a1]", 7.0);
    project.assert_vm_scalar_result("arr[a2]", 7.0);
}

/// End-to-end regression for issue #690 (element-subscript symmetry): a 2022
/// model with a literal-period ELEMENT "Fig. 3" (stored canonical `fig._3`)
/// referenced by a per-element `Arrayed` `subscript`. The element DECLARATION
/// and the per-element `subscript` REFERENCE must migrate consistently, or the
/// per-element equation never binds to the migrated element slot and that
/// element silently falls back to the default value (the reviewer saw 0.0).
#[test]
fn test_period_element_subscript_resolves_after_deserialize_690() {
    use simlin_engine::test_common::TestProject;

    // Dimension whose second element "Fig. 3" is stored canonical as `fig._3`.
    let datamodel = make_test_project(
        vec![Variable::Aux(Aux {
            ident: "arr".to_string(),
            // Per-element equations keyed by element subscript; the period-named
            // element's subscript is the 2022 canonical raw-`.` form. A default
            // of 0 makes a binding failure observable as 0.0.
            equation: Equation::Arrayed(
                vec!["dim".to_string()],
                vec![
                    ("a1".to_string(), "10".to_string(), None, None),
                    ("fig._3".to_string(), "42".to_string(), None, None),
                ],
                Some("0".to_string()),
                false,
            ),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: Compat::default(),
            ai_state: None,
            uid: None,
        })],
        vec![Dimension {
            name: "dim".to_string(),
            elements: DimensionElements::Named(vec!["a1".to_string(), "fig._3".to_string()]),
            mappings: vec![],
            parent: None,
        }],
    );

    let reloaded = deserialize(serialize(&datamodel).unwrap()).unwrap();

    let project = TestProject::from_datamodel(reloaded);
    project.assert_compiles_incremental();
    // The period-named element resolves to its per-element value (42), NOT the
    // 0.0 default -- proving the subscript reference migrated to match the
    // migrated element declaration.
    project.assert_vm_scalar_result("arr[fig\u{2024}_3]", 42.0);
    project.assert_vm_scalar_result("arr[a1]", 10.0);
}

#[test]
fn test_protobuf_roundtrips_except_equation() {
    let project = make_test_project(
        vec![Variable::Aux(Aux {
            ident: "test_var".to_string(),
            equation: Equation::Arrayed(
                vec!["dim_a".to_string()],
                vec![("a1".to_string(), "10".to_string(), None, None)],
                Some("default_eq".to_string()),
                true,
            ),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: Compat::default(),
            ai_state: None,
            uid: None,
        })],
        vec![],
    );
    let pb = serialize(&project).unwrap();
    let roundtripped = deserialize(pb).unwrap();
    assert_eq!(project, roundtripped);
}

#[test]
fn test_protobuf_roundtrips_element_level_dimension_mapping() {
    let project = make_test_project(
        vec![],
        vec![Dimension {
            name: "dim_a".to_string(),
            elements: DimensionElements::Named(vec!["a1".to_string(), "a2".to_string()]),
            mappings: vec![DimensionMapping {
                target: "dim_b".to_string(),
                element_map: vec![
                    ("a1".to_string(), "b2".to_string()),
                    ("a2".to_string(), "b1".to_string()),
                ],
            }],
            parent: None,
        }],
    );
    let pb = serialize(&project).unwrap();
    let roundtripped = deserialize(pb).unwrap();
    assert_eq!(project, roundtripped);
}

#[test]
fn test_protobuf_roundtrips_data_source() {
    let project = make_test_project(
        vec![Variable::Aux(Aux {
            ident: "data_var".to_string(),
            equation: Equation::Scalar("0".to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: Compat {
                data_source: Some(DataSource {
                    kind: DataSourceKind::Data,
                    file: "test.xlsx".to_string(),
                    tab_or_delimiter: "Sheet1".to_string(),
                    row_or_col: "A".to_string(),
                    cell: "B2".to_string(),
                }),
                ..Compat::default()
            },
            ai_state: None,
            uid: None,
        })],
        vec![],
    );
    let pb = serialize(&project).unwrap();
    let roundtripped = deserialize(pb).unwrap();
    assert_eq!(project, roundtripped);
}

#[test]
fn test_protobuf_roundtrips_simple_dimension_mapping() {
    let project = make_test_project(
        vec![],
        vec![Dimension {
            name: "dim_a".to_string(),
            elements: DimensionElements::Named(vec!["a1".to_string(), "a2".to_string()]),
            mappings: vec![DimensionMapping {
                target: "dim_b".to_string(),
                element_map: vec![],
            }],
            parent: None,
        }],
    );
    let pb = serialize(&project).unwrap();
    let roundtripped = deserialize(pb).unwrap();
    assert_eq!(project, roundtripped);
}

#[test]
fn test_protobuf_roundtrips_multi_target_mappings() {
    let project = make_test_project(
        vec![],
        vec![Dimension {
            name: "dim_a".to_string(),
            elements: DimensionElements::Named(vec!["a1".to_string(), "a2".to_string()]),
            mappings: vec![
                DimensionMapping {
                    target: "dim_b".to_string(),
                    element_map: vec![],
                },
                DimensionMapping {
                    target: "dim_c".to_string(),
                    element_map: vec![],
                },
            ],
            parent: None,
        }],
    );
    let pb = serialize(&project).unwrap();
    let roundtripped = deserialize(pb).unwrap();
    assert_eq!(project, roundtripped);
}

#[test]
fn test_protobuf_backward_compat_old_protos() {
    // Simulate an old proto without the new fields -- they should default correctly.
    let proto = project_io::variable::Equation {
        equation: Some(project_io::variable::equation::Equation::Arrayed(
            project_io::variable::ArrayedEquation {
                dimension_names: vec!["dim_a".to_string()],
                elements: vec![project_io::variable::arrayed_equation::Element {
                    subscript: "a1".to_string(),
                    equation: "5".to_string(),
                    initial_equation: None,
                    gf: MessageField::none(),
                }],
                has_except_default: None,
                default_equation: None,
            },
        )),
    };
    let eq = Equation::try_from(proto).unwrap();
    match eq {
        Equation::Arrayed(_, _, default_eq, has_except) => {
            assert_eq!(default_eq, None);
            assert!(!has_except);
        }
        _ => panic!("expected Arrayed"),
    }

    // Old Compat without data_source
    let old_compat = project_io::variable::Compat {
        active_initial: Some("init".to_string()),
        non_negative: Some(true),
        can_be_module_input: Some(false),
        visibility: Some(0.into()),
        data_source: MessageField::none(),
        conveyor: MessageField::none(),
        leakage: MessageField::none(),
        spreadflow: MessageField::none(),
        queue: MessageField::none(),
        overflow: false,
    };
    let compat = compat_from_proto(Some(old_compat), None, false, false, 0.into());
    assert_eq!(compat.data_source, None);
    assert_eq!(compat.active_initial, Some("init".to_string()));

    // Old Dimension with maps_to but no mappings
    let old_dim = project_io::Dimension {
        name: "dim_a".to_string(),
        obsolete_elements: vec![],
        maps_to: Some("dim_b".to_string()),
        mappings: vec![],
        dimension: Some(project_io::dimension::Dimension::Elements(
            project_io::dimension::DimensionElements {
                elements: vec!["a1".to_string(), "a2".to_string()],
            },
        )),
        parent: None,
    };
    let dim = Dimension::from(old_dim);
    assert_eq!(dim.mappings.len(), 1);
    assert_eq!(dim.mappings[0].target, "dim_b");
    assert!(dim.mappings[0].element_map.is_empty());
}

#[test]
fn test_protobuf_accepts_arrayed_without_default() {
    let project = make_test_project(
        vec![Variable::Aux(Aux {
            ident: "arr_var".to_string(),
            equation: Equation::Arrayed(
                vec!["dim_a".to_string()],
                vec![("a1".to_string(), "10".to_string(), None, None)],
                None,
                false,
            ),
            documentation: String::new(),
            units: None,
            gf: None,
            compat: Compat::default(),
            ai_state: None,
            uid: None,
        })],
        vec![],
    );
    let result = serialize(&project);
    assert!(result.is_ok());
}

#[cfg(test)]
#[path = "serde_stored_tests.rs"]
mod stored_tests;
