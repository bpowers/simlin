// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Conversion from Vensim view elements to datamodel::View structures.

use std::collections::HashMap;

use simlin_base::datamodel::{self, View, ViewElement, view_element};

use std::collections::HashSet;

use super::processing::{
    EffectiveGhosts, FlowEnd, PipeTarget, PrimaryMap, associate_variables,
    build_attached_valve_flow_maps, compose_views, connector_shape, flow_valve, resolve_flow_ends,
    resolve_flow_uid_for_valve,
};
use super::routes::{PendingFlowRoute, RouteEnd, route_pending_flows};
use super::types::{IoObject, VensimComment, VensimElement, VensimVariable, VensimView};

use crate::import_losses::{ImportWarning, not_kept};

use crate::mdl::builtins::{collapse_space, to_lower_space};
use crate::mdl::convert::VariableType;
use crate::mdl::xmile_compat::quoted_space_to_underbar;

#[cfg(test)]
#[path = "convert_flow_geometry_tests.rs"]
mod flow_geometry_tests;

#[cfg(test)]
#[path = "convert_flow_resolution_tests.rs"]
mod flow_resolution_tests;

/// Build datamodel Views from parsed Vensim views.
///
/// This function:
/// 1. Transforms coordinates for multi-view composition
/// 2. Associates variables with their primary views
/// 3. Converts each element to datamodel format
///
/// `all_names` includes variable names, dimension names, and group names
/// for collision-free view title deduplication (matching xmutil's full namespace).
pub fn build_views(
    views: Vec<VensimView>,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
    all_names: &HashSet<String>,
) -> Vec<View> {
    convert_views(views, symbols, all_names, false).0
}

/// [`build_views`], also reporting what the sketch holds that the views do
/// not keep ([`SketchLosses`]).
pub fn build_views_reporting(
    views: Vec<VensimView>,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
    all_names: &HashSet<String>,
) -> (Vec<View>, Vec<ImportWarning>) {
    convert_views(views, symbols, all_names, true)
}

/// [`build_views`], finding the losses only when `report` asks, since
/// finding them walks every view again.
fn convert_views(
    mut views: Vec<VensimView>,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
    all_names: &HashSet<String>,
    report: bool,
) -> (Vec<View>, Vec<ImportWarning>) {
    if views.is_empty() {
        return (Vec::new(), Vec::new());
    }

    // Compute model-level letter polarity flag: true if any connector
    // in any view used S/O notation (matching xmutil's bLetterPolarity).
    let use_lettered_polarity = views.iter().any(|view| {
        view.iter().any(|elem| {
            matches!(
                elem,
                VensimElement::Connector(conn) if conn.letter_polarity
            )
        })
    });

    // Preserve original MDL titles for serialization fidelity. xmutil-style
    // normalization/deduplication is used for internal composition only.
    let original_titles: Vec<String> = views.iter().map(|view| view.title().to_string()).collect();

    // Normalize view titles and make them unique (xmutil MakeViewNamesUnique)
    make_view_names_unique(&mut views, all_names);

    // Transform coordinates and get uid offsets
    let _offsets = compose_views(&mut views);

    // Track primary variable definitions and effective ghosts
    let (primary_map, effective_ghosts) = associate_variables(&views, symbols);

    // Collect view UID offsets for cross-view alias resolution
    let view_offsets: Vec<i32> = views.iter().map(|v| v.uid_offset).collect();

    // Convert views
    // Track start positions for group geometry (matches compose_views logic)
    let is_multi_view = views.len() > 1;
    let mut result = Vec::with_capacity(views.len());
    let mut warnings: Vec<ImportWarning> = Vec::new();
    let mut consequences = SketchConsequences::default();
    let mut pending_routes: Vec<PendingFlowRoute> = Vec::new();
    let start_x = 100;
    let mut start_y = 100;

    for (view_idx, view) in views.iter().enumerate() {
        let original_title = original_titles
            .get(view_idx)
            .map(std::string::String::as_str)
            .unwrap_or(view.title());
        let mut losses = SketchLosses::default();
        if let Some(dm_view) = convert_view(
            view,
            original_title,
            symbols,
            &primary_map,
            &effective_ghosts,
            view_idx,
            is_multi_view,
            &view_offsets,
            start_x,
            start_y,
            use_lettered_polarity,
            &mut pending_routes,
            report.then_some(&mut losses),
        ) {
            result.push(dm_view);
        }
        losses.report(original_title, &mut warnings, &mut consequences);
        // Advance start_y for next view (same formula as compose_views)
        let height = view.max_y(start_y + 80) - start_y;
        start_y += height + 80;
    }
    consequences.report(&mut warnings);

    // If multiple views, merge into one with group wrappers
    let mut result = if result.len() > 1 {
        merge_views(result)
    } else {
        result
    };

    // Post-processing over the merged view, where every stock's center is
    // known. The flow ends the sketch does not place are placed first
    // (`routes`). The sketch anchors pipe endpoints to element centers and
    // draws stocks at the modeler's size, so the pipes are then brought onto
    // the 45x35 boxes every renderer draws (the shared rule the XMILE importer
    // also runs), and UIDs are reassigned sequentially.
    for view in &mut result {
        let View::StockFlow(sf) = view;
        // One pass over a plain vector: nothing shares the imported elements
        // yet, and each `rewrite` allocates every element afresh.
        let uid_map = sf.elements.rewrite(|elements| {
            route_pending_flows(elements, &pending_routes);
            simlin_diagram::flow_geometry::normalize_flow_geometry(elements);
            reassign_uids_sequential(elements)
        });
        if let Some(sketch_compat) = sf.sketch_compat.as_mut() {
            remap_sketch_compat_uids(sketch_compat, &uid_map);
        }
    }

    (result, warnings)
}

/// What one view's sketch holds that its datamodel view does not keep, so an
/// MDL save of the project would not write it back. Each list holds what a
/// person would call one of its records, empty where there is nothing to
/// call it.
///
/// What a modeler put on the view (comments, input/output objects, images)
/// is reported view by view, since where it sat is part of what it was. What
/// follows from what the diagram does not draw (the drawings of Time and the
/// control variables, the arrows drawn to anything not kept) is counted over
/// every view ([`SketchConsequences`]), since one row per view would repeat
/// the same fact across the whole sketch. A cloud is not reported, even one
/// no kept flow ends in: it holds nothing, and a writer draws a cloud
/// wherever a flow it writes needs one; the pipe it ends is.
#[derive(Default)]
struct SketchLosses {
    /// Each comment that is not a flow's cloud: a title, a note, a label, a
    /// loop marker, a shape.
    comments: Vec<String>,
    /// Each graph: a custom graph by its name, or a variable's graph.
    graphs: Vec<String>,
    /// Each slider, by the variable it sets.
    sliders: Vec<String>,
    /// Each other input/output object (a variable's table or statistics),
    /// by its variable.
    io_objects: Vec<String>,
    /// Each image, by the file it shows.
    images: Vec<String>,
    /// Each variable the sketch draws on a pipe and the view does not: one
    /// that is no flow of a stock (a stock whose rate is more than a sum of
    /// flows takes a net flow, `convert::stocks`), or a flow's second drawing,
    /// which is a ghost of the first.
    pipes: Vec<String>,
    /// Each variable the sketch draws but the view does not place: Time and
    /// the control variables, which the model keeps as its sim specs, and a
    /// name the equations do not define.
    unplaced: Vec<String>,
    /// How many arrows (not pipes) are drawn to or from something above.
    arrows: usize,
    /// How many records are of a type the parser does not know.
    unknown: usize,
}

impl SketchLosses {
    /// One warning per kind of content lost, placing each on the view by its
    /// sketch title, and the view's consequences added to `consequences`.
    fn report(
        self,
        title: &str,
        warnings: &mut Vec<ImportWarning>,
        consequences: &mut SketchConsequences,
    ) {
        let on = format!("on view '{title}'");
        let content = [
            (&self.comments, "comment", "comments"),
            (&self.graphs, "graph", "graphs"),
            (&self.sliders, "slider", "sliders"),
            (
                &self.io_objects,
                "input/output object",
                "input/output objects",
            ),
            (&self.images, "image", "images"),
            (&self.pipes, "flow's pipe", "flows' pipes"),
        ];
        for (names, one, many) in content {
            if !names.is_empty() {
                warnings.push(not_kept(names.len(), one, many, &on, names));
            }
        }
        let unplaced = self.unplaced.len();
        consequences.unplaced.add(title, unplaced, self.unplaced);
        consequences.arrows.add(title, self.arrows, Vec::new());
        consequences.unknown.add(title, self.unknown, Vec::new());
    }

