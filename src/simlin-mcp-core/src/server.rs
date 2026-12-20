// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! rmcp `ServerHandler` implementation shared by every transport.
//!
//! The struct is deliberately generic over `A: ProjectAccess` so the
//! stdio binary and any in-process test harness can mount the same tool
//! surface against their own backing store without re-implementing
//! dispatch.  rmcp's `tool_router` macro emits
//! a static dispatch table tied to `Self`, so each `A` concrete-type
//! instantiation gets its own router and we never need
//! `Arc<dyn ProjectAccess>`.

use std::sync::Arc;

use rmcp::ErrorData as McpError;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ErrorCode, Implementation, ListResourcesResult, PaginatedRequestParams,
    ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler, tool, tool_handler, tool_router};

use crate::access::ProjectAccess;
use crate::errors::AccessError;
use crate::tools::create_model::{CreateModelInput, create_model};
use crate::tools::edit_model::{EditModelInput, edit_model};
use crate::tools::read_model::{ReadModelInput, read_model};

/// A markdown skill resource embedded in the server's resource list.
///
/// The library holds the content as `String` so the binary can pass
/// either `include_str!`-loaded `&'static str` (cloned once at
/// startup) or runtime-loaded data without changing the type.  The
/// mounting binary constructs the list; the library is content-agnostic.
#[derive(Debug, Clone)]
pub struct ResourceContent {
    pub uri: String,
    pub name: String,
    pub description: String,
    pub mime_type: String,
    pub body: String,
}

/// rmcp `ServerHandler` implementation for the Simlin MCP tool surface.
///
/// Holds an `Arc<A>` rather than `A` directly so the handler can be
/// freely cloned by rmcp's session machinery.  The instructions string
/// and resource list are likewise behind `Arc` so cloning is cheap.
///
/// `version` is the binary's own version string, passed by its entry
/// point using `env!("CARGO_PKG_VERSION")` so `serverInfo.version`
/// reflects the binary version rather than this library's.
#[derive(Clone)]
pub struct SimlinMcpServer<A: ProjectAccess> {
    access: Arc<A>,
    instructions: Arc<String>,
    resources: Arc<Vec<ResourceContent>>,
    version: Arc<String>,
    // The router is consumed by the rmcp `tool_handler` macro expansion,
    // not by direct method calls — silence the dead-code warning.
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

impl<A: ProjectAccess> SimlinMcpServer<A> {
    pub fn new(
        access: A,
        instructions: String,
        resources: Vec<ResourceContent>,
        version: String,
    ) -> Self {
        Self {
            access: Arc::new(access),
            instructions: Arc::new(instructions),
            resources: Arc::new(resources),
            version: Arc::new(version),
            tool_router: Self::tool_router(),
        }
    }
}

#[tool_router]
impl<A: ProjectAccess> SimlinMcpServer<A> {
    #[tool(
        name = "ReadModel",
        description = "Read a system dynamics model file and return its JSON snapshot \
            enriched with loop dominance analysis. \
            Supports XMILE (.stmx, .xmile), Vensim (.mdl), and Simlin JSON formats."
    )]
    async fn read_model(
        &self,
        Parameters(input): Parameters<ReadModelInput>,
    ) -> Result<CallToolResult, McpError> {
        match read_model(&*self.access, input).await {
            Ok(output) => call_tool_success(&output),
            Err(err) => Ok(call_tool_error(&err)),
        }
    }

    #[tool(
        name = "EditModel",
        description = "Edit a system dynamics model by applying operations. \
            Supports upserting stocks, flows, and auxiliaries, removing and renaming \
            variables, and updating simulation specs. Returns a refreshed model snapshot \
            with loop dominance analysis after applying changes. \
            Upsert replaces every field of a variable it takes; omitted optional fields \
            default to empty. Use ReadModel first to get current state, then \
            include all fields you want to preserve. \
            What it has no field for cannot be set here, and an existing variable keeps \
            it: conveyor, queue, leak and spread-flow options, ACTIVE INITIAL, \
            non-negative, and module input and public flags. An upsert that cannot keep \
            one (another kind of variable, say) reports it in the result's warnings. \
            The edit is saved in the file, in its own format. An XMILE or Stella \
            file changes only where the edit changes it: interface pages, styles \
            and comments stay. A Vensim .mdl or Simlin JSON file is written anew; \
            constructs Vensim cannot express are written in their closest form. \
            The result's warnings say what became of the file otherwise."
    )]
    async fn edit_model(
        &self,
        Parameters(input): Parameters<EditModelInput>,
    ) -> Result<CallToolResult, McpError> {
        match edit_model(&*self.access, input).await {
            Ok(output) => call_tool_success(&output),
            Err(err) => Ok(call_tool_error(&err)),
        }
    }

    #[tool(
        name = "CreateModel",
        description = "Create a new empty system dynamics model file with a single \
            \"main\" model and the specified simulation specs. The extension picks \
            the format: .stmx/.xmile write XMILE, .mdl writes Vensim, anything else \
            (.sd.json by convention) writes Simlin JSON."
    )]
    async fn create_model(
        &self,
        Parameters(input): Parameters<CreateModelInput>,
    ) -> Result<CallToolResult, McpError> {
        match create_model(&*self.access, input).await {
            Ok(output) => call_tool_success(&output),
            Err(err) => Ok(call_tool_error(&err)),
        }
    }
}

