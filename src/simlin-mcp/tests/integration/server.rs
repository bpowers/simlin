// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! What the server says of itself and its resources, asked by a real client over a
//! stream in memory.

use rmcp::model::{ErrorCode, ProtocolVersion, ReadResourceRequestParams};
use rmcp::{ClientLifecycleMode, ClientServiceExt, ServerHandler, ServiceError, ServiceExt};
use simlin_mcp::server::{ResourceContent, SimlinMcpServer};

fn sample_resource() -> ResourceContent {
    ResourceContent {
        uri: "simlin://skills/test".into(),
        name: "test resource".into(),
        description: "synthetic resource for handler tests".into(),
        mime_type: "text/markdown".into(),
        body: "# hello\nworld\n".into(),
    }
}

async fn spawn_server_pair_with_resources(
    resources: Vec<ResourceContent>,
) -> (
    rmcp::service::RunningService<rmcp::RoleClient, ()>,
    rmcp::service::RunningService<rmcp::RoleServer, SimlinMcpServer>,
) {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let server = SimlinMcpServer::new("Test instructions".into(), resources, "0.0.0".into());
    let server_task = tokio::spawn(async move { server.serve(server_io).await });
    let client = ().serve(client_io).await.expect("client failed to initialize");
    let server = server_task
        .await
        .expect("server task panicked")
        .expect("server failed to initialize");
    (client, server)
}

/// The rest of what the server says of itself is held to literals of the running
/// binary, in `stdio_smoke`.
#[test]
fn the_server_says_the_version_and_the_instructions_it_was_given() {
    let server = SimlinMcpServer::new("Test instructions".to_string(), vec![], "1.2.3".into());
    let info = server.get_info();
    assert_eq!(info.server_info.version, "1.2.3");
    assert_eq!(info.instructions.as_deref(), Some("Test instructions"));
}

/// A client on a protocol revision with no `initialize` handshake opens with
/// `server/discover`, so the server is serving before any handshake completes.
/// The handshake revisions are every other test in this file, whose client
/// opens with `initialize`.
#[tokio::test]
async fn a_client_that_opens_with_discover_is_served() {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let server = SimlinMcpServer::new(
        "Test instructions".into(),
        vec![sample_resource()],
        "0.0.0".into(),
    );
    let server_task = tokio::spawn(async move { server.serve(server_io).await });
    let client = ()
        .serve_with_lifecycle(
            client_io,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::LATEST],
            },
        )
        .await
        .expect("the server must answer server/discover");

    let result = client
        .peer()
        .list_resources(None)
        .await
        .expect("resources/list must succeed");
    assert_eq!(result.resources.len(), 1);
    assert_eq!(result.resources[0].uri, "simlin://skills/test");

    let missing = client
        .peer()
        .read_resource(ReadResourceRequestParams::new("simlin://skills/missing"))
        .await;
    match missing {
        Err(ServiceError::McpError(e)) => assert_eq!(e.code, ErrorCode::INVALID_PARAMS),
        other => panic!("expected INVALID_PARAMS for an unknown URI, got {other:?}"),
    }

    let _ = client.cancel().await;
    let server = server_task
        .await
        .expect("server task panicked")
        .expect("server failed to initialize");
    let _ = server.cancel().await;
}

#[tokio::test]
async fn list_resources_returns_provided_entries() {
    let (client, server) = spawn_server_pair_with_resources(vec![sample_resource()]).await;

    let result = client
        .peer()
        .list_resources(None)
        .await
        .expect("resources/list must succeed");

    assert_eq!(result.resources.len(), 1);
    assert_eq!(result.resources[0].uri, "simlin://skills/test");

    let _ = client.cancel().await;
    let _ = server.cancel().await;
}

#[tokio::test]
async fn read_resource_returns_body_for_known_uri() {
    let (client, server) = spawn_server_pair_with_resources(vec![sample_resource()]).await;

    let result = client
        .peer()
        .read_resource(ReadResourceRequestParams::new("simlin://skills/test"))
        .await
        .expect("resources/read must succeed for known URI");

    assert_eq!(result.contents.len(), 1);
    let body = match &result.contents[0] {
        rmcp::model::ResourceContents::TextResourceContents { text, .. } => text.clone(),
        other => panic!("expected TextResourceContents, got {other:?}"),
    };
    assert_eq!(body, "# hello\nworld\n");

    let _ = client.cancel().await;
    let _ = server.cancel().await;
}

#[tokio::test]
async fn read_resource_returns_error_code_for_unknown_uri() {
    let (client, server) = spawn_server_pair_with_resources(vec![sample_resource()]).await;

    let result = client
        .peer()
        .read_resource(ReadResourceRequestParams::new("simlin://skills/missing"))
        .await;

    match result {
        Err(ServiceError::McpError(e)) => {
            // ErrorCode::RESOURCE_NOT_FOUND is -32002 in the MCP spec.
            assert_eq!(
                e.code.0, -32002,
                "unknown URI must surface as RESOURCE_NOT_FOUND (-32002), got code {}",
                e.code.0
            );
        }
        Err(other) => panic!("expected McpError(-32002), got {other:?}"),
        Ok(_) => panic!("expected an error for unknown URI, got Ok"),
    }

    let _ = client.cancel().await;
    let _ = server.cancel().await;
}