    /// Adds a comment record the view does not keep to the list its kind
    /// belongs in.
    fn add_comment(&mut self, comment: &VensimComment) {
        match comment.io_object() {
            None => {
                // A comment's text marks its line breaks with a two-character
                // `\n`. Only a text with a letter in it is a name a person
                // would recognize; an inline comment's text is its icon's
                // number.
                let text = comment.text.replace("\\n", " ");
                let named = text.chars().any(char::is_alphabetic);
                self.comments.push(if named { text } else { String::new() });
            }
            Some(IoObject::Slider) => self.sliders.push(comment.io_object_name()),
            Some(IoObject::CustomGraph) => self.graphs.push(comment.io_object_name()),
            Some(IoObject::Tool) if comment.io_object_tool().eq_ignore_ascii_case("graph") => {
                self.graphs.push(comment.io_object_name())
            }
            Some(IoObject::Tool | IoObject::Other) => {
                self.io_objects.push(comment.io_object_name())
            }
        }
    }
}

/// The losses that follow from what the diagram does not draw, counted over
/// every view of the sketch (see [`SketchLosses`]).
#[derive(Default)]
struct SketchConsequences {
    /// The drawings of variables the diagram does not place, by name.
    unplaced: Tally,
    /// The arrows drawn to or from anything not kept.
    arrows: Tally,
    /// The records of a type the parser does not know.
    unknown: Tally,
}

/// How many of one kind of loss there are, what they are called, and the
/// views they are on, in sketch order.
#[derive(Default)]
struct Tally {
    count: usize,
    names: Vec<String>,
    views: Vec<String>,
}

impl Tally {
    fn add(&mut self, view: &str, count: usize, names: Vec<String>) {
        if count > 0 {
            self.count += count;
            self.names.extend(names);
            self.views.push(view.to_string());
        }
    }
}

impl SketchConsequences {
    /// One warning per kind, placed on its view when only one view has it.
    fn report(self, warnings: &mut Vec<ImportWarning>) {
        let kinds = [
            (
                self.unplaced,
                "drawing of a variable",
                "drawings of variables",
            ),
            (self.arrows, "arrow", "arrows"),
            (
                self.unknown,
                "record of an unknown type",
                "records of an unknown type",
            ),
        ];
        for (tally, one, many) in kinds {
            let place = match tally.views.as_slice() {
                [] => continue,
                [view] => format!("on view '{view}'"),
                views => format!("on {} views", views.len()),
            };
            warnings.push(not_kept(tally.count, one, many, &place, &tally.names));
        }
    }
}

/// Reassign UIDs sequentially starting from 1 and update all cross-references.
///
/// Matches the XMILE path's `assign_uids()` in xmile.rs, which assigns
/// UIDs sequentially in element order starting from 1.
fn reassign_uids_sequential(elements: &mut [ViewElement]) -> HashMap<i32, i32> {
    // Build old_uid -> new_uid mapping
    let mut uid_map: HashMap<i32, i32> = HashMap::new();
    for (next_uid, elem) in (1_i32..).zip(elements.iter()) {
        let old_uid = elem.get_uid();
        uid_map.insert(old_uid, next_uid);
    }

    let remap = |uid: i32| -> i32 { uid_map.get(&uid).copied().unwrap_or(uid) };

    // Apply new UIDs and update cross-references
    for elem in elements.iter_mut() {
        match elem {
            ViewElement::Aux(a) => a.uid = remap(a.uid),
            ViewElement::Stock(s) => s.uid = remap(s.uid),
            ViewElement::Flow(f) => {
                f.uid = remap(f.uid);
                for pt in &mut f.points {
                    pt.attached_to_uid = pt.attached_to_uid.map(&remap);
                }
            }
            ViewElement::Link(l) => {
                l.uid = remap(l.uid);
                l.from_uid = remap(l.from_uid);
                l.to_uid = remap(l.to_uid);
            }
            ViewElement::Module(m) => m.uid = remap(m.uid),
            ViewElement::Alias(a) => {
                a.uid = remap(a.uid);
                a.alias_of_uid = remap(a.alias_of_uid);
            }
            ViewElement::Cloud(c) => {
                c.uid = remap(c.uid);
                c.flow_uid = remap(c.flow_uid);
            }
            ViewElement::Group(g) => g.uid = remap(g.uid),
        }
    }

    uid_map
}

fn remap_sketch_compat_uids(
    sketch_compat: &mut view_element::StockFlowSketchCompat,
    uid_map: &HashMap<i32, i32>,
) {
    let remap = |uid: i32| -> i32 { uid_map.get(&uid).copied().unwrap_or(uid) };
    for link in &mut sketch_compat.links {
        link.uid = remap(link.uid);
    }
}

/// Merge multiple views into a single StockFlow view.
///
/// When a Vensim MDL file contains multiple named views, they are combined
/// into a single datamodel View. Each original view's elements are wrapped
/// in a Group element (already added during convert_view when is_multi_view
/// is true), providing sector-like organization.
///
/// The combined view_box encompasses all elements from all original views.
fn merge_views(views: Vec<View>) -> Vec<View> {
    if views.is_empty() {
        return views;
    }

    let mut all_elements = Vec::new();
    let mut use_lettered_polarity = false;
    // Use the font from the first view (all views in a Vensim file
    // typically share the same font specification).
    let mut font = None;
    let mut sketch_compat = view_element::StockFlowSketchCompat::default();

    for view in views {
        let View::StockFlow(sf) = view;
        use_lettered_polarity = use_lettered_polarity || sf.use_lettered_polarity;
        if font.is_none() {
            font = sf.font;
        }
        if let Some(mut compat) = sf.sketch_compat {
            sketch_compat.segments.append(&mut compat.segments);
            sketch_compat.links.append(&mut compat.links);
        }
        all_elements.extend(sf.elements);
    }

    let merged = View::StockFlow(datamodel::StockFlow {
        name: None,
        elements: all_elements.into(),
        view_box: Default::default(),
        zoom: 1.0,
        use_lettered_polarity,
        font,
        sketch_compat: Some(sketch_compat),
    });

    vec![merged]
}

/// Convert a single VensimView to a datamodel::View.
#[allow(clippy::too_many_arguments)]
fn convert_view(
    view: &VensimView,
    original_title: &str,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
    primary_map: &PrimaryMap,
    effective_ghosts: &EffectiveGhosts,
    view_idx: usize,
    is_multi_view: bool,
    view_offsets: &[i32],
    start_x: i32,
    start_y: i32,
    use_lettered_polarity: bool,
    pending_routes: &mut Vec<PendingFlowRoute>,
    mut losses: Option<&mut SketchLosses>,
) -> Option<View> {
    let mut elements = Vec::new();
    let mut link_sketch_compat = Vec::new();
    let uid_offset = view.uid_offset;
    let (valve_to_flow, flow_to_valve) = build_attached_valve_flow_maps(view);

    // If multi-view, add a group element for this view
    if is_multi_view {
        let group = create_sector_group(view, original_title, uid_offset, start_x, start_y);
        elements.push(group);
    }

    // A comment is a cloud exactly when an emitted flow's end attaches to it,
    // so comments are converted after the variables have claimed theirs: the
    // local uid of each claimed comment -> the owning flow's uid. A comment a
    // pipe touches but no end uses (a ghost copy's pipe, or a pipe end the
    // model's stock lists overrule) is not a cloud of anything.
    let mut cloud_owners: HashMap<i32, i32> = HashMap::new();
    let mut deferred_comments: Vec<(&VensimComment, i32, i32)> = Vec::new();
    // The local uids of the elements the view does not keep, whose arrows go
    // with them.
    let mut dropped: HashSet<i32> = HashSet::new();

    for (local_uid, elem) in view.iter_with_uids() {
        let uid = uid_offset.saturating_add(local_uid);

        match elem {
            VensimElement::Variable(var) => {
                if let Some(view_elem) = convert_variable(
                    var,
                    uid,
                    symbols,
                    primary_map,
                    effective_ghosts,
                    view,
                    view_idx,
                    uid_offset,
                    view_offsets,
                    &flow_to_valve,
                    &mut cloud_owners,
                    pending_routes,
                ) {
                    if let Some(losses) = losses.as_deref_mut()
                        && flow_to_valve.contains_key(&local_uid)
                        && !matches!(view_elem, ViewElement::Flow(_))
                    {
                        losses.pipes.push(collapse_space(&var.name));
                    }
                    elements.push(view_elem);
                } else if let Some(losses) = losses.as_deref_mut() {
                    losses.unplaced.push(collapse_space(&var.name));
                    dropped.insert(local_uid);
                }
            }
            VensimElement::Valve(_) => {
                // Valves are handled as part of flow conversion
            }
            VensimElement::Comment(comment) => {
                deferred_comments.push((comment, local_uid, uid));
            }
            VensimElement::Connector(conn) => {
                if let Some((link, link_compat)) =
                    convert_connector(conn, uid, view, uid_offset, symbols, &valve_to_flow)
                {
                    link_sketch_compat.push(link_compat);
                    elements.push(link);
                }
            }
        }
    }

    // A pipe is a connector drawn from a valve, and the comments pipes are
    // drawn to are clouds (`resolve_flow_ends` reads a pipe the same way).
    let is_pipe = |conn: &super::types::VensimConnector| {
        matches!(view.get(conn.from_uid), Some(VensimElement::Valve(_)))
    };
    let piped: HashSet<i32> = match losses {
        Some(_) => view
            .iter()
            .filter_map(|elem| match elem {
                VensimElement::Connector(conn) if is_pipe(conn) => Some(conn.to_uid),
                _ => None,
            })
            .collect(),
        None => HashSet::new(),
    };
    for (comment, local_uid, uid) in deferred_comments {
        if let Some(&flow_uid) = cloud_owners.get(&local_uid) {
            elements.push(convert_comment_as_cloud(comment, uid, flow_uid));
        } else if piped.contains(&local_uid) && comment.io_object().is_none() {
            // A cloud no kept flow ends in (a pipe the view does not draw, or
            // a pipe end the model's stock lists overrule) is no loss of its
            // own.
        } else if let Some(losses) = losses.as_deref_mut() {
            dropped.insert(local_uid);
            losses.add_comment(comment);
        }
    }
    if let Some(losses) = losses {
        losses.arrows = view
            .iter()
            .filter(|elem| {
                matches!(elem, VensimElement::Connector(conn)
                    if !is_pipe(conn)
                        && (dropped.contains(&conn.from_uid) || dropped.contains(&conn.to_uid)))
            })
            .count();
        for record in &view.skipped {
            if record.is_image() {
                losses.images.push(record.name.clone());
            } else {
                losses.unknown += 1;
            }
        }
    }

    Some(View::StockFlow(datamodel::StockFlow {
        name: Some(original_title.to_string()),
        elements: elements.into(),
        view_box: Default::default(),
        zoom: 1.0,
        use_lettered_polarity,
        font: view.header.font.clone(),
        sketch_compat: Some(view_element::StockFlowSketchCompat {
            segments: vec![view_element::SketchSegmentCompat {
                x_offset: view.x_offset as f64,
                y_offset: view.y_offset as f64,
            }],
            links: link_sketch_compat,
        }),
    }))
}

