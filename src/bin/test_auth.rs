use anyhow::Result;
use reqwest;
use serde_json::{json, Value};
use tracing::{error, info, warn};

fn parse_sse_data(text: &str) -> Option<String> {
    // Parse SSE format: "data: {...}\n\n"
    for line in text.lines() {
        if let Some(data) = line.strip_prefix("data: ") {
            return Some(data.to_string());
        }
    }
    None
}

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize logging
    tracing_subscriber::fmt::init();

    info!("Starting MCP Authentication Test Client...");

    let client = reqwest::Client::new();
    let server_url = "http://127.0.0.1:3000/mcp";
    let mut session_id: Option<String> = None;

    // Step 1: Initialize the MCP session
    info!("Initializing MCP session...");
    let initialize_request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {
                "roots": {
                    "listChanged": false
                }
            },
            "clientInfo": {
                "name": "auth-test-client",
                "version": "1.0.0"
            }
        }
    });

    let init_response = client
        .post(server_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(&initialize_request)
        .send()
        .await?;

    let init_status = init_response.status();

    // Check for session ID in headers
    if let Some(session_header) = init_response.headers().get("Mcp-Session-Id") {
        if let Ok(session_str) = session_header.to_str() {
            session_id = Some(session_str.to_string());
            info!("Received session ID: {}", session_str);
        }
    }

    let _init_text = init_response.text().await?;
    info!("Initialize response status: {}", init_status);

    if !init_status.is_success() {
        error!("Failed to initialize MCP session");
        return Ok(());
    }

    // Step 2: Send initialized notification
    info!("Sending initialized notification...");
    let initialized_notification = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });

    let mut notif_request = client
        .post(server_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");

    // Add session ID if we have one
    if let Some(ref sid) = session_id {
        notif_request = notif_request.header("Mcp-Session-Id", sid);
    }

    let notif_response = notif_request.json(&initialized_notification).send().await?;
    info!(
        "Initialized notification response status: {}",
        notif_response.status()
    );

    // Step 3: Load an API with authentication requirements
    info!("Loading an API with authentication...");
    let load_request = json!({
        "jsonrpc": "2.0",
        "id": "load_api",
        "method": "tools/call",
        "params": {
            "name": "load_api",
            "arguments": {
                "api_name": "googleapis.com:adexchangebuyer"
            }
        }
    });

    let mut request = client
        .post(server_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");

    if let Some(ref sid) = session_id {
        request = request.header("Mcp-Session-Id", sid);
    }

    let response = request.json(&load_request).send().await?;
    let status = response.status();
    let text = response.text().await?;

    info!("Load API response status: {}", status);

    if status.is_success() {
        if let Some(data) = parse_sse_data(&text) {
            if let Ok(json_response) = serde_json::from_str::<Value>(&data) {
                if let Some(result) = json_response.get("result") {
                    if let Some(content) = result.get("content") {
                        if let Some(content_array) = content.as_array() {
                            for content_item in content_array {
                                if let Some(text_content) = content_item.get("text") {
                                    if let Some(text_str) = text_content.as_str() {
                                        info!("Load result: {}", text_str);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    } else {
        warn!("Failed to load API: {}", status);
        return Ok(());
    }

    // Step 4: List tools to see the enhanced authentication parameters
    info!("Listing tools to see authentication parameters...");
    let list_request = json!({
        "jsonrpc": "2.0",
        "id": "list_tools",
        "method": "tools/list",
        "params": {}
    });

    let mut request = client
        .post(server_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");

    if let Some(ref sid) = session_id {
        request = request.header("Mcp-Session-Id", sid);
    }

    let response = request.json(&list_request).send().await?;
    let status = response.status();
    let text = response.text().await?;

    if status.is_success() {
        if let Some(data) = parse_sse_data(&text) {
            if let Ok(json_response) = serde_json::from_str::<Value>(&data) {
                if let Some(result) = json_response.get("result") {
                    if let Some(tools) = result.get("tools") {
                        if let Some(tools_array) = tools.as_array() {
                            info!("Found {} tools", tools_array.len());

                            // Show the first few API tools (skip built-in tools)
                            let api_tools: Vec<_> = tools_array
                                .iter()
                                .filter(|tool| {
                                    if let Some(name) = tool.get("name").and_then(|n| n.as_str()) {
                                        !name.starts_with("list_")
                                            && !name.starts_with("get_")
                                            && !name.starts_with("load_")
                                    } else {
                                        false
                                    }
                                })
                                .take(3)
                                .collect();

                            for (i, tool) in api_tools.iter().enumerate() {
                                if let Some(name) = tool.get("name") {
                                    if let Some(description) = tool.get("description") {
                                        info!("=== Tool {}: {} ===", i + 1, name);
                                        info!("Description: {}", description);

                                        if let Some(input_schema) = tool.get("inputSchema") {
                                            if let Some(properties) = input_schema.get("properties")
                                            {
                                                info!("Parameters:");
                                                if let Some(props_obj) = properties.as_object() {
                                                    for (param_name, param_schema) in props_obj {
                                                        if let Some(desc) =
                                                            param_schema.get("description")
                                                        {
                                                            let param_type = param_schema
                                                                .get("type")
                                                                .and_then(|t| t.as_str())
                                                                .unwrap_or("unknown");
                                                            let is_auth =
                                                                param_name.starts_with("auth_");
                                                            let prefix = if is_auth {
                                                                "🔐 "
                                                            } else {
                                                                "📝 "
                                                            };
                                                            info!(
                                                                "  {}{} ({}): {}",
                                                                prefix,
                                                                param_name,
                                                                param_type,
                                                                desc
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        info!("");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    info!("Authentication test client finished");
    Ok(())
}
