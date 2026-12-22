// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::collections::HashMap;
use std::io::{BufRead, Cursor, Write};

use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use simlin_base::common::{Result, canonicalize};
use simlin_base::datamodel;

mod as_in_file;
pub mod dimensions;
mod mentions;
mod merge;
pub mod model;
mod save_into;
mod source;
mod unread;
pub mod variables;
pub mod views;

// Re-export submodule types that form the public API
pub use self::dimensions::{Dimension, Gf, GraphicalFunctionKind, GraphicalFunctionScale, Index};
pub use self::model::{
    Connect, Model, Module, NonNegative, Reference, SemanticGroup, Variables, Views,
    XmileLoopMetadata,
};
pub use self::save_into::save_into;
pub use self::variables::{Aux, Flow, Stock, Var, VarElement};
pub use self::views::view_element;
pub use self::views::{View, ViewObject, ViewType};

pub(crate) trait ToXml<W: Clone + Write> {
    fn write_xml(&self, writer: &mut Writer<W>) -> Result<()>;
}

pub(crate) type XmlWriter = Cursor<Vec<u8>>;

macro_rules! import_err(
    ($code:tt, $str:expr) => {{
        use simlin_base::common::{Error, ErrorCode, ErrorKind};
        Err(Error::new(ErrorKind::Model, ErrorCode::$code, Some($str)))
    }}
);

const XMILE_VERSION: &str = "1.0";
// const NS_HTTPS: &str = "https://docs.oasis-open.org/xmile/ns/XMILE/v1.0";
const XML_NS_HTTP: &str = "http://docs.oasis-open.org/xmile/ns/XMILE/v1.0";
const XML_NS_ISEE: &str = "http://iseesystems.com/XMILE";
const XML_NS_SIMLIN: &str = "https://simlin.com/XMILE/v1.0";
const VENDOR: &str = "Simlin";
const PRODUCT_VERSION: &str = "0.1.0";
const PRODUCT_NAME: &str = "Simlin";
const PRODUCT_LANG: &str = "en";

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename = "xmile")]
pub struct File {
    #[serde(default)]
    pub version: String,
    #[serde(rename = "xmlns", default)]
    pub namespace: String, // 'https://docs.oasis-open.org/xmile/ns/XMILE/v1.0'
    pub header: Option<Header>,
    pub ai_information: Option<AiInformation>,
    pub sim_specs: Option<SimSpecs>,
    #[serde(rename = "model_units")]
    pub units: Option<Units>,
    pub dimensions: Option<Dimensions>,
    pub behavior: Option<Behavior>,
    pub style: Option<Style>,
    pub data: Option<Data>,
    #[serde(rename = "model", default)]
    pub models: Vec<Model>,
    #[serde(rename = "macro", default)]
    pub macros: Vec<Macro>,
}

impl ToXml<XmlWriter> for File {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        // xmile tag
        let attrs = &[
            ("version", self.version.as_str()),
            ("xmlns", self.namespace.as_str()),
            ("xmlns:isee", XML_NS_ISEE),
            ("xmlns:simlin", XML_NS_SIMLIN),
        ];
        write_tag_start_with_attrs(writer, "xmile", attrs)?;

        if let Some(ref header) = self.header {
            header.write_xml(writer)?;
        }

        if let Some(ref sim_specs) = self.sim_specs {
            sim_specs.write_xml(writer)?;
        }

        if let Some(Units {
            unit: Some(ref units),
        }) = self.units
        {
            write_tag_start(writer, "model_units")?;
            for unit in units.iter() {
                unit.write_xml(writer)?;
            }
            write_tag_end(writer, "model_units")?;
        }

        if let Some(Dimensions {
            dimensions: Some(ref dimensions),
            ..
        }) = self.dimensions
        {
            write_tag_start(writer, "dimensions")?;
            for dim in dimensions.iter() {
                dim.write_xml(writer)?;
            }
            write_tag_end(writer, "dimensions")?;
        }

        for model in self.models.iter() {
            model.write_xml(writer)?;
        }

        // A <macro> is a top-level sibling of <model>; emit them after the
        // models, before closing </xmile>.
        for mac in self.macros.iter() {
            mac.write_xml(writer)?;
        }

        write_tag_end(writer, "xmile")
    }
}

impl SimSpecs {
    /// A model's own settings over the file's: they "override specific global
    /// defaults" (XMILE 1.0 section 2.3), so each one the model does not give
    /// is the file's.
    fn over(self, file: &SimSpecs) -> SimSpecs {
        SimSpecs {
            start: self.start,
            stop: self.stop,
            dt: self.dt.or_else(|| file.dt.clone()),
            save_step: self.save_step.or(file.save_step),
            method: self.method.or_else(|| file.method.clone()),
            time_units: self.time_units.or_else(|| file.time_units.clone()),
        }
    }
}

impl From<File> for datamodel::Project {
    fn from(mut file: File) -> Self {
        if let Some(specs) = &file.sim_specs {
            for model in &mut file.models {
                model.sim_specs = model.sim_specs.take().map(|own| own.over(specs));
            }
        }
        datamodel::Project {
            name: file
                .header
                .as_ref()
                .map(|header| header.name.clone().unwrap_or_default())
                .unwrap_or_default(),
            sim_specs: datamodel::SimSpecs::from(file.sim_specs.unwrap_or(SimSpecs {
                start: 0.0,
                stop: 10.0,
                dt: Some(Dt {
                    value: 1.0,
                    reciprocal: None,
                }),
                save_step: None,
                method: None,
                time_units: None,
            })),
            dimensions: match file.dimensions {
                None => vec![],
                Some(dimensions) => dimensions
                    .dimensions
                    .unwrap_or_default()
                    .into_iter()
                    .map(datamodel::Dimension::from)
                    .collect(),
            },
            units: match file.units {
                None => vec![],
                Some(units) => units
                    .unit
                    .unwrap_or_default()
                    .into_iter()
                    .map(datamodel::Unit::from)
                    .collect(),
            },
            models: file
                .models
                .into_iter()
                .map(datamodel::Model::from)
                .collect(),
            source: None,
            ai_information: file.ai_information.map(|ai| datamodel::AiInformation {
                status: datamodel::AiStatus {
                    key_url: ai.status.key_url,
                    algorithm: ai.status.algorithm,
                    signature: ai.status.signature,
                    tags: ai.status.tags,
                },
                testing: ai.testing.map(|t| datamodel::AiTesting {
                    signed_message_body: t.signed_message_body,
                }),
                log: ai.log,
            }),
        }
    }
}

impl From<datamodel::Project> for File {
    fn from(project: datamodel::Project) -> Self {
        // Scan for conveyor/queue stocks and their advisory sub-features before
        // we consume `models`, so the writer can re-emit the <uses_conveyor>
        // (docs/design/conveyors.md) and <uses_queue> (docs/design/queues.md)
        // headers. The per-stock <conveyor>/<queue/> blocks are the
        // authoritative signal; the headers are Stella/isee interop fidelity
        // only. <uses_conveyor> carries arrest="true" when any conveyor has an
        // <arrest> expression and leak="true" when any flow is leak-marked;
        // <uses_queue> carries overflow="true" when any queue outflow is an
        // overflow.
        let has_conveyor = project.models.iter().any(|m| {
            m.variables
                .iter()
                .any(|v| matches!(v, datamodel::Variable::Stock(s) if s.compat.conveyor.is_some()))
        });
        let has_arrest = project.models.iter().any(|m| {
            m.variables.iter().any(|v| {
                matches!(v, datamodel::Variable::Stock(s)
                    if s.compat.conveyor.as_ref().is_some_and(|c| c.arrest.is_some()))
            })
        });
        let has_leak = project.models.iter().any(|m| {
            m.variables
                .iter()
                .any(|v| matches!(v, datamodel::Variable::Flow(f) if f.compat.leakage.is_some()))
        });
        let has_queue = project.models.iter().any(|m| {
            m.variables
                .iter()
                .any(|v| matches!(v, datamodel::Variable::Stock(s) if s.compat.queue.is_some()))
        });
        let has_overflow = project.models.iter().any(|m| {
            m.variables
                .iter()
                .any(|v| matches!(v, datamodel::Variable::Flow(f) if f.compat.overflow))
        });

        let dimensions = |v: &datamodel::Variable| match v.get_equation() {
            Some(
                datamodel::Equation::ApplyToAll(dimensions, _)
                | datamodel::Equation::Arrayed(dimensions, ..),
            ) => dimensions.len(),
            _ => 0,
        };
        let all = project.models.iter().flat_map(|m| m.variables.iter());
        let most_dimensions = all.map(dimensions).max().unwrap_or(0);

        // Partition models: macro-marked models become top-level <macro>
        // siblings of <model>; the rest stay as ordinary <model>s.
        let (macro_models, plain_models): (Vec<_>, Vec<_>) = project
            .models
            .into_iter()
            .partition(|m| m.macro_spec.is_some());

        // The project's macro registry (canonical macro-model name -> its
        // MacroSpec). Drives the multi-output-invocation extraction so a
        // materialized Variable::Module + binding auxes round-trips through
        // a `simlin:` extension instead of a non-standard <module>.
        let macro_specs: HashMap<String, datamodel::MacroSpec> = macro_models
            .iter()
            .filter_map(|m| {
                m.macro_spec
                    .clone()
                    .map(|spec| (canonicalize(&m.name).into_owned(), spec))
            })
            .collect();

        let macros: Vec<Macro> = macro_models.into_iter().map(Macro::from).collect();

        // Header <options>/<features>. <uses_macros> is emitted whenever the
        // project contains a macro (Simlin supports neither recursive macros nor
        // option filters, so both attributes are fixed "false"); <uses_conveyor>
        // whenever the project contains a conveyor; <uses_queue> whenever it
        // contains a queue; <uses_arrays> whenever a variable has a dimension,
        // with how many one has at most; <uses_submodels> whenever there is more
        // than one model. Emission is deterministic so the round-trip stays
        // byte-stable.
        let mut features: Vec<Feature> = Vec::new();
        if !macros.is_empty() {
            features.push(Feature::UsesMacros {
                recursive_macros: Some(false),
                option_filters: Some(false),
            });
        }
        if has_conveyor {
            features.push(Feature::UsesConveyor {
                arrest: if has_arrest { Some(true) } else { None },
                leak: if has_leak { Some(true) } else { None },
            });
        }
        if has_queue {
            features.push(Feature::UsesQueue {
                overflow: if has_overflow { Some(true) } else { None },
            });
        }
        if most_dimensions > 0 {
            features.push(Feature::UsesArrays {
                maximum_dimensions: Some(most_dimensions as i64),
                invalid_index_value: None,
            });
        }
        if plain_models.len() > 1 {
            features.push(Feature::UsesSubmodels);
        }
        let options = if features.is_empty() {
            None
        } else {
            Some(Options {
                namespace: None,
                features: Some(features),
            })
        };

        File {
            version: XMILE_VERSION.to_owned(),
            namespace: XML_NS_HTTP.to_owned(),
            header: Some(Header {
                vendor: VENDOR.to_owned(),
                product: Product {
                    name: Some(PRODUCT_NAME.to_owned()),
                    language: Some(PRODUCT_LANG.to_owned()),
                    version: Some(PRODUCT_VERSION.to_owned()),
                },
                options,
                name: if project.name.is_empty() {
                    None
                } else {
                    Some(project.name)
                },
                version: None,
                caption: None,
                image: None,
                author: None,
                affiliation: None,
                client: None,
                copyright: None,
                created: None,
                modified: None,
                uuid: None,
                includes: None,
            }),
            // Not written: ISEE's AI information is signed, and the engine cannot sign.
            ai_information: None,
            sim_specs: Some(project.sim_specs.into()),
            dimensions: if project.dimensions.is_empty() {
                None
            } else {
                Some(Dimensions {
                    dimensions: Some(
                        project
                            .dimensions
                            .into_iter()
                            .map(Dimension::from)
                            .collect(),
                    ),
                })
            },
            units: if project.units.is_empty() {
                None
            } else {
                Some(Units {
                    unit: Some(project.units.into_iter().map(Unit::from).collect()),
                })
            },
            behavior: None,
            style: None,
            data: None,
            models: plain_models
                .into_iter()
                .map(|m| {
                    // Extract materialized multi-output invocation clusters
                    // into `simlin:` extension records; the residual model
                    // (cluster vars removed) converts via the ordinary
                    // per-model bridge. Both empty when the project has no
                    // multi-output macros, so non-macro projects are
                    // unaffected.
                    let (residual, invocations) = model::extract_macro_invocations(m, &macro_specs);
                    let mut xmile_model = Model::from(residual);
                    if !invocations.is_empty() {
                        xmile_model.macro_invocations = Some(invocations);
                    }
                    xmile_model
                })
                .collect(),
            macros,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AiInformation {
    pub status: AiStatus,
    pub testing: Option<AiTesting>,
    pub log: Option<String>,
    // TODO: settings
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AiStatus {
    pub key_url: String,
    pub algorithm: String,
    pub signature: String,
    pub tags: HashMap<String, String>,
}

impl<'de> Deserialize<'de> for AiStatus {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct StatusVisitor;

        impl<'de> Visitor<'de> for StatusVisitor {
            type Value = AiStatus;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("an AiStatus with attributes")
            }

            fn visit_map<A>(self, mut map: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut key_url = None;
                let mut algorithm = None;
                let mut signature = None;
                let mut tags = HashMap::new();

                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    match key.as_str() {
                        "@keyurl" => key_url = Some(value),
                        "@algorithm" => algorithm = Some(value),
                        "@signature" => signature = Some(value),
                        k if k.starts_with('@') => {
                            // Remove @ prefix for the tags map
                            tags.insert(k[1..].to_string(), value);
                        }
                        _ => {
                            // Handle non-attribute fields if needed
                            tags.insert(key, value);
                        }
                    }
                }

                Ok(AiStatus {
                    key_url: key_url.ok_or_else(|| serde::de::Error::missing_field("keyurl"))?,
                    algorithm: algorithm
                        .ok_or_else(|| serde::de::Error::missing_field("algorithm"))?,
                    signature: signature
                        .ok_or_else(|| serde::de::Error::missing_field("signature"))?,
                    tags,
                })
            }
        }

        deserializer.deserialize_map(StatusVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AiTesting {
    #[serde(rename = "@signed_message_body")]
    pub signed_message_body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Data {
    // TODO
}

/// A formal parameter of a `<macro>`: the parameter name is the element
/// text; an optional `default` attribute supplies a default value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Parm {
    #[serde(rename = "$text")]
    pub name: String,
    #[serde(rename = "@default", skip_serializing_if = "Option::is_none", default)]
    pub default: Option<String>,
}

/// A top-level XMILE `<macro>` element (a sibling of `<model>`). See
/// `docs/reference/xmile-v1.0.html` §4.8. The XMILE handling is asymmetric:
/// this type is deserialized via serde derives and serialized via a
/// hand-written `ToXml` impl (Task 2). `Eq` is deliberately *not* derived --
/// the `variables`/`sim_specs` fields transitively contain `f64`.
///
/// Deliberately *no* `views` field: the xmutil-emitted `<macro>` carries a
/// `<views>` child (a macro-body diagram) but macro models are non-navigable,
/// so a macro body's views are inert. `quick_xml::de` silently ignores the
/// unknown `<views>` on read and the writer never emits one (a documented
/// intentional non-round-trip).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Macro {
    #[serde(rename = "@name")]
    pub name: String,
    #[serde(rename = "parm", default)]
    pub parms: Vec<Parm>,
    /// The expression-form body / primary-output expression (`<eqn>`).
    pub eqn: Option<String>,
    /// The multi-equation body (§4.8.2); reuses the `<model>` content model.
    pub variables: Option<Variables>,
    /// Present only for parse-completeness; a non-empty value is the
    /// documented unsupported limitation and is rejected at conversion.
    pub sim_specs: Option<SimSpecs>,
    pub doc: Option<String>,
    #[serde(rename = "@namespace")]
    pub namespace: Option<String>,
    /// `simlin:`-namespaced extension: additional output port names, in
    /// order, for a Vensim multi-output (`:`-list) macro. Empty for an
    /// ordinary single-output macro. quick-xml strips the `simlin:` prefix on
    /// read, so the serde rename is the namespace-stripped local name.
    /// Added in Task 3; `#[serde(default)]` so the Task 1 reader compiles.
    #[serde(rename = "additional-outputs", default)]
    pub additional_outputs: Option<MacroAdditionalOutputs>,
}

/// `simlin:`-namespaced extension element recording a multi-output macro's
/// additional output ports. Serialized as
/// `<simlin:additional-outputs names="minval,maxval"/>` -- a comma-separated
/// `names` attribute in declaration order (mirrors `XmileLoopMetadata`'s
/// comma-joined `uids_text`). Emitted only when a macro has additional
/// outputs (single-output macros stay standards-clean -- AC4.5).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct MacroAdditionalOutputs {
    #[serde(rename = "@names", default)]
    pub names: String,
}

impl ToXml<XmlWriter> for MacroAdditionalOutputs {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        let attrs = &[("names", self.names.as_str())];
        write_tag_empty_with_attrs(writer, "simlin:additional-outputs", attrs)
    }
}

impl ToXml<XmlWriter> for Macro {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        // Hand-written, mirroring Model::write_xml. Element order follows the
        // XMILE spec / xmutil shape: <eqn>, then <parm>s, then <variables>,
        // then <doc>, then the simlin: additional-outputs extension.
        let mut attrs = vec![("name", self.name.as_str())];
        if let Some(ref ns) = self.namespace {
            attrs.push(("namespace", ns.as_str()));
        }
        write_tag_start_with_attrs(writer, "macro", &attrs)?;

