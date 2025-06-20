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

    info!("Starting MCP Streamable HTTP test client...");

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
                "name": "test-client",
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

    let init_text = init_response.text().await?;
    info!("Initialize response status: {}", init_status);
    info!("Initialize response body: {}", init_text);

    if !init_status.is_success() {
        error!("Failed to initialize MCP session");
        return Ok(());
    }

    // Parse the SSE response
    let init_result = if let Some(data) = parse_sse_data(&init_text) {
        data
    } else {
        init_text
    };

    if let Ok(json_response) = serde_json::from_str::<Value>(&init_result) {
        info!("Parsed initialization result: {:#}", json_response);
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
    let notif_text = notif_response.text().await?;
    if !notif_text.is_empty() {
        info!("Initialized notification response body: {}", notif_text);
    }

    // Step 3: List available tools
    info!("Listing available tools...");
    let list_tools_request = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });

    let mut tools_request = client
        .post(server_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");

    // Add session ID if we have one
    if let Some(ref sid) = session_id {
        tools_request = tools_request.header("Mcp-Session-Id", sid);
    }

    let tools_response = tools_request.json(&list_tools_request).send().await?;

    let tools_status = tools_response.status();
    let tools_text = tools_response.text().await?;
    info!("tools/list response status: {}", tools_status);
    info!("tools/list response body: {}", tools_text);

    if tools_status.is_success() {
        // Parse the SSE response
        let tools_result = if let Some(data) = parse_sse_data(&tools_text) {
            data
        } else {
            tools_text
        };

        if let Ok(json_response) = serde_json::from_str::<Value>(&tools_result) {
            if let Some(result) = json_response.get("result") {
                if let Some(tools) = result.get("tools") {
                    info!("Available tools: {:#}", tools);

                    // Check if load_api tool exists
                    if let Some(tools_array) = tools.as_array() {
                        if let Some(_load_api_tool) = tools_array.iter().find(|tool| {
                            tool.get("name").and_then(|n| n.as_str()) == Some("load_api")
                        }) {
                            info!("Found load_api tool! But first, let's test list_apis...");

                            // Step 4a: Test the list_apis tool first
                            if let Some(_list_apis_tool) = tools_array.iter().find(|tool| {
                                tool.get("name").and_then(|n| n.as_str()) == Some("list_apis")
                            }) {
                                info!("Found list_apis tool! Testing it...");

                                let call_list_apis_request = json!({
                                    "jsonrpc": "2.0",
                                    "id": 3,
                                    "method": "tools/call",
                                    "params": {
                                        "name": "list_apis",
                                        "arguments": {
                                            "category": "ecommerce",
                                            "limit": 5
                                        }
                                    }
                                });

                                let mut list_apis_request = client
                                    .post(server_url)
                                    .header("Content-Type", "application/json")
                                    .header("Accept", "application/json, text/event-stream");

                                // Add session ID if we have one
                                if let Some(ref sid) = session_id {
                                    list_apis_request =
                                        list_apis_request.header("Mcp-Session-Id", sid);
                                }

                                let list_apis_response = list_apis_request
                                    .json(&call_list_apis_request)
                                    .send()
                                    .await?;

                                let list_apis_status = list_apis_response.status();
                                let list_apis_text = list_apis_response.text().await?;
                                info!("list_apis response status: {}", list_apis_status);
                                info!("list_apis response body: {}", list_apis_text);

                                // Parse the SSE response if successful
                                if list_apis_status.is_success() {
                                    let list_apis_result =
                                        if let Some(data) = parse_sse_data(&list_apis_text) {
                                            data
                                        } else {
                                            list_apis_text
                                        };

                                    if let Ok(json_response) =
                                        serde_json::from_str::<Value>(&list_apis_result)
                                    {
                                        info!("list_apis result: {:#}", json_response);
                                    }
                                }
                            }

                            // Step 4b: Now test the load_api tool
                            let call_tool_request = json!({
                                "jsonrpc": "2.0",
                                "id": 4,
                                "method": "tools/call",
                                "params": {
                                    "name": "load_api",
                                    "arguments": {
                                        "api_name": "adafruit.com"
                                    }
                                }
                            });

                            let mut tool_request = client
                                .post(server_url)
                                .header("Content-Type", "application/json")
                                .header("Accept", "application/json, text/event-stream");

                            // Add session ID if we have one
                            if let Some(ref sid) = session_id {
                                tool_request = tool_request.header("Mcp-Session-Id", sid);
                            }

                            let tool_response =
                                tool_request.json(&call_tool_request).send().await?;

                            let tool_status = tool_response.status();
                            let tool_text = tool_response.text().await?;
                            info!("tools/call response status: {}", tool_status);
                            info!("tools/call response body: {}", tool_text);

                            // Parse the SSE response if successful
                            if tool_status.is_success() {
                                let tool_result = if let Some(data) = parse_sse_data(&tool_text) {
                                    data
                                } else {
                                    tool_text
                                };

                                if let Ok(json_response) =
                                    serde_json::from_str::<Value>(&tool_result)
                                {
                                    info!("Tool call result: {:#}", json_response);
                                }
                            }
                        } else {
                            error!("load_api tool not found in available tools");
                        }
                    }
                }
            }
        }
    } else {
        warn!("tools/list failed with status: {}", tools_status);
    }

    // Step 5: List tools again to see the dynamically generated tools
    info!("Listing tools again after loading API...");
    let list_tools_request2 = json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "tools/list",
        "params": {}
    });

    let mut tools_request2 = client
        .post(server_url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream");

    // Add session ID if we have one
    if let Some(ref sid) = session_id {
        tools_request2 = tools_request2.header("Mcp-Session-Id", sid);
    }

    let tools_response2 = tools_request2.json(&list_tools_request2).send().await?;

    let tools_status2 = tools_response2.status();
    let tools_text2 = tools_response2.text().await?;
    info!(
        "tools/list (after API load) response status: {}",
        tools_status2
    );

    if tools_status2.is_success() {
        // Parse the SSE response
        let tools_result2 = if let Some(data) = parse_sse_data(&tools_text2) {
            data
        } else {
            tools_text2
        };

        if let Ok(json_response) = serde_json::from_str::<Value>(&tools_result2) {
            if let Some(result) = json_response.get("result") {
                if let Some(tools) = result.get("tools") {
                    if let Some(tools_array) = tools.as_array() {
                        info!("Found {} tools after loading API!", tools_array.len());
                        for (i, tool) in tools_array.iter().take(5).enumerate() {
                            if let Some(name) = tool.get("name").and_then(|n| n.as_str()) {
                                info!("Tool {}: {}", i + 1, name);
                            }
                        }
                        if tools_array.len() > 5 {
                            info!("... and {} more tools", tools_array.len() - 5);
                        }
                    }
                }
            }
        }
    } else {
        warn!("Second tools/list failed with status: {}", tools_status2);
    }

    info!("Test client finished");
    Ok(())
}
