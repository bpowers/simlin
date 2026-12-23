// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! What an MCP client talks to: the tools (`tools.rs`), each call of which `models.rs`
//! answers, and the skills, which are texts it can read.

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ErrorCode, Implementation,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ProtocolVersion,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};

use crate::models::Models;
use crate::tools::TOOLS;

/// A text that a client can read by its `uri`.
#[derive(Debug, Clone)]
pub struct ResourceContent {
    pub uri: String,
    pub name: String,
    pub description: String,
    pub mime_type: String,
    pub body: String,
}

/// The server of one client: the files it has asked about are kept for as long as it
/// is there.
///
/// `version` is what `serverInfo` says, which the binary has from its manifest.
#[derive(Clone)]
pub struct SimlinMcpServer {
    models: Arc<Models>,
    instructions: Arc<String>,
    resources: Arc<Vec<ResourceContent>>,
    version: Arc<String>,
}

impl SimlinMcpServer {
    pub fn new(instructions: String, resources: Vec<ResourceContent>, version: String) -> Self {
        Self {
            models: Arc::default(),
            instructions: Arc::new(instructions),
            resources: Arc::new(resources),
            version: Arc::new(version),
        }
    }
}

impl ServerHandler for SimlinMcpServer {
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(TOOLS.clone()))
    }

    /// What a tool refuses is an answer for the agent to read (`isError`): only a tool
    /// that is none is an error of the protocol.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let models = Arc::clone(&self.models);
        let name = request.name.clone();
        // A run or a search for loops can take seconds, in which the server still
        // hears that the client gave the call up.
        let answer = tokio::task::spawn_blocking(move || {
            let arguments = request.arguments.unwrap_or_default();
            models.call(&request.name, arguments, &|| context.ct.is_cancelled())
        });
        let answer = answer
            .await
            .map_err(|err| McpError::internal_error(err.to_string(), None))?
            .ok_or_else(|| McpError::invalid_params(format!("no tool named '{name}'"), None))?;
        let result = if answer.is_error {
            CallToolResult::structured_error(answer.value)
        } else {
            CallToolResult::structured(answer.value)
        };
        Ok(result.into())
    }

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