        if let Some(ref eqn) = self.eqn {
            write_tag(writer, "eqn", eqn)?;
        }

        for parm in self.parms.iter() {
            if let Some(ref default) = parm.default {
                let parm_attrs = &[("default", default.as_str())];
                write_tag_with_attrs(writer, "parm", parm.name.as_str(), parm_attrs)?;
            } else {
                write_tag(writer, "parm", parm.name.as_str())?;
            }
        }

        write_tag_start(writer, "variables")?;
        if let Some(Variables { ref variables }) = self.variables {
            for var in variables.iter() {
                var.write_xml(writer)?;
            }
        }
        write_tag_end(writer, "variables")?;

        if let Some(ref doc) = self.doc {
            write_tag(writer, "doc", doc)?;
        }

        // simlin: additional-outputs extension (Task 3): present only for a
        // multi-output macro. A single-output macro leaves this `None`, so a
        // single-output-only project stays standards-clean (AC4.5).
        if let Some(ref ao) = self.additional_outputs {
            ao.write_xml(writer)?;
        }

        write_tag_end(writer, "macro")
    }
}

impl From<datamodel::Model> for Macro {
    /// Convert a macro-marked `datamodel::Model` into an `xmile::Macro`.
    ///
    /// A formal parameter's port that `Model::new_macro` makes again from its
    /// `<parm>` is left out of `<variables>`. One that says more is written: the
    /// equation Stella gives an input is what the macro is tried out with.
    fn from(model: datamodel::Model) -> Self {
        // A macro model always has a MacroSpec (the partition in
        // `From<datamodel::Project> for File` only routes macro-marked models
        // here). Defaulting keeps this total without an unwrap.
        let spec = model.macro_spec.clone().unwrap_or(datamodel::MacroSpec {
            parameters: vec![],
            primary_output: model.name.clone(),
            additional_outputs: vec![],
        });

        let parm_set: std::collections::HashSet<String> = spec
            .parameters
            .iter()
            .map(|p| canonicalize(p).into_owned())
            .collect();

        let is_port = |v: &datamodel::Variable| parm_set.contains(&*canonicalize(v.get_ident()));
        let (ports, body): (Vec<_>, Vec<_>) = model.variables.into_iter().partition(is_port);
        let made = datamodel::Model::new_macro(&model.name, &spec.parameters, &[], body.clone());
        let said = |port: &datamodel::Variable| made.get_variable(port.get_ident()) != Some(port);
        let ports = ports.into_iter().filter(said);
        let body: Vec<Var> = body.into_iter().chain(ports).map(Var::from).collect();

        let parms: Vec<Parm> = spec
            .parameters
            .iter()
            .map(|p| Parm {
                name: p.clone(),
                default: None,
            })
            .collect();

        // The simlin: additional-outputs extension is emitted ONLY for a
        // multi-output macro (non-empty additional_outputs); a single-output
        // macro stays standards-clean (AC4.5).
        let additional_outputs = if spec.additional_outputs.is_empty() {
            None
        } else {
            Some(MacroAdditionalOutputs {
                names: spec.additional_outputs.join(","),
            })
        };

        Macro {
            name: model.name,
            parms,
            // <eqn> holds the primary-output name (the xmutil shape: the
            // body's primary-output equation is named after the macro).
            eqn: Some(spec.primary_output),
            variables: if body.is_empty() {
                None
            } else {
                Some(Variables { variables: body })
            },
            // Per-macro <sim_specs> is the documented unsupported limitation;
            // never emitted.
            sim_specs: None,
            doc: None,
            namespace: None,
            additional_outputs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct VarDimensions {
    #[serde(rename = "dim")]
    pub dimensions: Option<Vec<VarDimension>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct VarDimension {
    #[serde(rename = "@name")]
    pub name: String,
}

impl ToXml<XmlWriter> for VarDimension {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        let attrs = &[("name", self.name.as_ref())];
        write_tag_with_attrs(writer, "dim", "", attrs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Dimensions {
    #[serde(rename = "dim")]
    pub dimensions: Option<Vec<Dimension>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Header {
    pub vendor: String,
    pub product: Product,
    pub options: Option<Options>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub caption: Option<Caption>,
    pub image: Option<Image>,
    pub author: Option<String>,
    pub affiliation: Option<String>,
    pub client: Option<String>,
    pub copyright: Option<String>,
    pub created: Option<String>, // ISO 8601 date format, e.g. " 2014-08-10"
    pub modified: Option<String>, // ISO 8601 date format
    pub uuid: Option<String>,    // IETF RFC4122 format (84-4-4-12 hex digits with the dashes)
    pub includes: Option<Includes>,
}

pub(crate) fn xml_error(err: std::io::Error) -> simlin_base::common::Error {
    use simlin_base::common::{Error, ErrorCode, ErrorKind};

    Error::new(
        ErrorKind::Import,
        ErrorCode::XmlDeserialization,
        Some(err.to_string()),
    )
}

pub(crate) fn write_tag_start(writer: &mut Writer<XmlWriter>, tag_name: &str) -> Result<()> {
    write_tag_start_with_attrs(writer, tag_name, &[])
}

/// Write an attribute value as XMILE-escaped text: a raw newline becomes
/// the identifier escape `\n`.
///
/// XMILE section 4.1 requires user-specified text (names, documentation,
/// display objects) to spell non-printable characters with these escapes
/// rather than character references, and section 3.2.2.1 defines them for
/// identifiers. The datamodel stores NAMES in that already-escaped form
/// (Stella files read as `hares killed\nper lynx`, two characters), so an
/// existing backslash is written verbatim; only a raw newline is converted.
/// Without this an XML parser's attribute-value normalization turns a raw
/// newline into a space on read, silently losing the break.
///
/// Only the newline is escaped. A raw tab or carriage return is written as
/// the space that normalization makes of it (which canonicalizes to `_`
/// exactly as the JSON reader folds it), because neither the Rust nor the
/// TS canonicalizer decodes a `\t` escape -- writing one would change the
/// identifier on read. Left in the value, `quick_xml` would write either as a
/// character reference.
///
/// The two FREE-TEXT attributes (`simlin:macro-invocation primary-doc`,
/// `simlin:loop-metadata description`) keep raw text in the datamodel; their
/// writers run [`encode_free_text_attribute`] first (which also escapes the
/// backslash itself, so the pair is a fixpoint) and their readers
/// [`decode_free_text_attribute`]. Identifier-carrying attributes need
/// neither: the stored form IS the escape.
///
/// Every attribute the writer emits goes through here so the rule cannot be
/// bypassed by a new call site that pushes onto `BytesStart` directly.
pub(crate) fn push_attribute(elem: &mut BytesStart<'_>, key: &str, value: &str) {
    if value.contains(['\n', '\r', '\t']) {
        let escaped = value.replace('\n', "\\n").replace(['\r', '\t'], " ");
        elem.push_attribute((key, escaped.as_str()));
    } else {
        elem.push_attribute((key, value));
    }
}

/// Encode a free-text attribute value (documentation, description) for
/// XMILE: the datamodel's raw text becomes the spec's identifier escapes,
/// `\` -> `\\` and newline -> `\n` (section 4.1: documentation "must use
/// XMILE identifier escape sequences ... \n for newline ... and,
/// necessarily, \\ for backslash"). Escaping the backslash is what makes
/// write -> read a fixpoint: without it a doc containing the two characters
/// `\n` (a Windows path, a regex, a mention of the escape itself) reads back
/// as a newline, and a re-save of THAT is stable, so the corruption is
/// silent. Pair with [`decode_free_text_attribute`]; apply ONLY to attributes
/// whose datamodel field holds raw text -- names are stored already escaped
/// and go through [`push_attribute`] verbatim.
pub(crate) fn encode_free_text_attribute(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

/// Decode a free-text attribute read from XMILE back to the datamodel's raw
/// form: the inverse of [`encode_free_text_attribute`], one left-to-right
/// pass so `\\n` is a backslash followed by `n`, never a newline. A
/// backslash before any other character is kept verbatim (lenient: the spec
/// forbids it, and dropping it would lose text).
pub(crate) fn decode_free_text_attribute(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('\\') => {
                chars.next();
                out.push('\\');
            }
            Some('n') => {
                chars.next();
                out.push('\n');
            }
            _ => out.push('\\'),
        }
    }
    out
}

pub(crate) fn write_tag_start_with_attrs(
    writer: &mut Writer<XmlWriter>,
    tag_name: &str,
    attrs: &[(&str, &str)],
) -> Result<()> {
    let mut elem = BytesStart::new(tag_name);
    for (key, value) in attrs.iter() {
        push_attribute(&mut elem, key, value);
    }
    writer.write_event(Event::Start(elem)).map_err(xml_error)
}

pub(crate) fn write_tag_end(writer: &mut Writer<XmlWriter>, tag_name: &str) -> Result<()> {
    writer
        .write_event(Event::End(BytesEnd::new(tag_name)))
        .map_err(xml_error)
}

/// Emit a self-closing element (`<tag .../>`). Unlike
/// `write_tag_with_attrs(.., "", ..)` (which renders `<tag ..></tag>` under
/// the indenting writer), this produces the compact self-closing form the
/// XMILE `<uses_macros>` / `<simlin:additional-outputs>` extensions use.
pub(crate) fn write_tag_empty_with_attrs(
    writer: &mut Writer<XmlWriter>,
    tag_name: &str,
    attrs: &[(&str, &str)],
) -> Result<()> {
    let mut elem = BytesStart::new(tag_name);
    for (key, value) in attrs.iter() {
        push_attribute(&mut elem, key, value);
    }
    writer.write_event(Event::Empty(elem)).map_err(xml_error)
}

pub(crate) fn write_tag_text(writer: &mut Writer<XmlWriter>, content: &str) -> Result<()> {
    writer
        .write_event(Event::Text(BytesText::new(content)))
        .map_err(xml_error)
}

pub(crate) fn write_tag(
    writer: &mut Writer<XmlWriter>,
    tag_name: &str,
    content: &str,
) -> Result<()> {
    write_tag_with_attrs(writer, tag_name, content, &[])
}

pub(crate) fn write_tag_with_attrs(
    writer: &mut Writer<XmlWriter>,
    tag_name: &str,
    content: &str,
    attrs: &[(&str, &str)],
) -> Result<()> {
    write_tag_start_with_attrs(writer, tag_name, attrs)?;

    write_tag_text(writer, content)?;

    write_tag_end(writer, tag_name)
}

impl ToXml<XmlWriter> for Header {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        // header tag
        write_tag_start(writer, "header")?;

        // name tag
        if let Some(ref name) = self.name {
            write_tag(writer, "name", name)?;
        }

        // vendor
        write_tag(writer, "vendor", self.vendor.as_str())?;

        // product
        {
            let mut attrs = Vec::with_capacity(2);
            if let Some(ref version) = self.product.version {
                attrs.push(("version", version.as_str()));
            }
            if let Some(ref language) = self.product.language {
                attrs.push(("lang", language.as_str()));
            }
            let name: &str = self.product.name.as_deref().unwrap_or("Simlin");
            write_tag_with_attrs(writer, "product", name, &attrs)?;
        }

        // options / features. The writer emits <uses_macros> (when the
        // project contains a macro; its attributes are deterministic fixed
        // "false" since Simlin supports neither recursive macros nor option
        // filters), plus <uses_conveyor> / <uses_queue> re-derived from the
        // per-stock compat markers and <uses_arrays> / <uses_submodels> from the
        // variables and the models, keeping the byte-stable round-trip
        // stable.
        if let Some(Options {
            features: Some(ref features),
            ..
        }) = self.options
            && !features.is_empty()
        {
            write_tag_start(writer, "options")?;
            for feature in features.iter() {
                feature.write_xml(writer)?;
            }
            write_tag_end(writer, "options")?;
        }

        write_tag_end(writer, "header")
    }
}

impl ToXml<XmlWriter> for Feature {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        match self {
            Feature::UsesMacros {
                recursive_macros,
                option_filters,
            } => {
                let recursive = if recursive_macros.unwrap_or(false) {
                    "true"
                } else {
                    "false"
                };
                let opt_filters = if option_filters.unwrap_or(false) {
                    "true"
                } else {
                    "false"
                };
                let attrs = &[
                    ("recursive_macros", recursive),
                    ("option_filters", opt_filters),
                ];
                write_tag_empty_with_attrs(writer, "uses_macros", attrs)
            }
            Feature::UsesConveyor { arrest, leak } => {
                // The attributes are advisory sub-feature declarations
                // (docs/design/conveyors.md): announce each only when a
                // conveyor actually uses it; a plain conveyor emits a bare
                // <uses_conveyor/>, mirroring the <uses_queue/> rule below.
                let mut attrs: Vec<(&str, &str)> = vec![];
                if arrest.unwrap_or(false) {
                    attrs.push(("arrest", "true"));
                }
                if leak.unwrap_or(false) {
                    attrs.push(("leak", "true"));
                }
                write_tag_empty_with_attrs(writer, "uses_conveyor", &attrs)
            }
            Feature::UsesQueue { overflow } => {
                // Announce overflow="true" only when a queue outflow is an
                // overflow; a plain queue emits a bare <uses_queue/>
                // (docs/design/queues.md).
                let mut attrs: Vec<(&str, &str)> = vec![];
                if overflow.unwrap_or(false) {
                    attrs.push(("overflow", "true"));
                }
                write_tag_empty_with_attrs(writer, "uses_queue", &attrs)
            }
            Feature::UsesArrays {
                maximum_dimensions, ..
            } => {
                let most = maximum_dimensions.unwrap_or(1).to_string();
                let attrs = &[("maximum_dimensions", most.as_str())];
                write_tag_empty_with_attrs(writer, "uses_arrays", attrs)
            }
            Feature::UsesSubmodels => write_tag_empty_with_attrs(writer, "uses_submodels", &[]),
            // The other features (including tolerated-and-dropped
            // `Feature::Unknown` options, GH #888) are not emitted by the
            // writer today; the round-trip never produces them because the
            // header is re-canonicalized from the model contents. Emit
            // nothing rather than panic.
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Caption {}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Includes {}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Image {
    #[serde(default)]
    pub resource: String, // "JPG, GIF, TIF, or PNG" path, URL, or image embedded in base64 data URI
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Product {
    #[serde(rename = "$value")]
    pub name: Option<String>,
    #[serde(rename = "lang")]
    pub language: Option<String>,
    pub version: Option<String>,
}

/// One `<options>` child element (XMILE §2.2.1). Deserialization is manual
/// (below) so that (a) the spelling variants the spec itself uses -- the
/// sample block's plural `<uses_conveyors/>`, plus `uses_array`/
/// `uses_annotations` in the spec text -- map onto the canonical variants,
/// and (b) an unrecognized option element parses to [`Feature::Unknown`]
/// instead of hard-failing the whole file (GH #888). The attributes live in
/// the `FeatureAttrs` helper structs next to the `Deserialize` impl; the
/// `Serialize` derive here is unused for output (the writer is the manual
/// `ToXml` impl above, which re-derives the header from the per-stock
/// markers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    UsesArrays {
        maximum_dimensions: Option<i64>,
        invalid_index_value: Option<String>, // e.g. "NaN" or "0"; string for Eq + Hash},
    },
    UsesMacros {
        recursive_macros: Option<bool>,
        option_filters: Option<bool>,
    },
    UsesConveyor {
        arrest: Option<bool>,
        leak: Option<bool>,
    },
    UsesQueue {
        overflow: Option<bool>,
    },
    UsesSubmodels,
    UsesEventPosters {
        messages: Option<bool>,
    },
    HasModelView,
    UsesOutputs {
        numeric_display: Option<bool>,
        lamp: Option<bool>,
        gauge: Option<bool>,
    },
    UsesInputs {
        numeric_input: Option<bool>,
        list: Option<bool>,
        graphical_input: Option<bool>,
    },
    UsesAnnotation,
    /// An option element we don't recognize (vendor extension or a future
    /// spec revision). Options are declarative capability hints -- the
    /// authoritative data is the per-stock/per-flow blocks -- so the element
    /// is tolerated and dropped: the writer never re-emits it (the header is
    /// re-canonicalized from the model contents), and the reader has no
    /// warnings channel to report it through, so the drop is silent by
    /// design.
    Unknown,
}

/// Attribute-carrying payloads for the [`Feature`] variants. Each field uses
/// the `@` rename because the XMILE spec (§2.2.1) defines these as XML
/// *attributes* (the spec's own sample block writes
/// `<uses_arrays maximum_dimensions="2"/>`); without the `@`, quick-xml's
/// serde support would look for child elements and silently parse every
/// attribute as `None`.
mod feature_attrs {
    use serde::Deserialize;

    #[derive(Deserialize)]
    pub(super) struct UsesArrays {
        #[serde(rename = "@maximum_dimensions")]
        pub(super) maximum_dimensions: Option<i64>,
        #[serde(rename = "@invalid_index_value")]
        pub(super) invalid_index_value: Option<String>,
    }

    #[derive(Deserialize)]
    pub(super) struct UsesMacros {
        #[serde(rename = "@recursive_macros")]
        pub(super) recursive_macros: Option<bool>,
        #[serde(rename = "@option_filters")]
        pub(super) option_filters: Option<bool>,
    }

    #[derive(Deserialize)]
    pub(super) struct UsesConveyor {
        #[serde(rename = "@arrest")]
        pub(super) arrest: Option<bool>,
        #[serde(rename = "@leak")]
        pub(super) leak: Option<bool>,
    }

    #[derive(Deserialize)]
    pub(super) struct UsesQueue {
        #[serde(rename = "@overflow")]
        pub(super) overflow: Option<bool>,
    }

    #[derive(Deserialize)]
    pub(super) struct UsesEventPosters {
        #[serde(rename = "@messages")]
        pub(super) messages: Option<bool>,
    }

    #[derive(Deserialize)]
    pub(super) struct UsesOutputs {
        #[serde(rename = "@numeric_display")]
        pub(super) numeric_display: Option<bool>,
        #[serde(rename = "@lamp")]
        pub(super) lamp: Option<bool>,
        #[serde(rename = "@gauge")]
        pub(super) gauge: Option<bool>,
    }

    #[derive(Deserialize)]
    pub(super) struct UsesInputs {
        #[serde(rename = "@numeric_input")]
        pub(super) numeric_input: Option<bool>,
        #[serde(rename = "@list")]
        pub(super) list: Option<bool>,
        #[serde(rename = "@graphical_input")]
        pub(super) graphical_input: Option<bool>,
    }
}

impl<'de> Deserialize<'de> for Feature {
    /// Tolerant `<options>`-child deserialization (GH #888). Known element
    /// names (including the spec's own alternate spellings) dispatch to the
    /// derived `feature_attrs` helpers via `newtype_variant`, which
    /// quick-xml deserializes from the element itself (attributes
    /// included); anything else is consumed wholesale (attributes, children
    /// and all) and mapped to [`Feature::Unknown`], so an unrecognized
    /// advisory option can never reject the file.
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // The canonical spellings, for serde's "unknown variant" error
        // message only -- unknown names never error, they map to `Unknown`.
        const VARIANTS: &[&str] = &[
            "uses_arrays",
            "uses_macros",
            "uses_conveyor",
            "uses_queue",
            "uses_submodels",
            "uses_event_posters",
            "has_model_view",
            "uses_outputs",
            "uses_inputs",
            "uses_annotation",
        ];

        struct FeatureVisitor;

        impl<'de> Visitor<'de> for FeatureVisitor {
            type Value = Feature;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("an XMILE <options> feature element")
            }

            fn visit_enum<A>(self, data: A) -> std::result::Result<Self::Value, A::Error>
            where
                A: serde::de::EnumAccess<'de>,
            {
                use serde::de::VariantAccess;

                let (name, variant) = data.variant::<String>()?;
                let feature = match name.as_str() {
                    // §9 conformance text says `<uses_array>`; §2.2.1 says
                    // `<uses_arrays>`. Accept both.
                    "uses_arrays" | "uses_array" => {
                        let attrs: feature_attrs::UsesArrays = variant.newtype_variant()?;
                        Feature::UsesArrays {
                            maximum_dimensions: attrs.maximum_dimensions,
                            invalid_index_value: attrs.invalid_index_value,
                        }
                    }
                    "uses_macros" => {
                        let attrs: feature_attrs::UsesMacros = variant.newtype_variant()?;
                        Feature::UsesMacros {
                            recursive_macros: attrs.recursive_macros,
                            option_filters: attrs.option_filters,
                        }
                    }
                    // The spec's §2.2.1 sample block spells this plural
                    // (`<uses_conveyors leak="true"/>`); conveyors.md
                    // promises we accept both spellings.
                    "uses_conveyor" | "uses_conveyors" => {
                        let attrs: feature_attrs::UsesConveyor = variant.newtype_variant()?;
                        Feature::UsesConveyor {
                            arrest: attrs.arrest,
                            leak: attrs.leak,
                        }
                    }
                    // Same singular/plural tolerance as the conveyor option.
                    "uses_queue" | "uses_queues" => {
                        let attrs: feature_attrs::UsesQueue = variant.newtype_variant()?;
                        Feature::UsesQueue {
                            overflow: attrs.overflow,
                        }
                    }
                    "uses_submodels" => {
                        variant.unit_variant()?;
                        Feature::UsesSubmodels
                    }
                    "uses_event_posters" => {
                        let attrs: feature_attrs::UsesEventPosters = variant.newtype_variant()?;
                        Feature::UsesEventPosters {
                            messages: attrs.messages,
                        }
                    }
                    "has_model_view" => {
                        variant.unit_variant()?;
                        Feature::HasModelView
                    }
                    "uses_outputs" => {
                        let attrs: feature_attrs::UsesOutputs = variant.newtype_variant()?;
                        Feature::UsesOutputs {
                            numeric_display: attrs.numeric_display,
                            lamp: attrs.lamp,
                            gauge: attrs.gauge,
                        }
                    }
                    "uses_inputs" => {
                        let attrs: feature_attrs::UsesInputs = variant.newtype_variant()?;
                        Feature::UsesInputs {
                            numeric_input: attrs.numeric_input,
                            list: attrs.list,
                            graphical_input: attrs.graphical_input,
                        }
                    }
                    // The spec text uses both spellings of this one, too.
                    "uses_annotation" | "uses_annotations" => {
                        variant.unit_variant()?;
                        Feature::UsesAnnotation
                    }
                    // Unrecognized advisory option: consume the whole
                    // element so the parse position stays consistent, and
                    // tolerate it (see `Feature::Unknown`).
                    _ => {
                        variant.newtype_variant::<serde::de::IgnoredAny>()?;
                        Feature::Unknown
                    }
                };
                Ok(feature)
            }
        }

        deserializer.deserialize_enum("Feature", VARIANTS, FeatureVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Options {
    // namespace is an XML ATTRIBUTE on <options> (XMILE 2.2.1, e.g.
    // <options namespace="std, isee">); without the @ rename it only matched
    // a child <namespace> element and silently parsed as None (GH #902).
    #[serde(rename = "@namespace")]
    pub namespace: Option<String>, // string of comma separated namespaces
    #[serde(rename = "$value")]
    pub features: Option<Vec<Feature>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct SimSpecs {
    pub start: f64,
    pub stop: f64,
    pub dt: Option<Dt>,
    #[serde(rename = "@save_interval")]
    pub save_step: Option<f64>,
    #[serde(rename = "@method")]
    pub method: Option<String>,
    #[serde(rename = "@time_units")]
    pub time_units: Option<String>,
}

impl ToXml<XmlWriter> for SimSpecs {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        let mut elem = BytesStart::new("sim_specs");
        if let Some(ref method) = self.method {
            push_attribute(&mut elem, "method", method);
        }
        if let Some(ref time_units) = self.time_units {
            push_attribute(&mut elem, "time_units", time_units);
        }
        if let Some(ref save_step) = self.save_step {
            let save_interval = format!("{save_step}");
            push_attribute(&mut elem, "isee:save_interval", &save_interval);
        }
        writer.write_event(Event::Start(elem)).map_err(xml_error)?;

        let start = format!("{}", self.start);
        write_tag(writer, "start", &start)?;

        let stop = format!("{}", self.stop);
        write_tag(writer, "stop", &stop)?;

        if let Some(ref dt) = self.dt {
            let value = format!("{}", dt.value);
            if dt.reciprocal.unwrap_or(false) {
                let attrs = &[("reciprocal", "true")];
                write_tag_with_attrs(writer, "dt", &value, attrs)?;
            } else {
                write_tag(writer, "dt", &value)?;
            }
        }

        write_tag_end(writer, "sim_specs")
    }
}

/// The integration method a `method` attribute asks for: the first it names
/// that Simlin has, whatever its case. The attribute is a list, a method the
/// product may lack followed by its fallbacks: "'gear, rk4'. This means that
/// Gear should be used if the product supports it. Otherwise, use rk4" (XMILE
/// 1.0 section 3.4.1). None when Simlin has none of them.
fn sim_method_from_attribute(value: &str) -> Option<datamodel::SimMethod> {
    value.split(',').find_map(datamodel::SimMethod::named)
}

impl From<SimSpecs> for datamodel::SimSpecs {
    fn from(sim_specs: SimSpecs) -> Self {
        datamodel::SimSpecs {
            start: sim_specs.start,
            stop: sim_specs.stop,
            dt: sim_specs.dt.map(datamodel::Dt::from).unwrap_or_default(),
            save_step: sim_specs.save_step.map(datamodel::Dt::Dt),
            // A file that names no method Simlin has runs by the default, and
            // is reported (`unread`).
            sim_method: sim_specs
                .method
                .as_deref()
                .and_then(sim_method_from_attribute)
                .unwrap_or_default(),
            time_units: sim_specs.time_units,
        }
    }
}

impl From<datamodel::SimSpecs> for SimSpecs {
    fn from(sim_specs: datamodel::SimSpecs) -> Self {
        SimSpecs {
            start: sim_specs.start,
            stop: sim_specs.stop,
            dt: Some(Dt::from(sim_specs.dt)),
            save_step: match sim_specs.save_step {
                None => None,
                Some(dt) => match dt {
                    datamodel::Dt::Dt(value) => Some(value),
                    datamodel::Dt::Reciprocal(value) => Some(1.0 / value),
                },
            },
            method: Some(match sim_specs.sim_method {
                datamodel::SimMethod::Euler => "euler".to_string(),
                datamodel::SimMethod::RungeKutta2 => "rk2".to_string(),
                datamodel::SimMethod::RungeKutta4 => "rk4".to_string(),
            }),
            time_units: sim_specs.time_units,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Dt {
    #[serde(rename = "$value")]
    pub value: f64,
    #[serde(rename = "@reciprocal")]
    pub reciprocal: Option<bool>,
}

impl From<Dt> for datamodel::Dt {
    fn from(dt: Dt) -> Self {
        if dt.reciprocal.unwrap_or(false) {
            datamodel::Dt::Reciprocal(dt.value)
        } else {
            datamodel::Dt::Dt(dt.value)
        }
    }
}

impl From<datamodel::Dt> for Dt {
    fn from(dt: datamodel::Dt) -> Self {
        match dt {
            datamodel::Dt::Dt(value) => Dt {
                value,
                reciprocal: None,
            },
            datamodel::Dt::Reciprocal(value) => Dt {
                value,
                reciprocal: Some(true),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Behavior {
    // TODO
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Style {
    // TODO
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Units {
    pub unit: Option<Vec<Unit>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Unit {
    #[serde(rename = "@name")]
    pub name: String,
    pub eqn: Option<String>,
    pub alias: Option<Vec<String>>,
    pub disabled: Option<bool>,
}

impl ToXml<XmlWriter> for Unit {
    fn write_xml(&self, writer: &mut Writer<XmlWriter>) -> Result<()> {
        let mut attrs = vec![("name", self.name.as_str())];
        if matches!(self.disabled, Some(true)) {
            attrs.push(("disabled", "true"));
        }
        write_tag_start_with_attrs(writer, "unit", &attrs)?;

        if let Some(ref eqn) = self.eqn {
            write_tag(writer, "eqn", eqn)?;
        }

        if let Some(ref aliases) = self.alias {
            for alias in aliases.iter() {
                write_tag(writer, "alias", alias)?;
            }
        }

        write_tag_end(writer, "unit")
    }
}

impl From<datamodel::Unit> for Unit {
    fn from(unit: datamodel::Unit) -> Self {
        Unit {
            name: unit.name,
            eqn: unit.equation,
            disabled: if unit.disabled { Some(true) } else { None },
            alias: if unit.aliases.is_empty() {
                None
            } else {
                Some(unit.aliases)
            },
        }
    }
}

impl From<Unit> for datamodel::Unit {
    fn from(unit: Unit) -> Self {
        datamodel::Unit {
            name: unit.name,
            equation: unit.eqn.filter(|eqn| !eqn.is_empty()),
            disabled: matches!(unit.disabled, Some(true)),
            aliases: unit.alias.unwrap_or_default(),
        }
    }
}

#[test]
fn test_unit_roundtrip() {
    let cases: &[_] = &[
        datamodel::Unit {
            name: "people".to_string(),
            equation: None,
            disabled: false,
            aliases: vec!["peoples".to_owned(), "person".to_owned()],
        },
        datamodel::Unit {
            name: "cows".to_string(),
            equation: Some("1/people".to_owned()),
            disabled: true,
            aliases: vec![],
        },
    ];
    for expected in cases {
        let expected = expected.clone();
        let actual = datamodel::Unit::from(Unit::from(expected.clone()));
        assert_eq!(expected, actual);
    }
}

#[test]
fn test_sim_specs_parsing() {
    let input = "<sim_specs method=\"euler\" time_units=\"Time\" isee:save_interval=\"1\">
		<start>0</start>
		<stop>100</stop>
		<dt>0.03125</dt>
	</sim_specs>";

    let expected = SimSpecs {
        start: 0.0,
        stop: 100.0,
        dt: Some(Dt {
            value: 0.03125,
            reciprocal: None,
        }),
        save_step: Some(1.0),
        method: Some("euler".to_string()),
        time_units: Some("Time".to_string()),
    };

    use quick_xml::de;
    let actual: SimSpecs = de::from_reader(input.as_bytes()).unwrap();
    assert_eq!(expected, actual);

    let roundtripped = SimSpecs::from(datamodel::SimSpecs::from(actual.clone()));
    assert_eq!(roundtripped, actual);
}

pub fn project_to_xmile(project: &datamodel::Project) -> Result<String> {
    let mut named = crate::written_names::named_as_in_equations(project);
    crate::written_names::quote_elements_with_commas(&mut named);
    crate::written_names::write_out_save_step(&mut named);
    let file: File = named.into();

    let mut writer = Writer::new_with_indent(Cursor::new(Vec::new()), b' ', 4);

    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))
        .unwrap();
    file.write_xml(&mut writer)?;

    let result = writer.into_inner().into_inner();

    use simlin_base::common::{Error, ErrorCode, ErrorKind};
    String::from_utf8(result).map_err(|_err| {
        Error::new(
            ErrorKind::Import,
            ErrorCode::XmlDeserialization,
            Some("problem converting to UTF-8".to_owned()),
        )
    })
}

pub fn project_from_reader(reader: &mut dyn BufRead) -> Result<datamodel::Project> {
    let mut xml = Vec::new();
    if let Err(err) = reader.read_to_end(&mut xml) {
        return import_err!(XmlDeserialization, err.to_string());
    }
    project_from_xml(&xml)
}

fn project_from_xml(xml: &[u8]) -> Result<datamodel::Project> {
    let file: File = match quick_xml::de::from_reader(xml) {
        Ok(file) => file,
        Err(err) => {
            return import_err!(XmlDeserialization, err.to_string());
        }
    };

    let mut project = convert_file_to_project(file)?;
    variables::name_other_options(&mut project, xml);
    Ok(project)
}

/// [`project_from_reader`], also returning what the file holds that the
/// project does not keep ([`crate::ImportWarning`]).
///
/// The project is read exactly as [`project_from_reader`] reads it. The report
/// is a pass of its own over the same bytes (`unread`), so nothing it looks at
/// can change the project or fail the open.
pub fn project_from_reader_with_warnings(
    reader: &mut dyn BufRead,
) -> Result<(datamodel::Project, Vec<crate::ImportWarning>)> {
    let mut xml = Vec::new();
    if let Err(err) = reader.read_to_end(&mut xml) {
        return import_err!(XmlDeserialization, err.to_string());
    }
    let project = project_from_xml(&xml)?;
    Ok((project, unread::unread_content(&xml)))
}

/// Convert a parsed XMILE `File` into a `datamodel::Project`.
///
/// Fallible because a file with no model is refused, and because a `<macro>`
/// with a non-empty per-macro `<sim_specs>` is the documented unsupported
/// limitation (a macro running with its own dt/stop time) and is rejected
/// here with a clear error.
pub fn convert_file_to_project(mut file: File) -> Result<datamodel::Project> {
    // Move the macros out *before* the `File -> Project` conversion: that
    // `From` impl consumes `file` by value but never reads `file.macros`
    // (it populates `project.models` solely from `file.models`). Taking the
    // macros first lets us pass the rest of the `File` by move instead of
    // cloning the entire `File` -- which would deep-copy every non-macro
    // model on every XMILE import -- with byte-identical behavior.
    let macros = std::mem::take(&mut file.macros);
    let mut project = datamodel::Project::from(file);

    // A macro is a top-level `<macro>` element, a sibling of `<model>`. The
    // bridge between `file.macros` and the macro-marked entries of
    // `project.models` lives here at the File <-> Project level (the macro
    // *body* reuses the per-`Model` `xmile::Variables` conversion).
    for mac in macros {
        project.models.push(macro_to_datamodel(mac)?);
    }

    // Every part of a file may be left out, so any XML reads as a file of
    // nothing: an SVG drawing would open as a project with no model in it.
    if project.models.is_empty() {
        return import_err!(
            XmlDeserialization,
            "the file holds no <model>, so it is not an XMILE model".to_string()
        );
    }

    Ok(project)
}

/// Canonicalize a macro-body variable's structural idents (its own ident and,
/// for a stock, its `inflows`/`outflows` name lists) to the engine ident
/// form. This makes the body's stored idents byte-identical to the canonical
/// `MacroSpec` names and to `Model::new_macro`'s parameter-port matching,
/// mirroring the MDL path where body variables are produced in
/// `variable_ident` form.
fn canonicalize_body_variable_idents(var: datamodel::Variable) -> datamodel::Variable {
    let mut var = var;
    let canon = canonicalize(var.get_ident()).into_owned();
    var.set_ident(canon);
    if let datamodel::Variable::Stock(stock) = &mut var {
        for f in stock.inflows.iter_mut() {
            *f = canonicalize(f).into_owned();
        }
        for f in stock.outflows.iter_mut() {
            *f = canonicalize(f).into_owned();
        }
    }
    var
}

/// Convert one `xmile::Macro` into a macro-marked `datamodel::Model`.
///
/// The XMILE reader's job is only to build the inputs; the shared
/// `Model::new_macro` helper (used identically by the MDL converter)
/// synthesizes the formal-parameter port variables and attaches the
/// `MacroSpec`. Port synthesis is deliberately *not* re-implemented here.
fn macro_to_datamodel(mac: Macro) -> Result<datamodel::Model> {
    // Per-macro `<sim_specs>` (a macro running with its own dt/stop time) is
    // the documented unsupported limitation. The field is parsed for
    // round-trip completeness, but a present value is rejected.
    if mac.sim_specs.is_some() {
        use simlin_base::common::{Error, ErrorCode, ErrorKind};
        return Err(Error::new(
            ErrorKind::Import,
            ErrorCode::BadSimSpecs,
            Some(format!(
                "macro `{}` has a per-macro <sim_specs>; a macro running with \
                 its own dt/stop time is not supported",
                mac.name
            )),
        ));
    }

    let macro_name = canonicalize(&mac.name).into_owned();

    // Body: prefer an explicit <variables> body (§4.8.2); otherwise
    // (expression-form, §4.8.1) normalize the <eqn> into a macro-named body
    // variable -- the AC1.3 "expression-form <eqn> is normalized into a
    // macro-named body variable" requirement.
    //
    // Body variable idents are canonicalized to the engine ident form so
    // they are byte-identical to `MacroSpec.primary_output`/`parameters` and
    // to `Model::new_macro`'s port-matching -- exactly the invariant the MDL
    // path holds (its body variables come out of the conversion pipeline in
    // `variable_ident` form). Equation-text references are canonicalized
    // uniformly later at compile-time parse, so canonicalizing the structural
    // idents here keeps the whole macro body internally consistent.
    let mut body_variables: Vec<datamodel::Variable> = match mac.variables {
        Some(Variables { variables: vars }) => vars
            .into_iter()
            .filter(|v| !matches!(v, Var::Unhandled))
            .map(datamodel::Variable::from)
            .map(canonicalize_body_variable_idents)
            .collect(),
        None => Vec::new(),
    };

    // If no body variable already defines the primary output (the canonical
    // macro name), normalize the <eqn> into one. For the xmutil shape where
    // <variables> is present and <eqn> is literally the macro name, a body
    // variable named after the macro already exists, so this is a no-op. For
    // the expression-form (no <variables>) the <eqn> is the body expression.
    let has_primary_body = body_variables
        .iter()
        .any(|v| canonicalize(v.get_ident()) == macro_name);
    if !has_primary_body {
        let eqn = mac.eqn.clone().ok_or_else(|| {
            use simlin_base::common::{Error, ErrorCode, ErrorKind};
            Error::new(
                ErrorKind::Import,
                ErrorCode::Generic,
                Some(format!(
                    "macro `{}` has neither a <variables> body nor an <eqn>",
                    mac.name
                )),
            )
        })?;
        body_variables.push(datamodel::Variable::Aux(datamodel::Aux {
            ident: macro_name.clone(),
            equation: datamodel::Equation::Scalar(eqn),
            documentation: mac.doc.clone().unwrap_or_default(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: datamodel::Compat::default(),
        }));
    }

    let parameters: Vec<String> = mac
        .parms
        .iter()
        .map(|p| canonicalize(&p.name).into_owned())
        .collect();

    let additional_outputs: Vec<String> = mac
        .additional_outputs
        .as_ref()
        .map(|ao| {
            ao.names
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(|s| canonicalize(s).into_owned())
                .collect()
        })
        .unwrap_or_default();

    // The shared port-synthesis + MacroSpec-construction step. Identical to
    // the MDL path -- only the way `body_variables` is produced differs.
    let mut model = datamodel::Model::new_macro(
        &macro_name,
        &parameters,
        &additional_outputs,
        body_variables,
    );

    // Sort variables by canonical identifier, mirroring the XMILE `<model>`
    // import path (`From<xmile::Model> for datamodel::Model`). Every other
    // XMILE-imported model is canonical-ident ordered, and the protobuf
    // serialization (`From<Model> for project_io::Model`) re-sorts every
    // model's variables by the same key for deterministic encoding -- so a
    // protobuf serialize -> deserialize round-trip is identity only for
    // projects already in that order. `Model::new_macro` appends the
    // synthesized parameter ports after the body variables, which is not
    // canonical order, so without this the macro model's protobuf round-trip
    // is lossy.
    model
        .variables
        .sort_by(|a, b| canonicalize(a.get_ident()).cmp(&canonicalize(b.get_ident())));

    Ok(model)
}

#[test]
fn test_xmile_roundtrips_except_equation() {
    use simlin_base::datamodel::{Aux, Compat, Dt, Equation, SimMethod, SimSpecs, Variable};
    use std::io::BufReader;

    let project = datamodel::Project {
        name: "test".to_string(),
        sim_specs: SimSpecs {
            start: 0.0,
            stop: 1.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        },
        dimensions: vec![],
        units: vec![],
        models: vec![datamodel::Model {
            name: "main".to_string(),
            sim_specs: None,
            variables: vec![Variable::Aux(Aux {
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
            })]
            .into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: None,
        }],
        source: Default::default(),
        ai_information: None,
    };
    let xml = project_to_xmile(&project).unwrap();
    let roundtripped = project_from_reader(&mut BufReader::new(xml.as_bytes())).unwrap();
    let var = &roundtripped.models[0].variables[0];
    if let Variable::Aux(aux) = var {
        match &aux.equation {
            Equation::Arrayed(dims, elements, default_eq, has_except_default) => {
                assert_eq!(dims, &["dim_a"]);
                assert_eq!(elements[0].0, "a1");
                assert_eq!(elements[0].1, "10");
                assert_eq!(default_eq.as_deref(), Some("default_eq"));
                assert!(
                    *has_except_default,
                    "has_except_default must survive XMILE round-trip"
                );
            }
            other => panic!("expected Arrayed equation, got {:?}", other),
        }
    } else {
        panic!("expected Aux variable");
    }
}

#[test]
fn test_xmile_roundtrips_indexed_subdimension_parent() {
    use simlin_base::datamodel::{DimensionElements, Dt, SimMethod, SimSpecs};
    use std::io::BufReader;

    let project = datamodel::Project {
        name: "test".to_string(),
        sim_specs: SimSpecs {
            start: 0.0,
            stop: 1.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        },
        dimensions: vec![
            datamodel::Dimension {
                name: "parent_dim".to_string(),
                elements: DimensionElements::Named(vec![
                    "p1".to_string(),
                    "p2".to_string(),
                    "p3".to_string(),
                ]),
                mappings: vec![],
                parent: None,
            },
            datamodel::Dimension {
                name: "child_dim".to_string(),
                elements: DimensionElements::Indexed(2),
                mappings: vec![],
                parent: Some("parent_dim".to_string()),
            },
        ],
        units: vec![],
        models: vec![datamodel::Model {
            name: "main".to_string(),
            sim_specs: None,
            variables: vec![].into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: None,
        }],
        source: Default::default(),
        ai_information: None,
    };
    let xml = project_to_xmile(&project).unwrap();
    let roundtripped = project_from_reader(&mut BufReader::new(xml.as_bytes())).unwrap();

    let child = roundtripped
        .dimensions
        .iter()
        .find(|d| d.name == "child_dim")
        .expect("child_dim must survive round-trip");
    assert_eq!(
        child.parent.as_deref(),
        Some("parent_dim"),
        "parent must survive XMILE round-trip"
    );
}

#[test]
fn test_xmile_roundtrips_element_level_dimension_mapping() {
    use simlin_base::datamodel::{DimensionElements, DimensionMapping, Dt, SimMethod, SimSpecs};
    use std::io::BufReader;

    let project = datamodel::Project {
        name: "test".to_string(),
        sim_specs: SimSpecs {
            start: 0.0,
            stop: 1.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        },
        dimensions: vec![datamodel::Dimension {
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
        units: vec![],
        models: vec![datamodel::Model {
            name: "main".to_string(),
            sim_specs: None,
            variables: vec![].into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: None,
        }],
        source: Default::default(),
        ai_information: None,
    };
    let xml = project_to_xmile(&project).unwrap();
    let roundtripped = project_from_reader(&mut BufReader::new(xml.as_bytes())).unwrap();
    let dim = &roundtripped.dimensions[0];
    assert_eq!(dim.name, "dim_a");
    assert_eq!(dim.mappings.len(), 1);
    assert_eq!(dim.mappings[0].target, "dim_b");
    assert_eq!(dim.mappings[0].element_map.len(), 2);
    assert_eq!(
        dim.mappings[0].element_map[0],
        ("a1".to_string(), "b2".to_string())
    );
    assert_eq!(
        dim.mappings[0].element_map[1],
        ("a2".to_string(), "b1".to_string())
    );
}

#[test]
fn test_xmile_roundtrips_multi_target_mappings() {
    use simlin_base::datamodel::{DimensionElements, DimensionMapping, Dt, SimMethod, SimSpecs};
    use std::io::BufReader;

    let project = datamodel::Project {
        name: "test".to_string(),
        sim_specs: SimSpecs {
            start: 0.0,
            stop: 1.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        },
        dimensions: vec![datamodel::Dimension {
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
        units: vec![],
        models: vec![datamodel::Model {
            name: "main".to_string(),
            sim_specs: None,
            variables: vec![].into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: None,
        }],
        source: Default::default(),
        ai_information: None,
    };
    let xml = project_to_xmile(&project).unwrap();
    let roundtripped = project_from_reader(&mut BufReader::new(xml.as_bytes())).unwrap();
    let dim = &roundtripped.dimensions[0];
    assert_eq!(dim.name, "dim_a");
    assert_eq!(dim.mappings.len(), 2);
    assert_eq!(dim.mappings[0].target, "dim_b");
    assert!(dim.mappings[0].element_map.is_empty());
    assert_eq!(dim.mappings[1].target, "dim_c");
    assert!(dim.mappings[1].element_map.is_empty());
}

#[test]
fn test_xmile_roundtrips_data_source() {
    use simlin_base::datamodel::{
        Aux, Compat, DataSource, DataSourceKind, Dt, Equation, SimMethod, SimSpecs, Variable,
    };
    use std::io::BufReader;

    let project = datamodel::Project {
        name: "test".to_string(),
        sim_specs: SimSpecs {
            start: 0.0,
            stop: 1.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        },
        dimensions: vec![],
        units: vec![],
        models: vec![datamodel::Model {
            name: "main".to_string(),
            sim_specs: None,
            variables: vec![Variable::Aux(Aux {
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
            })]
            .into(),
            views: vec![],
            loop_metadata: vec![],
            groups: vec![],
            macro_spec: None,
        }],
        source: Default::default(),
        ai_information: None,
    };
    let xml = project_to_xmile(&project).unwrap();
    let roundtripped = project_from_reader(&mut BufReader::new(xml.as_bytes())).unwrap();
    let var = &roundtripped.models[0].variables[0];
    if let Variable::Aux(aux) = var {
        let ds = aux
            .compat
            .data_source
            .as_ref()
            .expect("expected data_source");
        assert_eq!(ds.kind, DataSourceKind::Data);
        assert_eq!(ds.file, "test.xlsx");
        assert_eq!(ds.tab_or_delimiter, "Sheet1");
        assert_eq!(ds.row_or_col, "A");
        assert_eq!(ds.cell, "B2");
    } else {
        panic!("expected Aux variable");
    }
}

#[test]
fn test_xmile_roundtrips_loop_metadata() {
    use simlin_base::datamodel::{Dt, LoopMetadata, SimMethod, SimSpecs};
    use std::io::BufReader;

    let project = datamodel::Project {
        name: "test".to_string(),
        sim_specs: SimSpecs {
            start: 0.0,
            stop: 10.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        },
        dimensions: vec![],
        units: vec![],
        models: vec![datamodel::Model {
            name: "main".to_string(),
            sim_specs: None,
            variables: vec![].into(),
            views: vec![],
            loop_metadata: vec![
                LoopMetadata {
                    uids: vec![1, 2, 3],
                    deleted: false,
                    name: "growth loop".to_string(),
                    // Free text in an attribute: the raw newline is written
                    // as the XMILE escape and must decode back on read.
                    description: "a reinforcing loop\nspanning two lines".to_string(),
                },
                LoopMetadata {
                    uids: vec![4, 5],
                    deleted: true,
                    name: "decay loop".to_string(),
                    description: String::new(),
                },
            ],
            groups: vec![],
            macro_spec: None,
        }],
        source: Default::default(),
        ai_information: None,
    };

    let xml = project_to_xmile(&project).unwrap();
    assert!(
        xml.contains(r#"description="a reinforcing loop\nspanning two lines""#),
        "{xml}"
    );
    let roundtripped = project_from_reader(&mut BufReader::new(xml.as_bytes())).unwrap();

    assert_eq!(
        roundtripped.models[0].loop_metadata.len(),
        2,
        "loop_metadata must survive XMILE round-trip"
    );
    let lm0 = &roundtripped.models[0].loop_metadata[0];
    assert_eq!(lm0.uids, vec![1, 2, 3]);
    assert_eq!(lm0.name, "growth loop");
    assert_eq!(lm0.description, "a reinforcing loop\nspanning two lines");
    assert!(!lm0.deleted);

    let lm1 = &roundtripped.models[0].loop_metadata[1];
    assert_eq!(lm1.uids, vec![4, 5]);
    assert_eq!(lm1.name, "decay loop");
    assert!(lm1.deleted);
    assert!(lm1.description.is_empty());

    // The description is free text: a literal `\n` and a trailing backslash
    // survive (the backslash is escaped on write, spec 4.1), and the second
    // round trip is byte-stable.
    let mut project = project;
    project.models[0].loop_metadata[0].description =
        "literal \\n stays; path C:\\new; ends in \\".to_string();
    let xml = project_to_xmile(&project).unwrap();
    assert!(
        xml.contains(r#"description="literal \\n stays; path C:\\new; ends in \\""#),
        "{xml}"
    );
    let rt = project_from_reader(&mut BufReader::new(xml.as_bytes())).unwrap();
    assert_eq!(
        rt.models[0].loop_metadata[0].description,
        project.models[0].loop_metadata[0].description
    );
    assert_eq!(project_to_xmile(&rt).unwrap(), xml, "byte-stable");
}

/// The free-text escape pair over every arm of the decoder: `\\` and `\n`
/// are the two escapes, a backslash before anything else is kept, and
/// encode -> decode is the identity on arbitrary text.
#[test]
fn free_text_attribute_escapes_are_a_fixpoint() {
    let cases: &[(&str, &str)] = &[
        ("plain", "plain"),
        ("two\nlines", "two\\nlines"),
        ("literal \\n", "literal \\\\n"),
        ("C:\\new", "C:\\\\new"),
        ("ends in \\", "ends in \\\\"),
        ("\\\n", "\\\\\\n"),
        ("", ""),
    ];
    for (raw, encoded) in cases {
        assert_eq!(encode_free_text_attribute(raw), *encoded, "encode {raw:?}");
        assert_eq!(
            decode_free_text_attribute(encoded),
            *raw,
            "decode {encoded:?}"
        );
    }
    // Lenient decode: an escape the spec does not define is kept verbatim
    // rather than dropped (files from other tools; older simlin wrote
    // backslashes unescaped).
    assert_eq!(decode_free_text_attribute("\\t \\x \\"), "\\t \\x \\");
}

#[cfg(test)]
mod macro_tests {
    use super::*;
    use simlin_base::datamodel::{Equation, Variable};
    use std::io::BufReader;

    /// Find the (single) macro-marked model in a project, by macro name.
    fn macro_model<'a>(project: &'a datamodel::Project, name: &str) -> &'a datamodel::Model {
        project
            .models
            .iter()
            .find(|m| m.name == name && m.macro_spec.is_some())
            .unwrap_or_else(|| {
                panic!(
                    "expected a macro-marked model named {:?}; models: {:?}",
                    name,
                    project
                        .models
                        .iter()
                        .map(|m| (m.name.clone(), m.macro_spec.is_some()))
                        .collect::<Vec<_>>()
                )
            })
    }

    fn scalar_eq(var: &Variable) -> &str {
        match var.get_equation() {
            Some(Equation::Scalar(s)) => s.as_str(),
            other => panic!("expected Scalar equation, got {:?}", other),
        }
    }

    /// macros.AC1.3: an expression-form `<macro>` (no `<variables>`) imports
    /// as a macro-marked model whose `<eqn>` is normalized into a
    /// macro-named body variable, with synthesized parameter ports.
    #[test]
    fn expression_form_macro_imports_as_macro_marked_model() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
    <header><vendor>test</vendor><product>test</product><name>m</name></header>
    <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
    <model><variables>
        <aux name="result"><eqn>MYMACRO(2, 3)</eqn></aux>
    </variables></model>
    <macro name="MYMACRO">
        <parm>a</parm>
        <parm>b</parm>
        <eqn>a * b</eqn>
    </macro>
</xmile>"#;
        let project =
            project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("must import");

        let m = macro_model(&project, "mymacro");
        let spec = m.macro_spec.as_ref().expect("macro_spec: Some");
        assert_eq!(
            spec.parameters,
            vec!["a".to_string(), "b".to_string()],
            "MacroSpec.parameters must be the <parm> names in order"
        );
        assert_eq!(
            spec.primary_output, "mymacro",
            "primary_output must be the canonical macro name"
        );
        assert!(
            spec.additional_outputs.is_empty(),
            "single-output macro has no additional outputs"
        );

        // The <eqn> was normalized into a macro-named body variable.
        let body = m
            .variables
            .iter()
            .find(|v| v.get_ident() == "mymacro")
            .expect("a body variable named after the macro");
        assert_eq!(
            scalar_eq(body),
            "a * b",
            "the normalized <eqn> body equation"
        );

        // Synthesized parameter ports a/b with can_be_module_input == true.
        for p in ["a", "b"] {
            let port = m
                .variables
                .iter()
                .find(|v| v.get_ident() == p)
                .unwrap_or_else(|| panic!("synthesized port {:?} must exist", p));
            assert!(
                port.can_be_module_input(),
                "synthesized port {:?} must have can_be_module_input == true",
                p
            );
        }
    }

    /// macros.AC1.3: a `<macro>` with a `<variables>` body imports with the
    /// `<variables>` as the body and the `<eqn>`-named variable as
    /// `primary_output`.
    #[test]
    fn variables_body_macro_imports_with_body_and_primary_output() {
        // Mirrors the xmutil-emitted shape: <eqn> holds the macro name and
        // <variables> carries the real body equation.
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
    <header><vendor>test</vendor><product>test</product><name>m</name></header>
    <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
    <model><variables>
        <aux name="result"><eqn>EXPRESSION_MACRO(2, 3)</eqn></aux>
    </variables></model>
    <macro name="EXPRESSION MACRO">
        <eqn>EXPRESSION MACRO</eqn>
        <parm>input</parm>
        <parm>parameter</parm>
        <variables>
            <aux name="EXPRESSION MACRO">
                <doc>tests basic macro</doc>
                <eqn>input*parameter</eqn>
                <units>input</units>
            </aux>
        </variables>
    </macro>
</xmile>"#;
        let project =
            project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("must import");

        let m = macro_model(&project, "expression_macro");
        let spec = m.macro_spec.as_ref().expect("macro_spec: Some");
        assert_eq!(
            spec.parameters,
            vec!["input".to_string(), "parameter".to_string()]
        );
        assert_eq!(
            spec.primary_output, "expression_macro",
            "primary_output is the canonical macro name (matches the <eqn>)"
        );

        // The <variables> body equation survives (the macro-named body var).
        let body = m
            .variables
            .iter()
            .find(|v| v.get_ident() == "expression_macro")
            .expect("the <variables> body var");
        assert_eq!(scalar_eq(body), "input*parameter");

        // Synthesized ports input/parameter.
        for p in ["input", "parameter"] {
            let port = m
                .variables
                .iter()
                .find(|v| v.get_ident() == p)
                .unwrap_or_else(|| panic!("port {:?} must exist", p));
            assert!(port.can_be_module_input());
        }
    }

    /// A `<macro>` import must produce a macro-marked model whose variables
    /// are ordered by canonical ident -- the same invariant the XMILE
    /// `<model>` import path establishes (`From<xmile::Model> for
    /// datamodel::Model`). The protobuf serialization
    /// (`From<Model> for project_io::Model`) sorts every model's variables by
    /// canonical ident for deterministic encoding, so a protobuf
    /// serialize -> deserialize round-trip is identity *only* for projects
    /// already in that order. `Model::new_macro` appends the synthesized
    /// parameter ports after the body variables, which is not canonical
    /// order (here the body var `intermediate` would sit before the ports
    /// `input`/`parameter` while canonical order interleaves them), so
    /// without the reader sorting the macro model its protobuf round-trip is
    /// lossy, and simlin-tests, which holds every fixture to surviving one, says
    /// so of every macro fixture.
    #[test]
    fn macro_import_variables_are_canonical_ident_ordered() {
        // The macro_multi_expression fixture shape: a helper body var plus a
        // primary-output body var, two formal-parameter ports synthesized.
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
    <header><vendor>test</vendor><product>test</product><name>m</name></header>
    <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
    <model><variables>
        <aux name="result"><eqn>EXPRESSION_MACRO(2, 3)</eqn></aux>
    </variables></model>
    <macro name="EXPRESSION MACRO">
        <eqn>EXPRESSION MACRO</eqn>
        <parm>input</parm>
        <parm>parameter</parm>
        <variables>
            <aux name="EXPRESSION MACRO"><eqn>input*intermediate</eqn></aux>
            <aux name="intermediate"><eqn>parameter*3</eqn></aux>
        </variables>
    </macro>
</xmile>"#;
        let project =
            project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("must import");

        let m = macro_model(&project, "expression_macro");
        let idents: Vec<String> = m
            .variables
            .iter()
            .map(|v| simlin_base::canonicalize(v.get_ident()).into_owned())
            .collect();
        let mut sorted = idents.clone();
        sorted.sort();
        assert_eq!(
            idents, sorted,
            "macro-marked model variables must be ordered by canonical \
             ident (the invariant the protobuf serialization sort assumes); \
             got {:?}",
            idents
        );
    }

    /// A `<macro>` with a non-empty `<sim_specs>` is the documented
    /// unsupported limitation: conversion returns a clear error.
    #[test]
    fn macro_with_sim_specs_is_a_documented_limitation_error() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
    <header><vendor>test</vendor><product>test</product><name>m</name></header>
    <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
    <model><variables>
        <aux name="result"><eqn>MYMACRO(2)</eqn></aux>
    </variables></model>
    <macro name="MYMACRO">
        <parm>a</parm>
        <sim_specs><start>0</start><stop>5</stop><dt>0.5</dt></sim_specs>
        <variables>
            <aux name="MYMACRO"><eqn>a * 2</eqn></aux>
        </variables>
    </macro>
</xmile>"#;
        let err = project_from_reader(&mut BufReader::new(xml.as_bytes()))
            .expect_err("per-macro <sim_specs> must be rejected");
        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("sim_specs") || msg.contains("sim specs"),
            "the error must mention sim_specs; got: {:?}",
            err.to_string()
        );
    }

    use simlin_base::datamodel::{Aux, Compat, Dt, Model, SimMethod, SimSpecs};

    fn base_sim_specs() -> SimSpecs {
        SimSpecs {
            start: 0.0,
            stop: 1.0,
            dt: Dt::Dt(1.0),
            save_step: None,
            sim_method: SimMethod::Euler,
            time_units: None,
        }
    }

    fn aux(ident: &str, eqn: &str) -> Variable {
        Variable::Aux(Aux {
            ident: ident.to_string(),
            equation: Equation::Scalar(eqn.to_string()),
            documentation: String::new(),
            units: None,
            gf: None,
            ai_state: None,
            uid: None,
            compat: Compat::default(),
        })
    }

    /// A project with one ordinary model invoking a single-output macro
    /// `mymacro(a, b) = a * b`. The macro-marked model is built via the
    /// shared `Model::new_macro` so the port synthesis matches the reader.
    fn single_output_macro_project() -> datamodel::Project {
        let macro_model = Model::new_macro(
            "mymacro",
            &["a".to_string(), "b".to_string()],
            &[],
            vec![aux("mymacro", "a * b")],
        );
        datamodel::Project {
            name: "test".to_string(),
            sim_specs: base_sim_specs(),
            dimensions: vec![],
            units: vec![],
            models: vec![
                datamodel::Model {
                    name: "main".to_string(),
                    sim_specs: None,
                    variables: vec![aux("result", "mymacro(2, 3)")].into(),
                    views: vec![],
                    loop_metadata: vec![],
                    groups: vec![],
                    macro_spec: None,
                },
                macro_model,
            ],
            source: Default::default(),
            ai_information: None,
        }
    }

    /// macros.AC4.2: a single-output macro-marked model serializes to a
    /// `<macro name>` element with its `<parm>`s and body, and the
    /// `<uses_macros recursive_macros="false" option_filters="false"/>`
    /// header option is emitted.
    #[test]
    fn single_output_macro_writes_macro_element_and_uses_macros_option() {
        let project = single_output_macro_project();
        let xml = project_to_xmile(&project).expect("must serialize");

        assert!(
            xml.contains(r#"<macro name="mymacro">"#),
            "expected a <macro name=\"mymacro\"> element; got:\n{}",
            xml
        );
        assert!(
            xml.contains("<parm>a</parm>"),
            "expected <parm>a</parm>; got:\n{}",
            xml
        );
        assert!(
            xml.contains("<parm>b</parm>"),
            "expected <parm>b</parm>; got:\n{}",
            xml
        );
        // <eqn> holds the primary output name (the xmutil shape).
        assert!(
            xml.contains("<eqn>mymacro</eqn>"),
            "expected <eqn>mymacro</eqn> (the primary-output name); got:\n{}",
            xml
        );
        // The body equation survives in <variables>.
        assert!(
            xml.contains("<eqn>a * b</eqn>"),
            "expected the body equation <eqn>a * b</eqn>; got:\n{}",
            xml
        );
        assert!(
            xml.contains(r#"<uses_macros recursive_macros="false" option_filters="false"/>"#),
            "expected the <uses_macros> header option; got:\n{}",
            xml
        );
    }

    /// macros.AC4.5: a single-output-only macro project exports as
    /// standards-clean XMILE with no `simlin:` macro-extension element.
    #[test]
    fn single_output_macro_emits_no_simlin_macro_extension() {
        let project = single_output_macro_project();
        let xml = project_to_xmile(&project).expect("must serialize");

        assert!(
            !xml.contains("simlin:additional-outputs"),
            "single-output macro must NOT emit the simlin:additional-outputs \
             extension; got:\n{}",
            xml
        );
        assert!(
            !xml.contains("simlin:macro-invocation"),
            "single-output macro must NOT emit the simlin:macro-invocation \
             extension; got:\n{}",
            xml
        );
    }

    /// macros.AC4.2: `to_xmile` -> `open_xmile` preserves the macro-marked
    /// model with the same `MacroSpec` and body.
    #[test]
    fn single_output_macro_to_xmile_open_xmile_round_trips() {
        let project = single_output_macro_project();
        let xml = project_to_xmile(&project).expect("must serialize");
        let roundtripped =
            project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("must re-import");

        let m = macro_model(&roundtripped, "mymacro");
        let spec = m.macro_spec.as_ref().expect("macro_spec survives");
        assert_eq!(spec.parameters, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(spec.primary_output, "mymacro");
        assert!(spec.additional_outputs.is_empty());

        let body = m
            .variables
            .iter()
            .find(|v| v.get_ident() == "mymacro")
            .expect("body var survives");
        assert_eq!(scalar_eq(body), "a * b");

        // The ordinary model and its invocation are unchanged.
        let main = roundtripped
            .models
            .iter()
            .find(|m| m.name == "main")
            .expect("main model survives");
        assert!(main.macro_spec.is_none());
        let result = main
            .variables
            .iter()
            .find(|v| v.get_ident() == "result")
            .expect("result var survives");
        assert_eq!(scalar_eq(result), "mymacro(2, 3)");

        // A second serialization is byte-identical (byte-stable round-trip).
        let xml2 = project_to_xmile(&roundtripped).expect("must re-serialize");
        assert_eq!(
            xml, xml2,
            "single-output macro round-trip must be byte-stable"
        );
    }

    use simlin_base::datamodel::{Module, ModuleReference};

    /// A project with a multi-output macro `add3(a,b,c : minval, maxval)` and
    /// the Phase-4-materialized invocation cluster
    /// `total = add3(in1,in2,in3 : the min, the max)`.
    fn multi_output_macro_project() -> datamodel::Project {
        let macro_model = Model::new_macro(
            "add3",
            &["a".to_string(), "b".to_string(), "c".to_string()],
            &["minval".to_string(), "maxval".to_string()],
            vec![
                aux("add3", "a + b + c"),
                aux("minval", "MIN(a, MIN(b, c))"),
                aux("maxval", "MAX(a, MAX(b, c))"),
            ],
        );

        let module = Variable::Module(Module {
            ident: "total_macro".to_string(),
            model_name: "add3".to_string(),
            documentation: String::new(),
            units: None,
            references: vec![
                ModuleReference {
                    src: "in1".to_string(),
                    dst: "total_macro.a".to_string(),
                },
                ModuleReference {
                    src: "in2".to_string(),
                    dst: "total_macro.b".to_string(),
                },
                ModuleReference {
                    src: "in3".to_string(),
                    dst: "total_macro.c".to_string(),
                },
            ],
            ai_state: None,
            uid: None,
            compat: Compat::default(),
        });

        datamodel::Project {
            name: "test".to_string(),
            sim_specs: base_sim_specs(),
            dimensions: vec![],
            units: vec![],
            models: vec![
                datamodel::Model {
                    name: "main".to_string(),
                    sim_specs: None,
                    variables: vec![
                        aux("in1", "7"),
                        aux("in2", "2"),
                        aux("in3", "5"),
                        module,
                        // primary-output binding (replaces the LHS aux)
                        aux("total", "total_macro.add3"),
                        // additional-output bindings
                        aux("the_min", "total_macro.minval"),
                        aux("the_max", "total_macro.maxval"),
                        aux("spread", "the_max - the_min"),
                    ]
                    .into(),
                    views: vec![],
                    loop_metadata: vec![],
                    groups: vec![],
                    macro_spec: None,
                },
                macro_model,
            ],
            source: Default::default(),
            ai_information: None,
        }
    }

    /// Find the (single) Variable::Module in a model.
    fn the_module(model: &datamodel::Model) -> &Module {
        let mods: Vec<&Module> = model
            .variables
            .iter()
            .filter_map(|v| match v {
                Variable::Module(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(
            mods.len(),
            1,
            "expected exactly one Variable::Module in {:?}; vars: {:?}",
            model.name,
            model
                .variables
                .iter()
                .map(|v| v.get_ident().to_string())
                .collect::<Vec<_>>()
        );
        mods[0]
    }

    /// macros.AC4.5: a multi-output macro triggers BOTH simlin: extensions
    /// (the additional-outputs on the <macro> and the multi-output
    /// invocation), and a single-output project triggers NEITHER.
    #[test]
    fn multi_output_macro_emits_both_simlin_extensions() {
        let project = multi_output_macro_project();
        let xml = project_to_xmile(&project).expect("must serialize");

        assert!(
            xml.contains(r#"<simlin:additional-outputs names="minval,maxval"/>"#),
            "multi-output macro must emit the simlin:additional-outputs \
             extension; got:\n{}",
            xml
        );
        assert!(
            xml.contains("simlin:macro-invocation"),
            "multi-output invocation must emit the simlin:macro-invocation \
             extension; got:\n{}",
            xml
        );

        // Contrast: a single-output project emits neither.
        let single = project_to_xmile(&single_output_macro_project()).unwrap();
        assert!(!single.contains("simlin:additional-outputs"));
        assert!(!single.contains("simlin:macro-invocation"));
    }

    /// macros.AC4.2: a multi-output macro project round-trips through the
    /// simlin: extensions -- same MacroSpec.additional_outputs, same
    /// materialized Variable::Module + binding Aux-es, and a second
    /// serialization is byte-identical.
    #[test]
    fn multi_output_macro_round_trips_through_simlin_extensions() {
        let project = multi_output_macro_project();
        let xml = project_to_xmile(&project).expect("must serialize");
        let rt = project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("must re-import");

        // The macro keeps its 2-additional-output spec.
        let m = macro_model(&rt, "add3");
        let spec = m.macro_spec.as_ref().expect("macro_spec survives");
        assert_eq!(
            spec.parameters,
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );
        assert_eq!(spec.primary_output, "add3");
        assert_eq!(
            spec.additional_outputs,
            vec!["minval".to_string(), "maxval".to_string()],
            "MacroSpec.additional_outputs must survive the simlin: extension"
        );

        // The materialized Variable::Module is reconstructed exactly.
        let main = rt.models.iter().find(|m| m.name == "main").unwrap();
        let module = the_module(main);
        assert_eq!(module.ident, "total_macro");
        assert_eq!(module.model_name, "add3");
        let mut refs: Vec<(String, String)> = module
            .references
            .iter()
            .map(|r| (r.src.clone(), r.dst.clone()))
            .collect();
        refs.sort();
        assert_eq!(
            refs,
            vec![
                ("in1".to_string(), "total_macro.a".to_string()),
                ("in2".to_string(), "total_macro.b".to_string()),
                ("in3".to_string(), "total_macro.c".to_string()),
            ]
        );

        // The binding auxes are reconstructed exactly (ASCII period).
        let total = main.variables.iter().find(|v| v.get_ident() == "total");
        assert_eq!(
            scalar_eq(total.expect("total survives")),
            "total_macro.add3"
        );
        let the_min = main.variables.iter().find(|v| v.get_ident() == "the_min");
        assert_eq!(
            scalar_eq(the_min.expect("the_min survives")),
            "total_macro.minval"
        );
        let the_max = main.variables.iter().find(|v| v.get_ident() == "the_max");
        assert_eq!(
            scalar_eq(the_max.expect("the_max survives")),
            "total_macro.maxval"
        );
        // The unrelated downstream var is untouched.
        let spread = main.variables.iter().find(|v| v.get_ident() == "spread");
        assert_eq!(
            scalar_eq(spread.expect("spread survives")),
            "the_max - the_min"
        );

        // Byte-stable round-trip: a project produced by the reader (`rt`)
        // re-serializes and re-parses to a byte-identical XMILE. This is the
        // exact invariant simlin-tests holds every fixture to, where both texts
        // derive from the reader's output. We deliberately do NOT compare against the first
        // `xml`: that was serialized from a hand-built project whose macro
        // body variables are not in canonical-ident order, whereas every
        // reader-produced model (`<model>` and, now, `<macro>`) is
        // canonical-ident ordered so its protobuf round-trip is identity.
        let xml2 = project_to_xmile(&rt).expect("must re-serialize");
        let rt2 = project_from_reader(&mut BufReader::new(xml2.as_bytes()))
            .expect("the re-serialized XMILE must re-import");
        let xml3 = project_to_xmile(&rt2).expect("must re-serialize again");
        assert_eq!(
            xml2, xml3,
            "a reader-produced multi-output project must round-trip byte-stably"
        );
    }

    /// The invocation's `primary-doc` is FREE TEXT carried in an attribute:
    /// the datamodel keeps raw newlines in documentation, the writer spells
    /// them as the XMILE `\n` escape (spec 4.1), and the reader must decode
    /// that escape back -- otherwise a multi-line doc reads back as a literal
    /// backslash-n and every re-save doubles it.
    #[test]
    fn multi_output_invocation_multi_line_primary_doc_round_trips() {
        let mut project = multi_output_macro_project();
        let main = project
            .models
            .iter_mut()
            .find(|m| m.name == "main")
            .unwrap();
        let doc = "first line\nsecond line";
        main.variables.rewrite(|variables| {
            for v in variables.iter_mut() {
                if let Variable::Aux(a) = v
                    && a.ident == "total"
                {
                    a.documentation = doc.to_string();
                }
            }
        });

        let xml = project_to_xmile(&project).expect("must serialize");
        assert!(
            xml.contains(r#"primary-doc="first line\nsecond line""#),
            "the doc is written as the XMILE escape; got:\n{xml}"
        );
        let rt = project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("must re-import");
        let main = rt.models.iter().find(|m| m.name == "main").unwrap();
        let total = main
            .variables
            .iter()
            .find(|v| v.get_ident() == "total")
            .expect("total survives");
        let Variable::Aux(total) = total else {
            panic!("total is an aux");
        };
        assert_eq!(total.documentation, doc, "raw newline restored on read");

        let xml2 = project_to_xmile(&rt).expect("must re-serialize");
        let rt2 = project_from_reader(&mut BufReader::new(xml2.as_bytes())).unwrap();
        assert_eq!(project_to_xmile(&rt2).unwrap(), xml2, "byte-stable");
    }

    /// The backslash itself is escaped in free text (spec 4.1: "necessarily,
    /// \\ for backslash"), so a doc that CONTAINS the two characters `\n`,
    /// or ends in a backslash, comes back as written instead of turning into
    /// a newline on the first read -- write -> read must be a fixpoint, and
    /// a doc that changed on the first round trip but is stable afterwards
    /// is the silent kind of corruption.
    #[test]
    fn multi_output_invocation_primary_doc_with_backslashes_round_trips() {
        let mut project = multi_output_macro_project();
        let main = project
            .models
            .iter_mut()
            .find(|m| m.name == "main")
            .unwrap();
        let doc = "see C:\\new\\notes; the escape is spelled \\n; trailing \\\nsecond line";
        main.variables.rewrite(|variables| {
            for v in variables.iter_mut() {
                if let Variable::Aux(a) = v
                    && a.ident == "total"
                {
                    a.documentation = doc.to_string();
                }
            }
        });

        let xml = project_to_xmile(&project).expect("must serialize");
        assert!(
            xml.contains(
                r#"primary-doc="see C:\\new\\notes; the escape is spelled \\n; trailing \\\nsecond line""#
            ),
            "backslashes doubled, the newline escaped; got:\n{xml}"
        );
        let rt = project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("must re-import");
        let main = rt.models.iter().find(|m| m.name == "main").unwrap();
        let Some(Variable::Aux(total)) = main.variables.iter().find(|v| v.get_ident() == "total")
        else {
            panic!("total is an aux");
        };
        assert_eq!(total.documentation, doc, "read is the inverse of write");
        // Stability from the second serialization on, like the multi-line
        // test above (the first pass reorders the macro's variables).
        let xml2 = project_to_xmile(&rt).expect("must re-serialize");
        assert!(xml2.contains(r#"the escape is spelled \\n;"#), "{xml2}");
        let rt2 = project_from_reader(&mut BufReader::new(xml2.as_bytes())).unwrap();
        assert_eq!(project_to_xmile(&rt2).unwrap(), xml2, "byte-stable");
    }

    /// macros.AC4.4: a multi-output `:`-form `.mdl` survives a cross-format
    /// conversion `.mdl` -> datamodel -> `.xmile` -> datamodel.
    #[test]
    fn multi_output_cross_format_mdl_to_xmile_round_trips() {
        const MDL: &str = include_str!(
            "../../../../test/test-models/tests/macro_multi_output/test_macro_multi_output.mdl"
        );
        let from_mdl = crate::compat::open_vensim(MDL).expect("macro_multi_output .mdl imports");

        let xml = project_to_xmile(&from_mdl).expect("must serialize to XMILE");
        let rt = project_from_reader(&mut BufReader::new(xml.as_bytes()))
            .expect("the XMILE must re-import");

        // The ADD3 macro definition survives with its multi-output spec.
        let m = macro_model(&rt, "add3");
        let spec = m.macro_spec.as_ref().expect("macro_spec survives");
        assert_eq!(
            spec.parameters,
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );
        assert_eq!(
            spec.additional_outputs,
            vec!["minval".to_string(), "maxval".to_string()]
        );

        // The invocation survives as the materialized module + bindings.
        let main = rt.models.iter().find(|m| m.name == "main").unwrap();
        let module = the_module(main);
        assert_eq!(module.model_name, "add3");
        let total = main.variables.iter().find(|v| v.get_ident() == "total");
        assert_eq!(
            scalar_eq(total.expect("total survives")),
            format!("{}.add3", module.ident)
        );
    }
}

/// Tests for the header `<options>` feature list (GH #888): spec-listed
/// option elements (including the spellings the spec itself uses in its
/// sample block) must parse, and genuinely unknown option elements must be
/// tolerated and dropped -- never abort the whole file. The `<options>`
/// block is advisory metadata; the per-stock blocks are authoritative.
#[cfg(test)]
mod options_tests {
    use super::*;
    use std::io::BufReader;

    /// What Stella writes of how much of a model an AI made, in a file of its own.
    #[test]
    fn what_a_file_says_of_ai_is_read() {
        let text = include_str!("../../../../test/ai-information/PureHumanModel.stmx");
        let project = crate::open_xmile(&mut BufReader::new(text.as_bytes())).unwrap();
        let said = project.ai_information.unwrap();
        let status = said.status;
        assert_eq!(
            (&status.key_url[..], &status.algorithm[..]),
            ("https://iseesystems.com/keys/stella01.txt", "ed25519")
        );
        assert!(status.signature.starts_with("hnBrID6G4q9c"));
        assert_eq!(
            (&status.tags["uses"][..], &status.tags["sampling"][..]),
            ("false", "1")
        );
        assert!(
            said.testing
                .unwrap()
                .signed_message_body
                .ends_with("price=50")
        );
    }

    /// Wrap an `<options>` block in a minimal, valid XMILE document with a
    /// conveyor stock (so the writer's re-canonicalized header is non-empty
    /// and observable).
    fn wrap(options: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>t</name><vendor>t</vendor><product version="1.0">t</product>
    {options}
  </header>
  <sim_specs method="Euler" time_units="Months">
    <start>0</start><stop>12</stop><dt>0.25</dt>
  </sim_specs>
  <model><variables>
    <stock name="belt"><eqn>0</eqn><inflow>i</inflow><outflow>o</outflow>
      <conveyor><len>4</len></conveyor>
    </stock>
    <flow name="i"><eqn>1</eqn></flow>
    <flow name="o"><eqn>0</eqn></flow>
  </variables></model>
</xmile>"#
        )
    }

    fn parse_features(xml: &str) -> Vec<Feature> {
        let file: File = quick_xml::de::from_reader(xml.as_bytes()).expect("XMILE must parse");
        file.header
            .expect("header")
            .options
            .expect("options")
            .features
            .expect("features")
    }

    /// The OASIS spec's own sample block (section 2.2.1) spells the option
    /// `<uses_conveyors/>` (plural); conveyors.md promises we
    /// accept both spellings. Attributes must survive the alias.
    #[test]
    fn plural_uses_conveyors_parses_with_attributes() {
        let xml = wrap(r#"<options><uses_conveyors arrest="true" leak="true"/></options>"#);
        let features = parse_features(&xml);
        assert!(
            features.iter().any(|f| matches!(
                f,
                Feature::UsesConveyor {
                    arrest: Some(true),
                    leak: Some(true),
                }
            )),
            "plural <uses_conveyors/> must parse as UsesConveyor with its attributes: {features:?}"
        );
    }

    /// `<uses_queues/>` gets the same singular/plural tolerance as the
    /// conveyor option -- the spec's sample block shows the plural spelling
    /// is out there in the wild for this family of elements.
    #[test]
    fn plural_uses_queues_parses_with_attributes() {
        let xml = wrap(r#"<options><uses_queues overflow="true"/></options>"#);
        let features = parse_features(&xml);
        assert!(
            features.iter().any(|f| matches!(
                f,
                Feature::UsesQueue {
                    overflow: Some(true)
                }
            )),
            "plural <uses_queues/> must parse as UsesQueue with its attributes: {features:?}"
        );
    }

    /// `<uses_submodels/>` is a spec-listed option (XMILE section 2.2.1)
    /// that previously had no variant at all, hard-failing the file.
    #[test]
    fn uses_submodels_parses() {
        let xml = wrap(r#"<options><uses_submodels/></options>"#);
        let features = parse_features(&xml);
        assert!(
            features.iter().any(|f| matches!(f, Feature::UsesSubmodels)),
            "spec-listed <uses_submodels/> must parse: {features:?}"
        );
    }

    /// The spec text also spells `<uses_annotation>` as `uses_annotations`
    /// and `<uses_arrays>` as `uses_array` in places; tolerate all of them.
    #[test]
    fn alternate_spec_spellings_parse() {
        let xml =
            wrap(r#"<options><uses_annotations/><uses_array maximum_dimensions="3"/></options>"#);
        let features = parse_features(&xml);
        assert!(
            features
                .iter()
                .any(|f| matches!(f, Feature::UsesAnnotation)),
            "<uses_annotations/> must parse as UsesAnnotation: {features:?}"
        );
        assert!(
            features.iter().any(|f| matches!(
                f,
                Feature::UsesArrays {
                    maximum_dimensions: Some(3),
                    ..
                }
            )),
            "<uses_array/> must parse as UsesArrays with its attributes: {features:?}"
        );
    }

    /// The spec's section 2.2.1 sample options block, verbatim (modulo the
    /// smart quotes in the HTML rendering). A file copying the spec's own
    /// example must open.
    #[test]
    fn spec_sample_options_block_parses() {
        let xml = wrap(
            r#"<options namespace="std, isee">
   <uses_conveyors leak="true"/>
   <uses_arrays maximum_dimensions="2"/>
   <has_model_view/>
</options>"#,
        );
        let features = parse_features(&xml);
        assert!(
            features.iter().any(|f| matches!(
                f,
                Feature::UsesConveyor {
                    arrest: None,
                    leak: Some(true),
                }
            )),
            "sample <uses_conveyors leak=\"true\"/> must parse: {features:?}"
        );
        assert!(
            features.iter().any(|f| matches!(
                f,
                Feature::UsesArrays {
                    maximum_dimensions: Some(2),
                    invalid_index_value: None,
                }
            )),
            "sample <uses_arrays maximum_dimensions=\"2\"/> must parse with its attribute: {features:?}"
        );
        assert!(
            features.iter().any(|f| matches!(f, Feature::HasModelView)),
            "sample <has_model_view/> must parse: {features:?}"
        );

        // The options element's namespace ATTRIBUTE must parse too (GH #902:
        // without the @ rename it silently read as None).
        let file: File = quick_xml::de::from_reader(xml.as_bytes()).expect("XMILE must parse");
        let options = file.header.expect("header").options.expect("options");
        assert_eq!(
            options.namespace.as_deref(),
            Some("std, isee"),
            "the <options namespace=...> attribute must parse"
        );

        // ... and the whole file opens as a project.
        project_from_reader(&mut BufReader::new(xml.as_bytes()))
            .expect("a file copying the spec's own sample options block must open");
    }

    /// Stella writes no `<options>` block at all: both vendored `.stmx`
    /// fixtures declare conveyor usage as ATTRIBUTES on the `<smile>` header
    /// element (`<smile version="1.0" namespace="std, isee" uses_arrays="1"
    /// uses_conveyor=""/>`). The reader has no mapping for that form (no
    /// `smile` field on `Header`, no feature-attribute fields on `File`), so
    /// serde drops it as an unknown element/attribute. That must stay
    /// HARMLESS -- never a parse failure -- because the header option is
    /// advisory and the per-stock `<conveyor>` block is authoritative
    /// (conveyors.md documents this contract): the file opens,
    /// the stock's conveyor block survives, and the writer re-canonicalizes
    /// the header to the element form. The root-element attribute spelling
    /// (`uses_conveyor=""` on `<xmile>`) rides along under the same rule.
    #[test]
    fn stella_smile_attribute_form_is_ignored_but_harmless() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0" xmlns:isee="http://iseesystems.com/XMILE" uses_conveyor="">
  <header>
    <smile version="1.0" namespace="std, isee" uses_arrays="1" uses_conveyor="" uses_submodels=""/>
    <name>t</name><vendor>isee systems, inc.</vendor>
    <product version="2.0" lang="en">Stella Architect</product>
  </header>
  <sim_specs method="Euler" time_units="Months">
    <start>0</start><stop>12</stop><dt>0.25</dt>
  </sim_specs>
  <model><variables>
    <stock name="belt"><eqn>0</eqn><inflow>i</inflow><outflow>o</outflow>
      <conveyor><len>4</len></conveyor>
    </stock>
    <flow name="i"><eqn>1</eqn></flow>
    <flow name="o"><eqn>0</eqn></flow>
  </variables></model>
</xmile>"#;
        let project = project_from_reader(&mut BufReader::new(xml.as_bytes()))
            .expect("the Stella attribute-form header must not reject the file");
        let stock = project.models[0]
            .variables
            .iter()
            .find_map(|v| match v {
                simlin_base::datamodel::Variable::Stock(s) if s.ident == "belt" => Some(s),
                _ => None,
            })
            .expect("belt stock");
        assert!(
            stock.compat.conveyor.is_some(),
            "the authoritative per-stock <conveyor> block must survive"
        );
        let written = project_to_xmile(&project).expect("serialize");
        assert!(
            written.contains("<uses_conveyor/>"),
            "the writer re-canonicalizes the header to the element form: {written}"
        );
    }

    /// A genuinely unknown (vendor-extension / future-spec) option element
    /// -- even one carrying attributes and children -- must not reject the
    /// file. It parses to the tolerated `Unknown` variant, the model opens,
    /// and the writer's re-canonicalized header (derived from the per-stock
    /// markers) never re-emits it.
    #[test]
    fn unknown_option_element_is_tolerated_and_dropped() {
        let xml = wrap(
            r#"<options>
  <uses_frobnicator power="11"><sub_option/></uses_frobnicator>
  <uses_conveyor/>
</options>"#,
        );
        let features = parse_features(&xml);
        assert!(
            features.iter().any(|f| matches!(f, Feature::Unknown)),
            "the unknown element parses to the tolerated Unknown variant: {features:?}"
        );
        assert!(
            features.iter().any(|f| matches!(
                f,
                Feature::UsesConveyor {
                    arrest: None,
                    leak: None,
                }
            )),
            "known features after the unknown one still parse: {features:?}"
        );

        let project = project_from_reader(&mut BufReader::new(xml.as_bytes()))
            .expect("an unknown option element must not reject the file");
        let written = project_to_xmile(&project).expect("serialize");
        assert!(
            !written.contains("frobnicator"),
            "the writer re-canonicalizes the header and drops the unknown option: {written}"
        );
        assert!(
            written.contains("<uses_conveyor/>"),
            "the conveyor stock still drives the re-canonicalized header: {written}"
        );
    }

    /// Regression guard for the known-feature paths: the singular spellings
    /// with their spec attributes parse exactly as before the tolerant
    /// deserializer, and the writer's output is byte-stable across a second
    /// generation (write -> read -> write).
    #[test]
    fn known_singular_forms_parse_and_roundtrip_byte_identically() {
        let xml = wrap(
            r#"<options>
  <uses_arrays maximum_dimensions="2" invalid_index_value="NaN"/>
  <uses_macros recursive_macros="false" option_filters="false"/>
  <uses_conveyor arrest="true" leak="true"/>
  <uses_queue overflow="true"/>
  <uses_event_posters messages="true"/>
  <has_model_view/>
  <uses_outputs numeric_display="true" lamp="false" gauge="true"/>
  <uses_inputs numeric_input="true" list="false" graphical_input="true"/>
  <uses_annotation/>
</options>"#,
        );
        let features = parse_features(&xml);
        let expected = [
            Feature::UsesArrays {
                maximum_dimensions: Some(2),
                invalid_index_value: Some("NaN".to_owned()),
            },
            Feature::UsesMacros {
                recursive_macros: Some(false),
                option_filters: Some(false),
            },
            Feature::UsesConveyor {
                arrest: Some(true),
                leak: Some(true),
            },
            Feature::UsesQueue {
                overflow: Some(true),
            },
            Feature::UsesEventPosters {
                messages: Some(true),
            },
            Feature::HasModelView,
            Feature::UsesOutputs {
                numeric_display: Some(true),
                lamp: Some(false),
                gauge: Some(true),
            },
            Feature::UsesInputs {
                numeric_input: Some(true),
                list: Some(false),
                graphical_input: Some(true),
            },
            Feature::UsesAnnotation,
        ];
        for want in &expected {
            assert!(
                features.contains(want),
                "expected {want:?} in parsed features: {features:?}"
            );
        }

        // Byte-stability of the writer across generations: the header is
        // re-derived from the per-stock markers, so gen1 == gen2 exactly.
        let project = project_from_reader(&mut BufReader::new(xml.as_bytes())).expect("parse");
        let gen1 = project_to_xmile(&project).expect("serialize");
        let project2 = project_from_reader(&mut BufReader::new(gen1.as_bytes())).expect("reparse");
        let gen2 = project_to_xmile(&project2).expect("re-serialize");
        assert_eq!(gen1, gen2, "second-generation write must be byte-identical");
    }
}

#[cfg(test)]
mod attribute_escape_tests {
    use super::*;

    fn write_empty_tag(attrs: &[(&str, &str)]) -> String {
        let mut writer = Writer::new(Cursor::new(Vec::new()));
        write_tag_empty_with_attrs(&mut writer, "aux", attrs).unwrap();
        String::from_utf8(writer.into_inner().into_inner()).unwrap()
    }

    /// Enumerates the arms of `push_attribute`: a raw newline becomes the
    /// identifier escape; the stored (already-escaped) form is written
    /// verbatim -- doubling its backslash would turn a line break into a
    /// literal backslash-n on read; a raw tab or carriage return becomes a
    /// space; a plain value passes through untouched.
    #[test]
    fn raw_control_characters_become_xmile_escapes() {
        assert_eq!(
            write_empty_tag(&[("name", "from\npython")]),
            r#"<aux name="from\npython"/>"#
        );
        // A space canonicalizes to `_` exactly as the JSON reader would fold a
        // tab: neither the Rust nor the TS canonicalizer knows a `\t` escape, so
        // writing one would change the identifier on read, and XMILE 1.0
        // section 4.1 rules out a character reference (`&#9;`).
        assert_eq!(write_empty_tag(&[("name", "a\tb")]), r#"<aux name="a b"/>"#);
        assert_eq!(
            write_empty_tag(&[("name", "a\r\nb")]),
            r#"<aux name="a \nb"/>"#
        );
        assert_eq!(
            write_empty_tag(&[("name", "hares killed\\nper lynx")]),
            r#"<aux name="hares killed\nper lynx"/>"#
        );
        assert_eq!(
            write_empty_tag(&[("name", "plain_name")]),
            r#"<aux name="plain_name"/>"#
        );
    }

    /// A raw newline that reaches a name (older JSON files carry them) is
    /// read back as the stored escape form -- the same identifier, still a
    /// two-line label -- rather than as the space an XML parser's
    /// attribute-value normalization would produce.
    #[test]
    fn raw_newline_name_round_trips_as_stored_escape() {
        let mut project = simlin_engine::test_common::TestProject::new("p")
            .aux("from\npython", "1", None)
            .build_datamodel();
        let model = project.models.first_mut().unwrap();
        model.views = vec![datamodel::View::StockFlow(datamodel::StockFlow {
            name: None,
            elements: vec![datamodel::ViewElement::Aux(datamodel::view_element::Aux {
                name: "from\npython".to_string(),
                uid: 1,
                x: 10.0,
                y: 20.0,
                label_side: datamodel::view_element::LabelSide::Bottom,
                compat: None,
            })]
            .into(),
            view_box: datamodel::Rect::default(),
            zoom: 1.0,
            use_lettered_polarity: false,
            font: None,
            sketch_compat: None,
        })];

        let xml = project_to_xmile(&project).unwrap();
        assert!(
            !xml.contains("from\npython"),
            "no raw newline in the document"
        );
        assert!(xml.contains(r#"name="from\npython""#), "{xml}");

        let reread = project_from_reader(&mut std::io::Cursor::new(xml.as_bytes())).unwrap();
        let model = reread.models.first().unwrap();
        assert!(
            model
                .variables
                .iter()
                .any(|v| v.get_ident() == "from\\npython"),
            "variable name reads back in the stored form"
        );
        let Some(datamodel::View::StockFlow(sf)) = model.views.first() else {
            panic!("view survived");
        };
        let names: Vec<&str> = sf.elements.iter().filter_map(|e| e.get_name()).collect();
        assert_eq!(names, vec!["from\\npython"]);
    }
}

#[cfg(test)]
mod malformed_input_tests {
    use super::project_from_reader;

    fn file(dimensions: &str, variables: &str, views: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><vendor>x</vendor><product version="1">x</product></header>
  <sim_specs><start>0</start><stop>2</stop><dt>1</dt></sim_specs>
  <dimensions>{dimensions}</dimensions>
  <model><variables>{variables}</variables><views>{views}</views></model>
</xmile>"#
        )
    }

    /// A file's contents never abort the reader: each of these, found by
    /// fuzzing corpus files, is read or refused. Rows: an arrayed variable
    /// whose `<dimensions>` names no dimension; a view drawing a stock beside
    /// a variable element the reader does not handle.
    #[test]
    fn a_malformed_file_is_read_or_refused() {
        let rows = [
            file(
                r#"<dim name="D"><elem name="a"/></dim>"#,
                r#"<aux name="x"><dimensions></dimensions><element subscript="a"><eqn>1</eqn></element></aux>"#,
                "",
            ),
            file(
                "",
                r#"<unknown_thing name="u"/><stock name="s"><eqn>1</eqn></stock>"#,
                r#"<view><stock name="s" x="10" y="10"/></view>"#,
            ),
        ];
        for text in rows {
            // Read or refused; the point is that this returns.
            let _ = project_from_reader(&mut text.as_bytes());
        }
    }
}
