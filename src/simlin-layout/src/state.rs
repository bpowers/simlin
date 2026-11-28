// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! A diagram being made or edited, and what an edit does to it before anything
//! is placed.

use std::collections::{HashMap, HashSet};

use simlin_base::common::canonicalize;
use simlin_base::datamodel::{self, ViewElement};

use super::text::default_wrapping;
use super::uid::UidManager;

/// A diagram being made or edited: its elements, and who owns which uid.
pub(crate) struct LayoutState {
    pub(crate) uid_manager: UidManager,

    /// Canonical ident -> original display name (pre-built for O(1) lookup).
    pub(crate) display_names: HashMap<String, String>,

    pub(crate) elements: Vec<ViewElement>,
}

impl LayoutState {
    /// Nothing drawn yet: the model's names, and the uids its variables carry.
    pub(crate) fn new(model: &datamodel::Model) -> Self {
        let mut uid_manager = UidManager::new();
        let mut display_names = HashMap::new();
        for var in &model.variables {
            let ident = var.get_ident();
            display_names.insert(canonicalize(ident).into_owned(), ident.to_string());
            let uid = match var {
                datamodel::Variable::Stock(s) => s.uid,
                datamodel::Variable::Flow(f) => f.uid,
                datamodel::Variable::Aux(a) => a.uid,
                datamodel::Variable::Module(m) => m.uid,
            };
            if let Some(uid) = uid {
                uid_manager.add(uid, ident);
            }
        }
        Self {
            uid_manager,
            display_names,
            elements: Vec::new(),
        }
    }

    /// The state of an existing diagram, for an edit to it.
    pub(crate) fn from_existing_view(
        old_view: &datamodel::StockFlow,
        model: &datamodel::Model,
    ) -> Self {
        let mut state = Self::new(model);
        for elem in &old_view.elements {
            // Only a variable's element is looked up by name: a group or a
            // label that happens to share one's name must not be found by it.
            let ident = match elem {
                ViewElement::Aux(a) => canonicalize(&a.name).into_owned(),
                ViewElement::Stock(s) => canonicalize(&s.name).into_owned(),
                ViewElement::Flow(f) => canonicalize(&f.name).into_owned(),
                ViewElement::Module(m) => canonicalize(&m.name).into_owned(),
                ViewElement::Group(_)
                | ViewElement::Cloud(_)
                | ViewElement::Link(_)
                | ViewElement::Alias(_) => String::new(),
            };
            state.uid_manager.add(elem.get_uid(), &ident);
            // Nor may anything new take a uid the view refers to and does not
            // draw.
            for uid in elem.referenced_uids() {
                state.uid_manager.reserve(uid);
            }
        }
        state.elements = old_view.elements.to_vec();
        state
    }

    /// Get or allocate a UID for a variable by its canonical ident.
    pub(crate) fn get_or_alloc_uid(&mut self, ident: &str) -> i32 {
        self.uid_manager.alloc(ident)
    }

    /// Whether a stock of this uid is drawn. A view may leave one out, and
    /// draw the flows at it from or into clouds.
    pub(crate) fn draws_stock(&self, uid: i32) -> bool {
        self.elements
            .iter()
            .any(|e| matches!(e, ViewElement::Stock(s) if s.uid == uid))
    }

    /// Get the display name for a variable, preferring the original case.
    pub(crate) fn display_name(&self, canonical_ident: &str) -> String {
        self.display_names
            .get(canonical_ident)
            .cloned()
            .unwrap_or_else(|| canonical_ident.to_string())
    }

    /// Remove a variable and its associated view elements (clouds, aliases, links)
    /// from the layout state.
    ///
    /// The ident-to-UID mapping is intentionally retained in `uid_manager` so that
    /// `identify_new_elements` can detect the UID as orphaned (present in uid_manager
    /// but absent from elements) and rebuild the element with the correct type.
    /// This is used by the flow-reset and kind-change paths in `incremental_layout`.
    pub(crate) fn apply_deletion(&mut self, deleted_ident: &str) {
        let canonical = canonicalize(deleted_ident);
        let deleted_uid = match self.uid_manager.get_uid(&canonical) {
            Some(uid) => uid,
            None => return,
        };

        let removed_alias_uids: Vec<i32> = self
            .elements
            .iter()
            .filter_map(|elem| match elem {
                ViewElement::Alias(a) if a.alias_of_uid == deleted_uid => Some(a.uid),
                _ => None,
            })
            .collect();

        self.elements.retain(|elem| match elem {
            ViewElement::Aux(a) if a.uid == deleted_uid => false,
            ViewElement::Stock(s) if s.uid == deleted_uid => false,
            ViewElement::Flow(f) if f.uid == deleted_uid => false,
            ViewElement::Module(m) if m.uid == deleted_uid => false,
            // A link touching one of the variable's aliases goes with the
            // alias: the connector diff keeps a link it cannot explain, so
            // nothing else removes it.
            ViewElement::Link(l)
                if [l.from_uid, l.to_uid]
                    .iter()
                    .any(|u| *u == deleted_uid || removed_alias_uids.contains(u)) =>
            {
                false
            }
            ViewElement::Cloud(c) if c.flow_uid == deleted_uid => false,
            ViewElement::Alias(a) if a.alias_of_uid == deleted_uid => false,
            _ => true,
        });

        self.display_names.remove(canonical.as_ref());
    }

