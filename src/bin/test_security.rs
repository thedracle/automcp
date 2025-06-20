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

    info!("Starting MCP Security Test Client...");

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
                "name": "security-test-client",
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

    // Step 3: First, let's get a list of available APIs
    info!("Getting list of available APIs...");
    let list_request = json!({
        "jsonrpc": "2.0",
        "id": "list_apis",
        "method": "tools/call",
        "params": {
            "name": "list_apis",
            "arguments": {
                "limit": 10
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

    let response = request.json(&list_request).send().await?;
    let status = response.status();
    let text = response.text().await?;

    let mut available_apis = Vec::new();

    if status.is_success() {
        if let Some(data) = parse_sse_data(&text) {
            if let Ok(json_response) = serde_json::from_str::<Value>(&data) {
                if let Some(result) = json_response.get("result") {
                    if let Some(content) = result.get("content") {
                        if let Some(content_array) = content.as_array() {
                            for content_item in content_array {
                                if let Some(text_content) = content_item.get("text") {
                                    if let Some(text_str) = text_content.as_str() {
                                        if let Ok(api_list) =
                                            serde_json::from_str::<Value>(text_str)
                                        {
                                            if let Some(apis) = api_list.get("apis") {
                                                if let Some(apis_array) = apis.as_array() {
                                                    for api in apis_array.iter().take(5) {
                                                        if let Some(name) = api.get("name") {
                                                            if let Some(title) = api.get("title") {
                                                                available_apis.push((
                                                                    name.as_str()
                                                                        .unwrap_or("")
                                                                        .to_string(),
                                                                    title
                                                                        .as_str()
                                                                        .unwrap_or("")
                                                                        .to_string(),
                                                                ));
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    info!("Found {} available APIs", available_apis.len());

    // Step 4: Test get_api_security with available APIs
    for (api_name, description) in available_apis {
        info!("Testing security for {}: {}", description, api_name);

        let security_request = json!({
            "jsonrpc": "2.0",
            "id": format!("security_{}", api_name.replace(".", "_").replace(":", "_")),
            "method": "tools/call",
            "params": {
                "name": "get_api_security",
                "arguments": {
                    "api_name": api_name
                }
            }
        });

        let mut request = client
            .post(server_url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");

        // Add session ID if we have one
        if let Some(ref sid) = session_id {
            request = request.header("Mcp-Session-Id", sid);
        }

        let response = request.json(&security_request).send().await?;
        let status = response.status();
        let text = response.text().await?;

        info!("Security response for {} status: {}", api_name, status);

        if status.is_success() {
            // Parse the SSE response
            let result = if let Some(data) = parse_sse_data(&text) {
                data
            } else {
                text
            };

            if let Ok(json_response) = serde_json::from_str::<Value>(&result) {
                if let Some(result) = json_response.get("result") {
                    if let Some(content) = result.get("content") {
                        if let Some(content_array) = content.as_array() {
                            for content_item in content_array {
                                if let Some(text_content) = content_item.get("text") {
                                    if let Some(text_str) = text_content.as_str() {
                                        if let Ok(security_info) =
                                            serde_json::from_str::<Value>(text_str)
                                        {
                                            info!("=== Security info for {} ===", description);
                                            if let Some(summary) = security_info.get("summary") {
                                                info!(
                                                    "Summary: {}",
                                                    serde_json::to_string_pretty(summary)?
                                                );
                                            }
                                            if let Some(security) = security_info.get("security") {
                                                if !security.is_null() {
                                                    info!(
                                                        "Security details: {}",
                                                        serde_json::to_string_pretty(security)?
                                                    );
                                                } else {
                                                    info!("No security requirements found");
                                                }
                                            }
                                        } else {
                                            info!(
                                                "Security response for {}: {}",
                                                description, text_str
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(error) = json_response.get("error") {
                    warn!("Error getting security info for {}: {}", description, error);
                }
            }
        } else {
            warn!(
                "Failed to get security info for {}: {}",
                description, status
            );
        }

        // Add a small delay between requests
        tokio::time::sleep(tokio::time::Duration::from_millis(1000)).await;
    }

    info!("Security test client finished");
    Ok(())
}