/// Check if a variable should be filtered from views.
///
/// Variables are filtered if:
/// 1. They are the "Time" built-in variable (handled automatically by XMILE runtime)
/// 2. They are "unwanted" control variables (INITIAL TIME, FINAL TIME, TIME STEP, SAVEPER)
///
/// Note: xmutil also filters XMILE_Type_ARRAY and XMILE_Type_ARRAY_ELM from views
/// (XMILEGenerator.cpp:355-360, VensimView.cpp:375-376). In our code, these correspond
/// to subscript definitions (Equation::SubscriptDef) which are stored in `dimensions`,
/// not in `symbols`. So convert_variable's early `symbols.get(&canonical)?` already
/// returns None for these, effectively filtering them without an explicit check here.
fn should_filter_from_view(
    canonical: &str,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
) -> bool {
    // Time variable (case-insensitive via canonical)
    if canonical == "time" {
        return true;
    }

    // Check if it's an unwanted variable (control variables like sim specs)
    if let Some(info) = symbols.get(canonical)
        && info.unwanted
    {
        return true;
    }

    false
}

/// Build a ViewElementCompat from raw MDL sketch dimensions.
fn make_compat(
    width: i32,
    height: i32,
    shape: i32,
    bits: i32,
    name_field: Option<String>,
    tail: &str,
) -> view_element::ViewElementCompat {
    view_element::ViewElementCompat {
        width: width as f64,
        height: height as f64,
        shape,
        bits: bits as u32,
        name_field,
        tail: if tail.is_empty() {
            None
        } else {
            Some(tail.to_string())
        },
    }
}

/// The name of the element that draws the variable a sketch calls `name`: the
/// variable's own (`variable_ident`) with the case the sketch gives it, so the
/// engine reads the two as one name. A name with a period keeps its quotes,
/// without which the period would part a module from its variable.
fn element_name(name: &str) -> String {
    quoted_space_to_underbar(&collapse_space(name))
}

/// Convert a variable element to the appropriate ViewElement type.
#[allow(clippy::too_many_arguments)]
fn convert_variable(
    var: &VensimVariable,
    uid: i32,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
    primary_map: &PrimaryMap,
    effective_ghosts: &EffectiveGhosts,
    view: &VensimView,
    view_idx: usize,
    uid_offset: i32,
    view_offsets: &[i32],
    flow_to_valve: &HashMap<i32, i32>,
    cloud_owners: &mut HashMap<i32, i32>,
    pending_routes: &mut Vec<PendingFlowRoute>,
) -> Option<ViewElement> {
    let canonical = to_lower_space(&var.name);

    // Skip Time and unwanted control variables
    if should_filter_from_view(&canonical, symbols) {
        return None;
    }

    // Skip variables not in symbol table (xmutil behavior) -- check early
    // to avoid creating dangling alias references for unknown variables
    let symbol_info = symbols.get(&canonical)?;

    let xmile_name = element_name(&var.name);

    // Check if this is the primary definition or a ghost
    // Must match both view index AND uid within that view
    let is_primary = primary_map
        .get(&canonical)
        .map(|(idx, primary_uid)| *idx == view_idx && *primary_uid == var.uid)
        .unwrap_or(false);

    // A variable is an effective ghost if:
    // 1. It's marked as ghost in the MDL file (var.is_ghost), OR
    // 2. It's a duplicate that was marked as effective ghost during association
    let is_effective_ghost = var.is_ghost || effective_ghosts.contains(&(view_idx, var.uid));

    if !is_primary && is_effective_ghost {
        // This is a ghost/alias - get the primary UID
        if let Some((primary_view_idx, primary_local_uid)) = primary_map.get(&canonical) {
            // Calculate the aliased UID with the primary's view offset
            let primary_offset = view_offsets.get(*primary_view_idx).copied().unwrap_or(0);
            let alias_of_uid = primary_offset.saturating_add(*primary_local_uid);

            // For stock ghosts, apply xmutil offset: x - 22, y - 17
            // (XMILEGenerator.cpp:921-929)
            let (alias_x, alias_y) = if symbol_info.var_type == VariableType::Stock {
                (var.x as f64 - 22.0, var.y as f64 - 17.0)
            } else {
                (var.x as f64, var.y as f64)
            };

            return Some(ViewElement::Alias(view_element::Alias {
                uid,
                alias_of_uid,
                x: alias_x,
                y: alias_y,
                label_side: view_element::LabelSide::Bottom,
                compat: Some(make_compat(
                    var.width, var.height, var.shape, var.bits, None, &var.tail,
                )),
            }));
        }
    }

    let var_type = symbol_info.var_type;

    match var_type {
        VariableType::Stock => Some(ViewElement::Stock(view_element::Stock {
            name: xmile_name,
            uid,
            x: var.x as f64,
            y: var.y as f64,
            label_side: view_element::LabelSide::Top, // Stocks default to top
            compat: Some(make_compat(
                var.width, var.height, var.shape, var.bits, None, &var.tail,
            )),
        })),
        VariableType::Flow => {
            let (flow_x, flow_y, points) = compute_flow_data(
                var,
                uid,
                view,
                uid_offset,
                symbols,
                primary_map,
                view_offsets,
                flow_to_valve,
                cloud_owners,
                pending_routes,
            );

            // compat holds the valve's dimensions; label_compat holds the label variable's
            let valve_compat = flow_valve(var, view, flow_to_valve).map(|valve| {
                make_compat(
                    valve.width,
                    valve.height,
                    valve.shape,
                    valve.bits,
                    Some(valve.name.clone()),
                    &valve.tail,
                )
            });

            Some(ViewElement::Flow(view_element::Flow {
                name: xmile_name,
                uid,
                x: flow_x as f64,
                y: flow_y as f64,
                label_side: flow_label_side(var.x, var.y, flow_x, flow_y),
                points,
                compat: valve_compat,
                label_compat: Some(make_compat(
                    var.width, var.height, var.shape, var.bits, None, &var.tail,
                )),
            }))
        }
        VariableType::Aux => Some(ViewElement::Aux(view_element::Aux {
            name: xmile_name,
            uid,
            x: var.x as f64,
            y: var.y as f64,
            label_side: view_element::LabelSide::Bottom,
            compat: Some(make_compat(
                var.width, var.height, var.shape, var.bits, None, &var.tail,
            )),
        })),
    }
}