    /// Remove a variable's element so this pass rebuilds it -- its kind
    /// changed, or the stocks its flow attaches to did -- keeping everything
    /// that refers to it by uid. The uid stays mapped, so the rebuilt element
    /// takes it and the links and aliases touching it survive (the connector
    /// diff still drops a link whose dependency is gone); its display name stays
    /// for the rebuild to read. Its clouds go: they belong
    /// to the old pipe.
    pub(crate) fn remove_for_rebuild(&mut self, ident: &str) {
        let canonical = canonicalize(ident).into_owned();
        let Some(uid) = self.uid_manager.get_uid(&canonical) else {
            return;
        };
        self.elements.retain(|elem| match elem {
            ViewElement::Aux(_)
            | ViewElement::Stock(_)
            | ViewElement::Flow(_)
            | ViewElement::Module(_) => elem.get_uid() != uid,
            ViewElement::Cloud(c) => c.flow_uid != uid,
            ViewElement::Link(_) | ViewElement::Alias(_) | ViewElement::Group(_) => true,
        });
    }

    /// Update a variable's identity in-place while preserving its
    /// position and UID.  Updates the element name, uid_manager
    /// mapping, and display_names entry.
    pub(crate) fn apply_rename(
        &mut self,
        old_ident: &str,
        new_ident: &str,
        new_display_name: &str,
    ) {
        let old_canonical = canonicalize(old_ident).into_owned();
        let uid = match self.uid_manager.get_uid(&old_canonical) {
            Some(uid) => uid,
            None => return,
        };

        for elem in &mut self.elements {
            if elem.get_uid() != uid {
                continue;
            }
            let formatted = default_wrapping(new_display_name);
            match elem {
                ViewElement::Aux(a) => a.name = formatted,
                ViewElement::Stock(s) => s.name = formatted,
                ViewElement::Flow(f) => f.name = formatted,
                ViewElement::Module(m) => m.name = formatted,
                _ => {}
            }
            break;
        }

        let new_canonical = canonicalize(new_ident).into_owned();
        self.uid_manager.rename(&old_canonical, &new_canonical);
        self.display_names.remove(&old_canonical);
        self.display_names
            .insert(new_canonical, new_display_name.to_string());
    }

    /// Walk model variables and identify which ones are not yet represented
    /// in this layout state (either no UID mapping or no view element with
    /// that UID), classifying each by variable type.
    pub(crate) fn identify_new_elements(&self, model: &datamodel::Model) -> NewElements {
        let existing_uids: HashSet<i32> = self.elements.iter().map(|e| e.get_uid()).collect();

        let mut new_stocks = Vec::new();
        let mut new_flows = Vec::new();
        let mut new_auxes = Vec::new();
        let mut new_modules = Vec::new();

        for var in &model.variables {
            let canonical = canonicalize(var.get_ident()).into_owned();
            let is_new = match self.uid_manager.get_uid(&canonical) {
                None => true,
                Some(uid) => !existing_uids.contains(&uid),
            };

            if is_new {
                match var {
                    datamodel::Variable::Stock(_) => new_stocks.push(canonical),
                    datamodel::Variable::Flow(_) => new_flows.push(canonical),
                    datamodel::Variable::Aux(_) => new_auxes.push(canonical),
                    datamodel::Variable::Module(_) => new_modules.push(canonical),
                }
            }
        }

        NewElements {
            new_stocks,
            new_flows,
            new_auxes,
            new_modules,
        }
    }
}

/// Variables in the model that have no corresponding view element in
/// the current layout state, classified by type.
pub(crate) struct NewElements {
    pub(crate) new_stocks: Vec<String>,
    pub(crate) new_flows: Vec<String>,
    pub(crate) new_auxes: Vec<String>,
    pub(crate) new_modules: Vec<String>,
}

impl NewElements {
    /// The new elements whose idents `keep` accepts.
    pub(crate) fn filtered(self, keep: impl Fn(&str) -> bool) -> NewElements {
        let only = |idents: Vec<String>| idents.into_iter().filter(|i| keep(i)).collect();
        NewElements {
            new_stocks: only(self.new_stocks),
            new_flows: only(self.new_flows),
            new_auxes: only(self.new_auxes),
            new_modules: only(self.new_modules),
        }
    }
}
