use reqwest::Client;
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new();

    println!("Testing OAuth2 authentication flow...\n");

    // First, initialize the MCP session
    println!("0. Initializing MCP session...");
    let init_response = client
        .post("http://127.0.0.1:3000/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "clientInfo": {
                    "name": "test-client",
                    "version": "1.0.0"
                }
            }
        }))
        .send()
        .await?;

    println!("Init Response Status: {}", init_response.status());
    let session_id = init_response
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .expect("Server should return session ID")
        .to_string();
    println!("Session ID: {}", session_id);
    let init_body = init_response.text().await?;
    println!("Init Response Body: {}\n", init_body);

    // Send the required initialized notification
    println!("0.1. Sending initialized notification...");
    let initialized_response = client
        .post("http://127.0.0.1:3000/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &session_id)
        .json(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .send()
        .await?;

    println!(
        "Initialized Response Status: {}",
        initialized_response.status()
    );
    let initialized_body = initialized_response.text().await?;
    println!("Initialized Response Body: {}\n", initialized_body);

    // Now let's load the Zapier API
    println!("1. Loading Zapier API...");
    let load_response = client
        .post("http://127.0.0.1:3000/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &session_id)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "load_api",
                "arguments": {
                    "api_name": "zapier.com:nla"
                }
            }
        }))
        .send()
        .await?;

    println!("Load API Response Status: {}", load_response.status());
    println!("Load API Response Headers: {:?}", load_response.headers());
    let load_body = load_response.text().await?;
    println!("Load API Response Body: {}\n", load_body);

    // Wait a moment for API loading to complete
    tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;

    // Now let's try to call a Zapier tool without OAuth token
    println!("2. Calling Zapier tool without OAuth token...");
    let oauth_response = client
        .post("http://127.0.0.1:3000/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &session_id)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "zapier_com_nla_get_api_v1_check",
                "arguments": {}
            }
        }))
        .send()
        .await?;

    println!("OAuth Test Response Status: {}", oauth_response.status());
    println!(
        "OAuth Test Response Headers: {:?}",
        oauth_response.headers()
    );
    let oauth_body = oauth_response.text().await?;
    println!("OAuth Test Response Body: {}\n", oauth_body);

    // Let's also test with a different tool name pattern
    println!("3. Calling another Zapier tool...");
    let oauth_response2 = client
        .post("http://127.0.0.1:3000/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &session_id)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "zapier_com_nla_post_api_v1_exposed_exposed_app_action_id_execute",
                "arguments": {}
            }
        }))
        .send()
        .await?;

    println!("OAuth Test 2 Response Status: {}", oauth_response2.status());
    println!(
        "OAuth Test 2 Response Headers: {:?}",
        oauth_response2.headers()
    );
    let oauth_body2 = oauth_response2.text().await?;
    println!("OAuth Test 2 Response Body: {}\n", oauth_body2);

    Ok(())
}