/// Derive a flow label's `LabelSide` from where Vensim drew the label box
/// relative to the flow's anchor (the valve for an attached flow, otherwise the
/// flow variable itself).
///
/// Vensim records a flow's name as a separate type-10 sketch element with its
/// own coordinates; XMILE and our datamodel instead store a discrete
/// `label_side` and recompute the label position from it on export (see
/// `default_flow_label_point` in the writer). Recovering the side here -- rather
/// than hard-coding `Bottom` -- keeps MDL->MDL round trips stable for labels
/// that Vensim placed above/left/right of the valve, and lets edited or
/// from-scratch models match the placement of imported-and-re-exported ones.
///
/// The label is mapped to whichever axis it is displaced along more strongly;
/// ties favour the vertical axis because flow pipes usually run horizontally, so
/// their labels sit above or below. Screen `y` grows downward, so a label drawn
/// above the anchor has `dy < 0` and maps to `Top`. A label sitting exactly on
/// the anchor (the common case for an unattached flow, where there is no valve
/// to offset from) maps to `Center` so the writer leaves it in place.
fn flow_label_side(
    label_x: i32,
    label_y: i32,
    anchor_x: i32,
    anchor_y: i32,
) -> view_element::LabelSide {
    let dx = label_x - anchor_x;
    let dy = label_y - anchor_y;
    if dx == 0 && dy == 0 {
        return view_element::LabelSide::Center;
    }
    if dy.abs() >= dx.abs() {
        if dy < 0 {
            view_element::LabelSide::Top
        } else {
            view_element::LabelSide::Bottom
        }
    } else if dx < 0 {
        view_element::LabelSide::Left
    } else {
        view_element::LabelSide::Right
    }
}

/// A flow's valve position and points.
///
/// The valve is the flow's valve when it has one, else the label's position.
/// The ends come from `processing::resolve_flow_ends`: when the sketch places
/// both, the points are the pipe's, with the interior bends Vensim encodes as
/// self-connectors on the valve; otherwise the points are left empty and the
/// ends are recorded in `pending_routes`, to be placed once the views are
/// merged (`routes::route_pending_flows`). A comment an end attaches to is
/// claimed in `cloud_owners`.
#[allow(clippy::too_many_arguments)]
fn compute_flow_data(
    var: &VensimVariable,
    flow_uid: i32,
    view: &VensimView,
    uid_offset: i32,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
    primary_map: &PrimaryMap,
    view_offsets: &[i32],
    flow_to_valve: &HashMap<i32, i32>,
    cloud_owners: &mut HashMap<i32, i32>,
    pending_routes: &mut Vec<PendingFlowRoute>,
) -> (i32, i32, Vec<view_element::FlowPoint>) {
    let valve = flow_valve(var, view, flow_to_valve);
    let (flow_x, flow_y) = valve.map_or((var.x, var.y), |v| (v.x, v.y));
    let canonical = to_lower_space(&var.name);
    let ends = resolve_flow_ends(valve, view, &canonical, symbols);

    // A stock end attaches to the stock's primary element, wherever the pipe
    // was drawn (into a ghost of the stock included).
    let stock_uid = |name: &str| -> Option<i32> {
        primary_map
            .get(name)
            .map(|(view_idx, local)| view_offsets.get(*view_idx).copied().unwrap_or(0) + local)
    };
    let mut to_route = |end: FlowEnd| -> RouteEnd {
        match end {
            FlowEnd::Pipe {
                x,
                y,
                target: PipeTarget::Stock(name),
            } => stock_uid(&name).map_or(RouteEnd::Free, |uid| {
                RouteEnd::Point(view_element::FlowPoint {
                    x: x as f64,
                    y: y as f64,
                    attached_to_uid: Some(uid),
                })
            }),
            FlowEnd::Pipe {
                x,
                y,
                target: PipeTarget::Cloud(local_uid),
            } => {
                cloud_owners.insert(local_uid, flow_uid);
                RouteEnd::Point(view_element::FlowPoint {
                    x: x as f64,
                    y: y as f64,
                    attached_to_uid: Some(uid_offset.saturating_add(local_uid)),
                })
            }
            FlowEnd::PipeAtUnlinkedStock { x, y, stock } => RouteEnd::CloudNearStock {
                end: (x as f64, y as f64),
                stock: (stock.0 as f64, stock.1 as f64),
            },
            FlowEnd::Stock(name) => stock_uid(&name).map_or(RouteEnd::Free, RouteEnd::Stock),
            FlowEnd::Free => RouteEnd::Free,
        }
    };
    let source = to_route(ends.source);
    let sink = to_route(ends.sink);

    match (source, sink) {
        (RouteEnd::Point(first), RouteEnd::Point(last)) => {
            let mut points = vec![first];
            // Interior pipe bend points are encoded in MDL as self-connectors
            // from the valve back to itself; emit them between the endpoints
            // in connector order.
            if let Some(valve) = valve {
                let mut bend_points: Vec<(i32, (i32, i32))> = view
                    .iter()
                    .filter_map(|elem| match elem {
                        VensimElement::Connector(conn)
                            if conn.from_uid == valve.uid && conn.to_uid == valve.uid =>
                        {
                            Some((conn.uid, conn.control_point))
                        }
                        _ => None,
                    })
                    .collect();
                bend_points.sort_by_key(|(uid, _)| *uid);
                for (_, (bend_x, bend_y)) in bend_points {
                    points.push(view_element::FlowPoint {
                        x: bend_x as f64,
                        y: bend_y as f64,
                        attached_to_uid: None,
                    });
                }
            }
            points.push(last);
            (flow_x, flow_y, points)
        }
        (source, sink) => {
            pending_routes.push(PendingFlowRoute {
                flow_uid,
                source,
                sink,
            });
            (flow_x, flow_y, Vec::new())
        }
    }
}

/// Convert a comment element that serves as a cloud (flow endpoint).
fn convert_comment_as_cloud(comment: &VensimComment, uid: i32, flow_uid: i32) -> ViewElement {
    ViewElement::Cloud(view_element::Cloud {
        uid,
        flow_uid,
        x: comment.x as f64,
        y: comment.y as f64,
        compat: Some(make_compat(
            comment.width,
            comment.height,
            comment.shape,
            comment.bits,
            Some(comment.text.clone()),
            &comment.tail,
        )),
    })
}

/// Convert a connector element to a Link.
fn convert_connector(
    conn: &super::types::VensimConnector,
    uid: i32,
    view: &VensimView,
    uid_offset: i32,
    symbols: &HashMap<String, crate::mdl::convert::SymbolInfo<'_>>,
    valve_to_flow: &HashMap<i32, i32>,
) -> Option<(ViewElement, view_element::LinkSketchCompat)> {
    let from_uid = uid_offset.saturating_add(conn.from_uid);
    let to_uid = uid_offset.saturating_add(conn.to_uid);

    // Skip invalid connectors
    if conn.from_uid <= 0 || conn.to_uid <= 0 {
        return None;
    }

    // Get from/to elements
    let from_elem = view.get(conn.from_uid)?;
    let to_elem = view.get(conn.to_uid)?;

    // Interior flow pipe bend points are encoded as attached-valve self-connectors.
    // They are geometry for a flow pipe, not causal links.
    if conn.from_uid == conn.to_uid
        && let VensimElement::Valve(v) = from_elem
        && v.attached
    {
        return None;
    }

    // Handle valve indirection: if 'from' is a valve, use the next element (flow)
    let from_attached_valve = matches!(from_elem, VensimElement::Valve(v) if v.attached);
    let (actual_from, actual_from_uid) = match from_elem {
        VensimElement::Valve(v) if v.attached => {
            let flow_uid = resolve_flow_uid_for_valve(conn.from_uid, view, valve_to_flow)?;
            let flow = view.get(flow_uid)?;
            (flow, uid_offset + flow_uid)
        }
        _ => (from_elem, from_uid),
    };

    // Similarly for 'to'
    let to_attached_valve = matches!(to_elem, VensimElement::Valve(v) if v.attached);
    let (actual_to, actual_to_uid) = match to_elem {
        VensimElement::Valve(v) if v.attached => {
            let flow_uid = resolve_flow_uid_for_valve(conn.to_uid, view, valve_to_flow)?;
            let flow = view.get(flow_uid)?;
            (flow, uid_offset + flow_uid)
        }
        _ => (to_elem, to_uid),
    };

    // After valve indirection, verify both endpoints are variables
    if !matches!(actual_from, VensimElement::Variable(_))
        || !matches!(actual_to, VensimElement::Variable(_))
    {
        return None;
    }

    // Skip connectors involving Time or unwanted control variables
    if let VensimElement::Variable(v) = actual_from {
        let canonical = to_lower_space(&v.name);
        if should_filter_from_view(&canonical, symbols) {
            return None;
        }
        // Skip connectors involving unknown variables (consistent with variable skipping)
        if !symbols.contains_key(&canonical) {
            return None;
        }
    }
    if let VensimElement::Variable(v) = actual_to {
        let canonical = to_lower_space(&v.name);
        if should_filter_from_view(&canonical, symbols) {
            return None;
        }
        // Skip connectors involving unknown variables (consistent with variable skipping)
        if !symbols.contains_key(&canonical) {
            return None;
        }
    }

    // Skip connectors to stocks (flow connections handled differently)
    if let VensimElement::Variable(v) = actual_to {
        let canonical = to_lower_space(&v.name);
        if let Some(info) = symbols.get(&canonical)
            && info.var_type == VariableType::Stock
            && (conn.field4 == 4 || conn.field4 == 100 || from_attached_valve || to_attached_valve)
        {
            return None;
        }
    }

    let from_position = (actual_from.x() as f64, actual_from.y() as f64);
    let to_position = (actual_to.x() as f64, actual_to.y() as f64);
    let shape = connector_shape(from_position, to_position, conn.control_point);

    let polarity = match conn.polarity {
        Some('+') => Some(view_element::LinkPolarity::Positive),
        Some('-') => Some(view_element::LinkPolarity::Negative),
        _ => None,
    };

    Some((
        ViewElement::Link(view_element::Link {
            uid,
            from_uid: actual_from_uid,
            to_uid: actual_to_uid,
            shape,
            polarity,
        }),
        view_element::LinkSketchCompat {
            uid,
            field4: conn.field4,
            field10: conn.field10,
            control_point: (conn.control_point != (0, 0)).then_some(conn.control_point),
        },
    ))
}