#[tool_handler]
impl<A: ProjectAccess> ServerHandler for SimlinMcpServer<A> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        // What an `initialize` names when it cannot echo the client's own
        // version. `LATEST` has no `initialize` handshake to answer, so it
        // can never be that value.
        .with_protocol_version(ProtocolVersion::LATEST_WITH_INITIALIZE)
        .with_server_info(Implementation::new(
            "simlin-mcp",
            self.version.as_str().to_string(),
        ))
        .with_instructions(self.instructions.as_str())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let resources: Vec<Resource> = self
            .resources
            .iter()
            .map(|r| {
                let resource = Resource::new(r.uri.clone(), r.name.clone());
                let resource = if r.description.is_empty() {
                    resource
                } else {
                    resource.with_description(r.description.clone())
                };
                if r.mime_type.is_empty() {
                    resource
                } else {
                    resource.with_mime_type(r.mime_type.clone())
                }
            })
            .collect();
        Ok(ListResourcesResult::with_all_items(resources))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let uri = request.uri;
        if let Some(content) = self.resources.iter().find(|r| r.uri == uri) {
            return Ok(ReadResourceResult::new(vec![ResourceContents::text(
                content.body.clone(),
                uri,
            )])
            .into());
        }
        // ErrorCode::RESOURCE_NOT_FOUND is -32002, the code a client that
        // opened with `initialize` sees for a missing resource. rmcp rewrites
        // it to INVALID_PARAMS for a client on 2026-07-28 or later.
        Err(McpError::new(
            ErrorCode::RESOURCE_NOT_FOUND,
            format!("resource not found: {uri}"),
            Some(serde_json::json!({ "uri": uri })),
        ))
    }
}

/// Build a `CallToolResult` for the happy path.  Both an unstructured
/// text representation and a structured-content JSON value are
/// emitted; the legacy `@simlin/mcp` clients consume the latter, while
/// rmcp's spec compliance keeps the former around for older clients.
fn call_tool_success<T: serde::Serialize>(output: &T) -> Result<CallToolResult, McpError> {
    let value =
        serde_json::to_value(output).map_err(|e| McpError::internal_error(e.to_string(), None))?;
    Ok(CallToolResult::structured(value))
}

/// Build a `CallToolResult` for the error path.  All failures carry both
/// a text content item (for legacy clients) and a structured JSON value
/// so LLMs can inspect the error programmatically regardless of error
/// kind.  Validation failures include the full `errors` array; all other
/// failures carry a plain `error` string.
fn call_tool_error(err: &AccessError) -> CallToolResult {
    match err {
        AccessError::Validation { errors } => {
            let value = serde_json::json!({
                "error": "edit introduces compilation errors",
                "errors": errors,
            });
            CallToolResult::structured_error(value)
        }
        other => {
            let value = serde_json::json!({ "error": other.to_string() });
            CallToolResult::structured_error(value)
        }
    }
}