/// Create a sector/group element for multi-view composition.
///
/// Uses xmutil's exact formula (XMILEGenerator.cpp:886-892) for bounds,
/// then converts to center coordinates for datamodel.
///
/// xmutil formula gives top-left:
/// - top_left_x = start_x - 40
/// - top_left_y = start_y (the y before +20 content offset)
/// - width = max_x + 60 (absolute coordinate)
/// - height = (max_y - start_y) + 40
///
/// datamodel::view_element::Group expects CENTER coordinates.
fn create_sector_group(
    view: &VensimView,
    original_title: &str,
    uid_offset: i32,
    start_x: i32,
    start_y: i32,
) -> ViewElement {
    // xmutil formula gives top-left coordinates
    let top_left_x = (start_x - 40) as f64;
    let top_left_y = start_y as f64;

    // xmutil formula: width = GetViewMaxX(100) + 60
    // After transformation, GetViewMaxX returns the absolute max_x
    let width = (view.max_x(100) + 60) as f64;

    // xmutil formula: height = GetViewMaxY(starty + 80) - starty + 40
    let height = (view.max_y(start_y + 80) - start_y + 40) as f64;

    // Convert to center coordinates for datamodel
    ViewElement::Group(view_element::Group {
        uid: uid_offset,
        name: original_title.to_string(),
        x: top_left_x + width / 2.0,
        y: top_left_y + height / 2.0,
        width,
        height,
        is_mdl_view_marker: true,
    })
}

/// Normalize a view title by replacing special characters with spaces.
///
/// Implements xmutil's MakeViewNamesUnique normalization (Model.cpp:587-592):
/// - Replace `.`, `-`, `+`, `,`, `/`, `*`, `^` with space
/// - Collapse consecutive spaces
fn normalize_view_title(title: &str) -> String {
    let mut result = String::new();
    for c in title.chars() {
        let c = match c {
            '.' | '-' | '+' | ',' | '/' | '*' | '^' => ' ',
            _ => c,
        };
        // Collapse spaces: only add if non-space or prev not space
        if c != ' ' || (!result.is_empty() && !result.ends_with(' ')) {
            result.push(c);
        }
    }
    result
}

/// Make view names unique by normalizing titles and deduplicating.
///
/// Implements xmutil's MakeViewNamesUnique (Model.cpp:580-600):
/// 1. Normalize title (replace special chars, collapse spaces)
/// 2. If empty, use "Module " (note trailing space)
/// 3. Append "1" until unique against symbol namespace AND already-used names
fn make_view_names_unique(views: &mut [VensimView], symbol_names: &HashSet<String>) {
    // used_names uses raw (non-canonicalized) strings for case-sensitive comparison,
    // matching xmutil's std::set<std::string> which does case-sensitive find().
    // The symbol_names check remains case-insensitive (via to_lower_space),
    // matching xmutil's GetNameSpace()->Find() which uses ToLowerSpace internally.
    let mut used_names: HashSet<String> = HashSet::new();

    for view in views.iter_mut() {
        let mut name = normalize_view_title(view.title());

        if name.is_empty() {
            name = "Module ".to_string(); // Note trailing space per xmutil
        }

        while symbol_names.contains(&to_lower_space(&name)) || used_names.contains(&name) {
            name.push('1');
        }

        used_names.insert(name.clone());
        view.set_title(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mdl::convert::SymbolInfo;
    use crate::mdl::view::types::{ViewHeader, ViewVersion};

    fn make_symbol_info(var_type: VariableType) -> SymbolInfo<'static> {
        SymbolInfo {
            var_type,
            equations: vec![],
            inflows: vec![],
            outflows: vec![],
            unwanted: false,
        }
    }

    fn names_from_symbols(
        symbols: &HashMap<String, SymbolInfo<'_>>,
    ) -> std::collections::HashSet<String> {
        symbols.keys().cloned().collect()
    }

    fn create_test_view() -> VensimView {
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Stock A".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        view
    }

    #[test]
    fn test_build_empty_views() {
        let views: Vec<VensimView> = Vec::new();
        let symbols = HashMap::new();
        let result = build_views(views, &symbols, &names_from_symbols(&symbols));
        assert!(result.is_empty());
    }

    #[test]
    fn test_build_single_view() {
        let view = create_test_view();
        let mut symbols = HashMap::new();
        symbols.insert("stock a".to_string(), make_symbol_info(VariableType::Stock));
        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];
        assert_eq!(sf.name.as_deref(), Some("Test View"));
        assert!(!sf.elements.is_empty());
    }

    #[test]
    fn test_create_sector_group() {
        let view = create_test_view();
        // Typical starting position: x=100, y=100
        let group = create_sector_group(&view, view.title(), 0, 100, 100);

        if let ViewElement::Group(g) = group {
            assert_eq!(g.name, "Test View");
            assert!(g.width > 0.0);
            assert!(g.height > 0.0);
            // top_left_x = start_x - 40 = 60, x = top_left_x + width/2
            // top_left_y = start_y = 100, y = top_left_y + height/2
            // Group coordinates should be CENTER, not top-left
            assert_eq!(g.x, 60.0 + g.width / 2.0);
            assert_eq!(g.y, 100.0 + g.height / 2.0);
        } else {
            panic!("Expected Group element");
        }
    }

    #[test]
    fn test_time_variable_filtered_out() {
        // Test that the special "Time" variable is filtered from views
        // since it's a built-in system variable that XMILE handles automatically.
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        // Regular variable
        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "x".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Time variable (built-in, typically a ghost reference)
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Time".to_string(),
                x: 200,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: true, // Usually marked as ghost
                bits: 2,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Connector from Time to x
        view.insert(
            3,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 3,
                from_uid: 2,
                to_uid: 1,
                polarity: None,
                letter_polarity: false,
                control_point: (0, 0),
                field4: 0,
                field10: 0,
            }),
        );

        // Add symbol info for x (but not Time - Time is filtered by should_filter_from_view)
        let mut symbols = HashMap::new();
        symbols.insert("x".to_string(), make_symbol_info(VariableType::Aux));
        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];

        // Count element types
        let mut aux_count = 0;
        let mut link_count = 0;
        for elem in &sf.elements {
            match elem {
                ViewElement::Aux(a) => {
                    aux_count += 1;
                    // Time should not appear
                    assert_ne!(
                        a.name.to_lowercase(),
                        "time",
                        "Time variable should be filtered out"
                    );
                }
                ViewElement::Link(_) => link_count += 1,
                _ => {}
            }
        }

        // Should have 1 aux (x only, not Time) and 0 links (connector to Time filtered)
        assert_eq!(
            aux_count, 1,
            "Expected 1 aux element (Time should be filtered)"
        );
        assert_eq!(
            link_count, 0,
            "Expected 0 links (connector involving Time should be filtered)"
        );
    }

    #[test]
    fn test_ghost_variable_becomes_alias() {
        // Test that a ghost variable (is_ghost=true) becomes an Alias element
        // when there's a primary definition of the same variable.
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        // Primary variable at uid 1
        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Contact Rate".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false, // Primary definition
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Ghost variable at uid 2 (same name, is_ghost=true)
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Contact Rate".to_string(),
                x: 200,
                y: 200,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: true, // Ghost/alias
                bits: 2,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Add symbol info for the variable
        let mut symbols = HashMap::new();
        symbols.insert(
            "contact rate".to_string(),
            make_symbol_info(VariableType::Aux),
        );
        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];

        // Count element types
        let mut aux_count = 0;
        let mut alias_count = 0;
        for elem in &sf.elements {
            match elem {
                ViewElement::Aux(_) => aux_count += 1,
                ViewElement::Alias(_) => alias_count += 1,
                _ => {}
            }
        }

        // Should have 1 aux (primary) and 1 alias (ghost)
        assert_eq!(aux_count, 1, "Expected 1 aux element for primary variable");
        assert_eq!(
            alias_count, 1,
            "Expected 1 alias element for ghost variable"
        );
    }

    #[test]
    fn test_view_title_collision_with_symbol_terminates() {
        // Test that view named "Population" with variable "population" terminates
        // without infinite loop (Issue 1 fix)
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Population".to_string(), // Same as variable name after canonicalization
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Population".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert(
            "population".to_string(),
            make_symbol_info(VariableType::Stock),
        );

        // This should complete without infinite loop
        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];
        assert!(!sf.elements.is_empty());
        assert_eq!(
            sf.name.as_deref(),
            Some("Population"),
            "stored view title should preserve original MDL title"
        );
    }

    #[test]
    fn test_view_title_punctuation_is_preserved() {
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Demand/Supply-Overview*2026".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "x".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert("x".to_string(), make_symbol_info(VariableType::Aux));
        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];
        assert_eq!(
            sf.name.as_deref(),
            Some("Demand/Supply-Overview*2026"),
            "stored view title should keep punctuation from MDL"
        );
    }

    #[test]
    fn test_unknown_variable_skipped() {
        // Test that a variable not in symbols is not emitted (Issue 6 fix)
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        // Known variable
        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Known Var".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Unknown variable (not in symbols)
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Unknown Var".to_string(),
                x: 200,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Only add Known Var to symbols
        let mut symbols = HashMap::new();
        symbols.insert("known var".to_string(), make_symbol_info(VariableType::Aux));

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];

        // Should only have 1 element (Known Var), not 2
        let aux_count = sf
            .elements
            .iter()
            .filter(|e| matches!(e, ViewElement::Aux(_)))
            .count();
        assert_eq!(aux_count, 1, "Unknown variable should be skipped");
    }

    #[test]
    fn test_connector_unknown_endpoint_skipped() {
        // Test that a connector with unknown variable endpoint is not emitted (Issue 7 fix)
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        // Known variable
        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Known Var".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Unknown variable (not in symbols)
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Unknown Var".to_string(),
                x: 200,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Connector from Known to Unknown
        view.insert(
            3,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 3,
                from_uid: 1,
                to_uid: 2,
                polarity: None,
                letter_polarity: false,
                control_point: (0, 0),
                field4: 0,
                field10: 0,
            }),
        );

        // Only add Known Var to symbols
        let mut symbols = HashMap::new();
        symbols.insert("known var".to_string(), make_symbol_info(VariableType::Aux));

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];

        // Should have 0 links (connector to unknown variable should be skipped)
        let link_count = sf
            .elements
            .iter()
            .filter(|e| matches!(e, ViewElement::Link(_)))
            .count();
        assert_eq!(
            link_count, 0,
            "Connector with unknown endpoint should be skipped"
        );
    }

    #[test]
    fn test_attached_valve_self_connector_skipped() {
        // A type-1 connector from an attached valve back to itself is used to
        // encode an interior flow pipe bend point, not a causal link.
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            3,
            VensimElement::Valve(super::super::types::VensimValve {
                uid: 3,
                name: "444".to_string(),
                x: 150,
                y: 100,
                width: 6,
                height: 8,
                attached: true,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            4,
            VensimElement::Variable(VensimVariable {
                uid: 4,
                name: "Flow Rate".to_string(),
                x: 150,
                y: 116,
                width: 40,
                height: 20,
                attached: true,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        let bend_connector = super::super::types::VensimConnector {
            uid: 10,
            from_uid: 3,
            to_uid: 3,
            polarity: None,
            letter_polarity: false,
            control_point: (175, 120),
            field4: 0,
            field10: 0,
        };
        view.insert(10, VensimElement::Connector(bend_connector.clone()));

        let mut symbols = HashMap::new();
        symbols.insert(
            "flow rate".to_string(),
            make_symbol_info(VariableType::Flow),
        );
        let (valve_to_flow, _flow_to_valve) = build_attached_valve_flow_maps(&view);

        let converted = convert_connector(&bend_connector, 10, &view, 0, &symbols, &valve_to_flow);
        assert!(
            converted.is_none(),
            "attached-valve self connector should be treated as flow pipe geometry"
        );
    }

    #[test]
    fn test_build_views_ignores_attached_valve_bend_connectors() {
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Stock A".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Stock B".to_string(),
                x: 220,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            3,
            VensimElement::Valve(super::super::types::VensimValve {
                uid: 3,
                name: "444".to_string(),
                x: 160,
                y: 100,
                width: 6,
                height: 8,
                attached: true,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            4,
            VensimElement::Variable(VensimVariable {
                uid: 4,
                name: "Flow Rate".to_string(),
                x: 160,
                y: 116,
                width: 40,
                height: 20,
                attached: true,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Flow endpoints.
        view.insert(
            5,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 5,
                from_uid: 3,
                to_uid: 1,
                polarity: None,
                letter_polarity: false,
                control_point: (110, 100),
                field4: 0,
                field10: 0,
            }),
        );
        view.insert(
            6,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 6,
                from_uid: 3,
                to_uid: 3,
                polarity: None,
                letter_polarity: false,
                control_point: (160, 130),
                field4: 0,
                field10: 0,
            }),
        );
        view.insert(
            7,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 7,
                from_uid: 3,
                to_uid: 2,
                polarity: None,
                letter_polarity: false,
                control_point: (210, 100),
                field4: 0,
                field10: 0,
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert(
            "stock a".to_string(),
            SymbolInfo {
                var_type: VariableType::Stock,
                equations: vec![],
                inflows: vec![],
                outflows: vec!["flow rate".to_string()],
                unwanted: false,
            },
        );
        symbols.insert(
            "stock b".to_string(),
            SymbolInfo {
                var_type: VariableType::Stock,
                equations: vec![],
                inflows: vec!["flow rate".to_string()],
                outflows: vec![],
                unwanted: false,
            },
        );
        symbols.insert(
            "flow rate".to_string(),
            make_symbol_info(VariableType::Flow),
        );

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));

        assert_eq!(result.len(), 1);
        let View::StockFlow(sf) = &result[0];
        let link_count = sf
            .elements
            .iter()
            .filter(|e| matches!(e, ViewElement::Link(_)))
            .count();
        assert_eq!(
            link_count, 0,
            "flow pipe bend connectors should not become causal links"
        );
    }

    #[test]
    fn test_build_views_resolves_nonadjacent_attached_valve() {
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Stock A".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Stock B".to_string(),
                x: 300,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            100,
            VensimElement::Valve(super::super::types::VensimValve {
                uid: 100,
                name: "100".to_string(),
                x: 200,
                y: 100,
                width: 6,
                height: 8,
                attached: true,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            6,
            VensimElement::Variable(VensimVariable {
                uid: 6,
                name: "Flow Rate".to_string(),
                x: 200,
                y: 116,
                width: 40,
                height: 20,
                attached: true,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            101,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 101,
                from_uid: 100,
                to_uid: 1,
                polarity: None,
                letter_polarity: false,
                control_point: (122, 100),
                field4: 0,
                field10: 0,
            }),
        );
        view.insert(
            102,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 102,
                from_uid: 100,
                to_uid: 2,
                polarity: None,
                letter_polarity: false,
                control_point: (278, 100),
                field4: 0,
                field10: 0,
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert(
            "stock a".to_string(),
            SymbolInfo {
                var_type: VariableType::Stock,
                equations: vec![],
                inflows: vec![],
                outflows: vec!["flow rate".to_string()],
                unwanted: false,
            },
        );
        symbols.insert(
            "stock b".to_string(),
            SymbolInfo {
                var_type: VariableType::Stock,
                equations: vec![],
                inflows: vec!["flow rate".to_string()],
                outflows: vec![],
                unwanted: false,
            },
        );
        symbols.insert(
            "flow rate".to_string(),
            make_symbol_info(VariableType::Flow),
        );

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let stock_uids: HashMap<&str, i32> = sf
            .elements
            .iter()
            .filter_map(|elem| {
                if let ViewElement::Stock(stock) = elem {
                    Some((stock.name.as_str(), stock.uid))
                } else {
                    None
                }
            })
            .collect();

        let flow = sf
            .elements
            .iter()
            .find_map(|elem| {
                if let ViewElement::Flow(flow) = elem {
                    Some(flow)
                } else {
                    None
                }
            })
            .expect("expected converted flow");

        assert_eq!(
            flow.points.first().and_then(|pt| pt.attached_to_uid),
            stock_uids.get("Stock_A").copied(),
            "source endpoint should remain attached to Stock_A",
        );
        assert_eq!(
            flow.points.last().and_then(|pt| pt.attached_to_uid),
            stock_uids.get("Stock_B").copied(),
            "sink endpoint should remain attached to Stock_B",
        );
    }

    #[test]
    fn test_stock_targeted_causal_link_is_preserved() {
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Inventory".to_string(),
                x: 220,
                y: 120,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Policy".to_string(),
                x: 80,
                y: 120,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            3,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 3,
                from_uid: 2,
                to_uid: 1,
                polarity: Some('+'),
                letter_polarity: false,
                control_point: (150, 120),
                field4: 0,
                field10: 7,
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert(
            "inventory".to_string(),
            make_symbol_info(VariableType::Stock),
        );
        symbols.insert("policy".to_string(), make_symbol_info(VariableType::Aux));

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let stock_uid = sf
            .elements
            .iter()
            .find_map(|elem| match elem {
                ViewElement::Stock(stock) => Some(stock.uid),
                _ => None,
            })
            .expect("expected stock element");
        let aux_uid = sf
            .elements
            .iter()
            .find_map(|elem| match elem {
                ViewElement::Aux(aux) => Some(aux.uid),
                _ => None,
            })
            .expect("expected aux element");
        let link = sf
            .elements
            .iter()
            .find_map(|elem| match elem {
                ViewElement::Link(link) => Some(link),
                _ => None,
            })
            .expect("expected causal link");

        assert_eq!(link.from_uid, aux_uid, "link should start at the aux");
        assert_eq!(link.to_uid, stock_uid, "link should still target the stock");
        assert_eq!(
            link.polarity,
            Some(view_element::LinkPolarity::Positive),
            "polarity should be preserved",
        );

        let sketch_compat = sf.sketch_compat.as_ref().expect("expected sketch compat");
        let link_compat = sketch_compat
            .links
            .iter()
            .find(|compat| compat.uid == link.uid)
            .expect("expected link sketch compat");
        assert_eq!(link_compat.field4, 0);
        assert_eq!(link_compat.field10, 7);
    }

    #[test]
    fn test_attached_valve_connector_resolves_to_flow_uid() {
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Stock A".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Stock B".to_string(),
                x: 300,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            100,
            VensimElement::Valve(super::super::types::VensimValve {
                uid: 100,
                name: "100".to_string(),
                x: 200,
                y: 100,
                width: 6,
                height: 8,
                attached: true,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            6,
            VensimElement::Variable(VensimVariable {
                uid: 6,
                name: "Flow Rate".to_string(),
                x: 200,
                y: 116,
                width: 40,
                height: 20,
                attached: true,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            7,
            VensimElement::Variable(VensimVariable {
                uid: 7,
                name: "Policy".to_string(),
                x: 80,
                y: 60,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            101,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 101,
                from_uid: 100,
                to_uid: 1,
                polarity: None,
                letter_polarity: false,
                control_point: (122, 100),
                field4: 100,
                field10: 0,
            }),
        );
        view.insert(
            102,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 102,
                from_uid: 100,
                to_uid: 2,
                polarity: None,
                letter_polarity: false,
                control_point: (278, 100),
                field4: 4,
                field10: 0,
            }),
        );
        view.insert(
            103,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 103,
                from_uid: 7,
                to_uid: 100,
                polarity: Some('+'),
                letter_polarity: false,
                control_point: (150, 70),
                field4: 1,
                field10: 9,
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert(
            "stock a".to_string(),
            SymbolInfo {
                var_type: VariableType::Stock,
                equations: vec![],
                inflows: vec![],
                outflows: vec!["flow rate".to_string()],
                unwanted: false,
            },
        );
        symbols.insert(
            "stock b".to_string(),
            SymbolInfo {
                var_type: VariableType::Stock,
                equations: vec![],
                inflows: vec!["flow rate".to_string()],
                outflows: vec![],
                unwanted: false,
            },
        );
        symbols.insert(
            "flow rate".to_string(),
            make_symbol_info(VariableType::Flow),
        );
        symbols.insert("policy".to_string(), make_symbol_info(VariableType::Aux));

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let flow_uid = sf
            .elements
            .iter()
            .find_map(|elem| match elem {
                ViewElement::Flow(flow) => Some(flow.uid),
                _ => None,
            })
            .expect("expected flow element");
        let link = sf
            .elements
            .iter()
            .find_map(|elem| match elem {
                ViewElement::Link(link) => Some(link),
                _ => None,
            })
            .expect("expected causal link");

        // A causal connector whose `to` endpoint is an attached valve (type 11)
        // is resolved at parse time to the flow variable's UID, so the writer
        // never needs to know an endpoint was a valve. The connector's own
        // fields (field4 -- here 1, meaning "curved", and field10) still survive.
        assert_eq!(
            link.to_uid, flow_uid,
            "datamodel link should target the flow, not the synthetic valve",
        );
        assert_eq!(
            link.polarity,
            Some(view_element::LinkPolarity::Positive),
            "polarity should be preserved",
        );

        let sketch_compat = sf.sketch_compat.as_ref().expect("expected sketch compat");
        let link_compat = sketch_compat
            .links
            .iter()
            .find(|compat| compat.uid == link.uid)
            .expect("expected link sketch compat");
        assert_eq!(link_compat.field4, 1);
        assert_eq!(link_compat.field10, 9);
    }

    // --- Compat field population tests (AC2.1, AC2.2) ---

    #[test]
    fn test_stock_compat_preserves_dimensions() {
        // AC2.1: Stock elements preserve original width/height/bits
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Test Stock".to_string(),
                x: 100,
                y: 50,
                width: 53,
                height: 32,
                attached: false,
                is_ghost: false,
                bits: 131,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert(
            "test stock".to_string(),
            make_symbol_info(VariableType::Stock),
        );

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let stock = sf
            .elements
            .iter()
            .find_map(|e| {
                if let ViewElement::Stock(s) = e {
                    Some(s)
                } else {
                    None
                }
            })
            .expect("expected stock element");

        let compat = stock.compat.as_ref().expect("expected compat on stock");
        assert_eq!(compat.width, 53.0);
        assert_eq!(compat.height, 32.0);
        assert_eq!(compat.bits, 131);
    }

    #[test]
    fn test_aux_compat_preserves_dimensions() {
        // AC2.2: Aux elements preserve original dimensions and bits
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Test Aux".to_string(),
                x: 200,
                y: 150,
                width: 45,
                height: 25,
                attached: false,
                is_ghost: false,
                bits: 7,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert("test aux".to_string(), make_symbol_info(VariableType::Aux));

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let aux = sf
            .elements
            .iter()
            .find_map(|e| {
                if let ViewElement::Aux(a) = e {
                    Some(a)
                } else {
                    None
                }
            })
            .expect("expected aux element");

        let compat = aux.compat.as_ref().expect("expected compat on aux");
        assert_eq!(compat.width, 45.0);
        assert_eq!(compat.height, 25.0);
        assert_eq!(compat.bits, 7);
    }

    #[test]
    fn test_flow_compat_preserves_valve_and_label_dimensions() {
        // AC2.2: Flow elements preserve valve compat and label compat
        use super::super::types::VensimValve;

        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        // Stock for flow endpoint
        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Stock A".to_string(),
                x: 50,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Valve at uid 2
        view.insert(
            2,
            VensimElement::Valve(VensimValve {
                uid: 2,
                name: "444".to_string(),
                x: 150,
                y: 100,
                width: 9,
                height: 11,
                attached: true,
                bits: 17,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Flow variable at uid 3 (attached to valve)
        view.insert(
            3,
            VensimElement::Variable(VensimVariable {
                uid: 3,
                name: "Flow Rate".to_string(),
                x: 150,
                y: 120,
                width: 55,
                height: 35,
                attached: true,
                is_ghost: false,
                bits: 99,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert("stock a".to_string(), make_symbol_info(VariableType::Stock));
        symbols.insert(
            "flow rate".to_string(),
            make_symbol_info(VariableType::Flow),
        );

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let flow = sf
            .elements
            .iter()
            .find_map(|e| {
                if let ViewElement::Flow(f) = e {
                    Some(f)
                } else {
                    None
                }
            })
            .expect("expected flow element");

        // compat comes from the valve
        let compat = flow
            .compat
            .as_ref()
            .expect("expected compat on flow (from valve)");
        assert_eq!(compat.width, 9.0);
        assert_eq!(compat.height, 11.0);
        assert_eq!(compat.bits, 17);

        // label_compat comes from the flow variable itself
        let label_compat = flow
            .label_compat
            .as_ref()
            .expect("expected label_compat on flow");
        assert_eq!(label_compat.width, 55.0);
        assert_eq!(label_compat.height, 35.0);
        assert_eq!(label_compat.bits, 99);
    }

    #[test]
    fn test_flow_label_side_from_offset() {
        use view_element::LabelSide;
        // Label drawn below the valve (Vensim's usual placement, ~16-20px down).
        assert_eq!(flow_label_side(150, 119, 150, 100), LabelSide::Bottom);
        // Label drawn above the valve.
        assert_eq!(flow_label_side(150, 80, 150, 100), LabelSide::Top);
        // Label drawn to the left / right (vertical-pipe flows).
        assert_eq!(flow_label_side(120, 100, 150, 100), LabelSide::Left);
        assert_eq!(flow_label_side(190, 100, 150, 100), LabelSide::Right);
        // Diagonal placements pick the dominant axis; ties favour vertical.
        assert_eq!(flow_label_side(160, 130, 150, 100), LabelSide::Bottom);
        assert_eq!(flow_label_side(170, 95, 150, 100), LabelSide::Right);
        assert_eq!(flow_label_side(145, 95, 150, 100), LabelSide::Top);
        // Label sitting on the anchor (e.g. an unattached flow) -> Center.
        assert_eq!(flow_label_side(150, 100, 150, 100), LabelSide::Center);
    }

    #[test]
    fn test_flow_label_side_recovered_from_sketch() {
        // A Vensim flow whose label box is drawn *above* the valve should come
        // back as LabelSide::Top, not the old hard-coded Bottom -- otherwise an
        // MDL->MDL round trip would silently move the label to the other side.
        use super::super::types::VensimValve;

        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);
        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Stock A".to_string(),
                x: 50,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );
        view.insert(
            2,
            VensimElement::Valve(VensimValve {
                uid: 2,
                name: "444".to_string(),
                x: 150,
                y: 100,
                width: 9,
                height: 11,
                attached: true,
                bits: 17,
                shape: 0,
                tail: String::new(),
            }),
        );
        // Flow label at (150, 81): 19px *above* the valve.
        view.insert(
            3,
            VensimElement::Variable(VensimVariable {
                uid: 3,
                name: "Flow Rate".to_string(),
                x: 150,
                y: 81,
                width: 55,
                height: 11,
                attached: true,
                is_ghost: false,
                bits: 3,
                shape: 40,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert("stock a".to_string(), make_symbol_info(VariableType::Stock));
        symbols.insert(
            "flow rate".to_string(),
            make_symbol_info(VariableType::Flow),
        );

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];
        let flow = sf
            .elements
            .iter()
            .find_map(|e| match e {
                ViewElement::Flow(f) => Some(f),
                _ => None,
            })
            .expect("expected flow element");
        // The flow element is anchored on the valve (at y=100 before
        // composition) while the label box was drawn 19px above it, so the
        // recovered side is Top -- not the old hard-coded Bottom. (Getting Top
        // also confirms the anchor is the valve, not the label box: a label
        // sitting on its own anchor would resolve to Center.)
        assert_eq!(flow.label_side, view_element::LabelSide::Top);
    }

    #[test]
    fn test_cloud_compat_preserves_dimensions() {
        // AC2.2: Cloud elements preserve original dimensions and bits
        use super::super::types::VensimValve;

        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        // Cloud (comment) at uid 1
        view.insert(
            1,
            VensimElement::Comment(VensimComment {
                uid: 1,
                text: "".to_string(),
                x: 50,
                y: 100,
                width: 18,
                height: 18,
                scratch_name: false,
                bits: 12,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Stock at uid 2
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Stock B".to_string(),
                x: 250,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Valve at uid 3
        view.insert(
            3,
            VensimElement::Valve(VensimValve {
                uid: 3,
                name: "444".to_string(),
                x: 150,
                y: 100,
                width: 6,
                height: 8,
                attached: true,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Flow at uid 4 (attached to valve)
        view.insert(
            4,
            VensimElement::Variable(VensimVariable {
                uid: 4,
                name: "Flow Rate".to_string(),
                x: 150,
                y: 120,
                width: 40,
                height: 20,
                attached: true,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Connector from valve to cloud (cloud detection requires conn.to_uid == comment_uid)
        view.insert(
            5,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 5,
                from_uid: 3,
                to_uid: 1,
                polarity: None,
                letter_polarity: false,
                control_point: (100, 100),
                field4: 0,
                field10: 0,
            }),
        );

        // Connector from valve to stock
        view.insert(
            6,
            VensimElement::Connector(super::super::types::VensimConnector {
                uid: 6,
                from_uid: 3,
                to_uid: 2,
                polarity: None,
                letter_polarity: false,
                control_point: (200, 100),
                field4: 0,
                field10: 0,
            }),
        );

        let mut symbols = HashMap::new();
        let mut stock_info = make_symbol_info(VariableType::Stock);
        stock_info.inflows = vec!["flow rate".to_string()];
        symbols.insert("stock b".to_string(), stock_info);
        symbols.insert(
            "flow rate".to_string(),
            make_symbol_info(VariableType::Flow),
        );

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let cloud = sf
            .elements
            .iter()
            .find_map(|e| {
                if let ViewElement::Cloud(c) = e {
                    Some(c)
                } else {
                    None
                }
            })
            .expect("expected cloud element");

        let compat = cloud.compat.as_ref().expect("expected compat on cloud");
        assert_eq!(compat.width, 18.0);
        assert_eq!(compat.height, 18.0);
        assert_eq!(compat.bits, 12);
    }

    #[test]
    fn test_alias_compat_preserves_dimensions() {
        // AC2.2: Alias elements preserve original dimensions and bits
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        // Primary variable at uid 1
        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Contact Rate".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        // Ghost/alias at uid 2 with non-default dimensions
        view.insert(
            2,
            VensimElement::Variable(VensimVariable {
                uid: 2,
                name: "Contact Rate".to_string(),
                x: 300,
                y: 400,
                width: 48,
                height: 24,
                attached: false,
                is_ghost: true,
                bits: 130,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert(
            "contact rate".to_string(),
            make_symbol_info(VariableType::Aux),
        );

        let result = build_views(vec![view], &symbols, &names_from_symbols(&symbols));
        let View::StockFlow(sf) = &result[0];

        let alias = sf
            .elements
            .iter()
            .find_map(|e| {
                if let ViewElement::Alias(a) = e {
                    Some(a)
                } else {
                    None
                }
            })
            .expect("expected alias element");

        let compat = alias.compat.as_ref().expect("expected compat on alias");
        assert_eq!(compat.width, 48.0);
        assert_eq!(compat.height, 24.0);
        assert_eq!(compat.bits, 130);
    }

    #[test]
    fn test_font_flows_to_stock_flow() {
        // AC1.4: font string from the parsed view header should appear in StockFlow.font
        let font_spec =
            "192-192-192,0,Verdana|10||0-0-0|0-0-0|0-0-255|-1--1--1|-1--1--1|96,96,100,0";
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: Some(font_spec.to_string()),
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Test Aux".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert("test aux".to_string(), make_symbol_info(VariableType::Aux));
        let all_names = names_from_symbols(&symbols);

        let views = build_views(vec![view], &symbols, &all_names);
        assert_eq!(views.len(), 1);

        let View::StockFlow(sf) = &views[0];
        assert_eq!(sf.font.as_deref(), Some(font_spec));
    }

    #[test]
    fn test_no_font_gives_none_in_stock_flow() {
        let header = ViewHeader {
            version: ViewVersion::V300,
            title: "Test View".to_string(),
            font: None,
        };
        let mut view = VensimView::new(header);

        view.insert(
            1,
            VensimElement::Variable(VensimVariable {
                uid: 1,
                name: "Test Aux".to_string(),
                x: 100,
                y: 100,
                width: 40,
                height: 20,
                attached: false,
                is_ghost: false,
                bits: 3,
                shape: 0,
                tail: String::new(),
            }),
        );

        let mut symbols = HashMap::new();
        symbols.insert("test aux".to_string(), make_symbol_info(VariableType::Aux));
        let all_names = names_from_symbols(&symbols);

        let views = build_views(vec![view], &symbols, &all_names);
        assert_eq!(views.len(), 1);

        let View::StockFlow(sf) = &views[0];
        assert!(sf.font.is_none());
    }
}
