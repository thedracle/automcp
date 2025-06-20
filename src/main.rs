use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use openapiv3::{OpenAPI, ReferenceOr};
use regex::Regex;
use reqwest::Client;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::{
    model::*, service::RequestContext, transport::streamable_http_server::StreamableHttpService,
    Error as McpError, RoleServer, ServerHandler,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ApiGuruApi {
    added: String,
    preferred: String,
    versions: HashMap<String, ApiGuruVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ApiGuruVersion {
    added: String,
    info: ApiGuruInfo,
    updated: String,
    #[serde(rename = "swaggerUrl")]
    swagger_url: String,
    #[serde(rename = "swaggerYamlUrl")]
    swagger_yaml_url: String,
    #[serde(rename = "openapiVer")]
    openapi_ver: String,
    link: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ApiGuruInfo {
    title: String,
    description: Option<String>,
    version: String,
    #[serde(rename = "x-apisguru-categories")]
    categories: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
struct ApiTool {
    name: String,
    description: String,
    path: String,
    method: String,
    parameters: Vec<ApiParameter>,
    base_url: String,
}

#[derive(Debug, Clone)]
struct ApiParameter {
    name: String,
    parameter_type: String,
    required: bool,
    description: Option<String>,
}

#[derive(Clone)]
struct DynamicApiServer {
    tools: Arc<RwLock<HashMap<String, ApiTool>>>,
    http_client: Client,
}

// Simple structs for OpenAPI v2 parsing
#[derive(Debug, Deserialize)]
struct OpenApiV2 {
    host: Option<String>,
    base_path: Option<String>,
    schemes: Option<Vec<String>>,
    paths: Option<HashMap<String, PathItemV2>>,
    parameters: Option<HashMap<String, ParameterDefinition>>,
}

#[derive(Debug, Deserialize)]
struct PathItemV2 {
    get: Option<OperationV2>,
    put: Option<OperationV2>,
    post: Option<OperationV2>,
    delete: Option<OperationV2>,
    options: Option<OperationV2>,
    head: Option<OperationV2>,
    patch: Option<OperationV2>,
}

#[derive(Debug, Deserialize)]
struct OperationV2 {
    summary: Option<String>,
    parameters: Option<Vec<ParameterV2>>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(untagged)]
enum ParameterV2 {
    Direct {
        name: Option<String>,
        #[serde(rename = "in")]
        location: String,
        required: Option<bool>,
        description: Option<String>,
        #[serde(rename = "type")]
        param_type: Option<String>,
    },
    Reference {
        #[serde(rename = "$ref")]
        reference: String,
    },
}

#[derive(Debug, Clone, serde::Deserialize)]
struct ParameterDefinition {
    name: Option<String>,
    #[serde(rename = "in")]
    location: String,
    required: Option<bool>,
    description: Option<String>,
    #[serde(rename = "type")]
    param_type: Option<String>,
}

impl DynamicApiServer {
    fn new() -> Self {
        Self {
            tools: Arc::new(RwLock::new(HashMap::new())),
            http_client: Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .expect("Failed to create HTTP client"),
        }
    }

    async fn load_api_from_name(&self, api_name: &str) -> Result<()> {
        info!("Loading API: {}", api_name);

        // Fetch API list from APIs.guru
        let api_list_url = "https://api.apis.guru/v2/list.json";
        let response = self
            .http_client
            .get(api_list_url)
            .send()
            .await
            .context("Failed to fetch API list")?;

        let api_list: HashMap<String, ApiGuruApi> =
            response.json().await.context("Failed to parse API list")?;

        let api_info = api_list
            .get(api_name)
            .ok_or_else(|| anyhow::anyhow!("API '{}' not found", api_name))?;

        let preferred_version = &api_info.preferred;
        let version_info = api_info
            .versions
            .get(preferred_version)
            .ok_or_else(|| anyhow::anyhow!("Version '{}' not found", preferred_version))?;

        // Fetch OpenAPI specification
        let spec_url = &version_info.swagger_url;
        let spec_response = self
            .http_client
            .get(spec_url)
            .send()
            .await
            .context("Failed to fetch OpenAPI spec")?;

        let spec_text = spec_response.text().await.context("Failed to read spec")?;
        let spec_json: serde_json::Value =
            serde_json::from_str(&spec_text).context("Failed to parse spec JSON")?;

        // Debug logging
        info!(
            "Spec version detection - openapi: {:?}, swagger: {:?}",
            spec_json.get("openapi"),
            spec_json.get("swagger")
        );

        if let Some(ver) = spec_json.get("openapi") {
            // OpenAPI v3.x
            info!("Parsing as OpenAPI v3.x, version: {}", ver);
            let openapi_spec: OpenAPI =
                serde_json::from_value(spec_json).context("Failed to parse OpenAPI v3 spec")?;
            self.generate_tools_from_openapi(openapi_spec, api_name)
                .await?;
        } else if let Some(ver) = spec_json.get("swagger") {
            // Swagger 2.0 (OpenAPI v2)
            info!("Parsing as Swagger 2.0, version: {}", ver);

            // Log a sample of the spec for debugging
            let spec_preview = serde_json::to_string_pretty(&spec_json).unwrap_or_default();
            let preview_lines: Vec<_> = spec_preview.lines().take(10).collect();
            info!(
                "Spec preview (first 10 lines):\n{}",
                preview_lines.join("\n")
            );

            let openapi_v2_spec: OpenApiV2 =
                serde_json::from_value(spec_json.clone()).map_err(|e| {
                    info!("Detailed parsing error: {}", e);
                    anyhow::anyhow!("Failed to parse Swagger 2.0 spec: {}", e)
                })?;
            self.generate_tools_from_openapi_v2(openapi_v2_spec, api_name)
                .await?;
        } else {
            // Log the first few keys to help debug
            let keys: Vec<_> = spec_json
                .as_object()
                .map(|obj| obj.keys().take(5).cloned().collect())
                .unwrap_or_default();
            info!("Unknown spec format. Available keys: {:?}", keys);
            return Err(anyhow::anyhow!(
                "Unknown OpenAPI/Swagger version. Available keys: {:?}",
                keys
            ));
        }

        info!(
            "Successfully loaded {} tools for API: {}",
            self.tools.read().await.len(),
            api_name
        );
        Ok(())
    }

    async fn generate_tools_from_openapi(&self, openapi: OpenAPI, api_name: &str) -> Result<()> {
        let mut tools = self.tools.write().await;
        tools.clear();

        let base_url = openapi
            .servers
            .first()
            .map(|server| server.url.clone())
            .unwrap_or_else(|| "https://api.example.com".to_string());

        let paths = &openapi.paths;
        for (path, path_item_ref) in paths.iter() {
            let path_item = match path_item_ref {
                ReferenceOr::Item(item) => item,
                ReferenceOr::Reference { .. } => continue, // skip references for now
            };
            for (method, operation) in path_item.iter() {
                let tool_name = self.generate_tool_name(api_name, method, path);
                let description = self.generate_tool_description(operation, method, path);
                let parameters = self.extract_parameters(operation, path);

                let api_tool = ApiTool {
                    name: tool_name.clone(),
                    description,
                    path: path.to_string(),
                    method: method.to_uppercase(),
                    parameters,
                    base_url: base_url.clone(),
                };

                tools.insert(tool_name.clone(), api_tool);
                info!("Created tool: {}", tool_name);
            }
        }

        Ok(())
    }

    async fn generate_tools_from_openapi_v2(
        &self,
        openapi: OpenApiV2,
        api_name: &str,
    ) -> Result<()> {
        info!("Starting v2 tool generation for API: {}", api_name);
        let mut tools = self.tools.write().await;
        tools.clear();

        let base_url = openapi
            .host
            .as_ref()
            .map(|host| {
                let default_scheme = "https".to_string();
                let scheme = openapi
                    .schemes
                    .as_ref()
                    .and_then(|schemes| schemes.first())
                    .unwrap_or(&default_scheme);
                let base = openapi.base_path.as_deref().unwrap_or("");
                format!("{}://{}{}", scheme, host, base)
            })
            .unwrap_or_else(|| "https://api.example.com".to_string());

        info!("Base URL for v2 API: {}", base_url);

        if let Some(paths) = &openapi.paths {
            info!("Found {} paths in v2 spec", paths.len());
            for (path, path_item) in paths.iter() {
                info!("Processing path: {}", path);
                // For each HTTP method
                for (method, op) in [
                    ("get", &path_item.get),
                    ("put", &path_item.put),
                    ("post", &path_item.post),
                    ("delete", &path_item.delete),
                    ("options", &path_item.options),
                    ("head", &path_item.head),
                    ("patch", &path_item.patch),
                ] {
                    if let Some(operation) = op {
                        let tool_name = self.generate_tool_name(api_name, method, path);
                        let description = operation
                            .summary
                            .clone()
                            .unwrap_or_else(|| format!("{} {}", method.to_uppercase(), path));
                        let mut parameters = Vec::new();
                        // Path parameters
                        let path_param_regex = Regex::new(r"\{([^}]+)\}").unwrap();
                        for cap in path_param_regex.captures_iter(path) {
                            let param_name = &cap[1];
                            parameters.push(ApiParameter {
                                name: param_name.to_string(),
                                parameter_type: "path".to_string(),
                                required: true,
                                description: Some(format!("Path parameter: {}", param_name)),
                            });
                        }
                        // Operation parameters
                        if let Some(params) = &operation.parameters {
                            info!("Found {} parameters for {} {}", params.len(), method, path);
                            for param in params {
                                match param {
                                    ParameterV2::Direct {
                                        name,
                                        location,
                                        required,
                                        description,
                                        ..
                                    } => {
                                        let parameter_type = match location.as_str() {
                                            "path" => "path",
                                            "query" => "query",
                                            "body" => "body",
                                            "formData" => "formData",
                                            "header" => "header",
                                            _ => "query", // default
                                        };
                                        // Skip header parameters as they're not suitable for tool input
                                        if parameter_type != "header" {
                                            if let Some(param_name) = name {
                                                parameters.push(ApiParameter {
                                                    name: param_name.clone(),
                                                    parameter_type: parameter_type.to_string(),
                                                    required: required.unwrap_or(false),
                                                    description: description.clone(),
                                                });
                                            }
                                        }
                                    }
                                    ParameterV2::Reference { reference } => {
                                        // Resolve the reference
                                        if let Some(ref_name) =
                                            reference.strip_prefix("#/parameters/")
                                        {
                                            if let Some(global_params) = &openapi.parameters {
                                                if let Some(param_def) = global_params.get(ref_name)
                                                {
                                                    let parameter_type =
                                                        match param_def.location.as_str() {
                                                            "path" => "path",
                                                            "query" => "query",
                                                            "body" => "body",
                                                            "formData" => "formData",
                                                            "header" => "header",
                                                            _ => "query", // default
                                                        };
                                                    // Skip header parameters as they're not suitable for tool input
                                                    if parameter_type != "header" {
                                                        if let Some(param_name) = &param_def.name {
                                                            parameters.push(ApiParameter {
                                                                name: param_name.clone(),
                                                                parameter_type: parameter_type
                                                                    .to_string(),
                                                                required: param_def
                                                                    .required
                                                                    .unwrap_or(false),
                                                                description: param_def
                                                                    .description
                                                                    .clone(),
                                                            });
                                                        }
                                                    }
                                                } else {
                                                    warn!("Referenced parameter '{}' not found in global parameters", ref_name);
                                                }
                                            } else {
                                                warn!("No global parameters section found, cannot resolve reference: {}", reference);
                                            }
                                        } else {
                                            warn!(
                                                "Invalid parameter reference format: {}",
                                                reference
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        let api_tool = ApiTool {
                            name: tool_name.clone(),
                            description,
                            path: path.to_string(),
                            method: method.to_uppercase(),
                            parameters,
                            base_url: base_url.clone(),
                        };
                        tools.insert(tool_name.clone(), api_tool);
                        info!("Created tool: {}", tool_name);
                    }
                }
            }
        } else {
            info!("No paths found in v2 spec");
        }
        info!(
            "Completed v2 tool generation. Created {} tools",
            tools.len()
        );
        Ok(())
    }

    fn generate_tool_name(&self, api_name: &str, method: &str, path: &str) -> String {
        let clean_api_name = api_name.replace(['.', ':', '-'], "_");
        let binding = path
            .trim_matches('/')
            .replace(['/', '{', '}'], "_")
            .replace("__", "_");
        let clean_path = binding.trim_matches('_');
        format!(
            "{}_{}_{}",
            clean_api_name,
            method.to_lowercase(),
            clean_path
        )
    }

    fn generate_tool_description(
        &self,
        operation: &openapiv3::Operation,
        method: &str,
        path: &str,
    ) -> String {
        let summary = operation.summary.as_deref().unwrap_or("");
        let description = operation.description.as_deref().unwrap_or("");
        if !summary.is_empty() {
            format!("{} - {}", summary, description)
        } else if !description.is_empty() {
            description.to_string()
        } else {
            format!("API endpoint: {} {}", method, path)
        }
    }

    fn extract_parameters(
        &self,
        operation: &openapiv3::Operation,
        path: &str,
    ) -> Vec<ApiParameter> {
        let mut parameters = Vec::new();
        // Extract path parameters
        let path_param_regex = Regex::new(r"\{([^}]+)\}").unwrap();
        for cap in path_param_regex.captures_iter(path) {
            let param_name = &cap[1];
            parameters.push(ApiParameter {
                name: param_name.to_string(),
                parameter_type: "path".to_string(),
                required: true,
                description: Some(format!("Path parameter: {}", param_name)),
            });
        }
        // Extract query parameters
        for param in &operation.parameters {
            if let ReferenceOr::Item(ref param) = param {
                let param_data = param.clone().parameter_data();
                let loc = format!("{:?}", param_data);
                if loc.contains("Query") {
                    parameters.push(ApiParameter {
                        name: param_data.name.clone(),
                        parameter_type: "query".to_string(),
                        required: param_data.required,
                        description: param_data.description.clone(),
                    });
                }
            }
        }
        parameters
    }

    async fn call_api_tool(&self, tool_name: &str, arguments: &Value) -> Result<Value> {
        let tools = self.tools.read().await;
        let tool = tools
            .get(tool_name)
            .ok_or_else(|| anyhow::anyhow!("Tool '{}' not found", tool_name))?;

        // Build URL with path parameters
        let mut url = format!("{}{}", tool.base_url, tool.path);
        let empty_map = serde_json::Map::new();
        let args_obj = arguments.as_object().unwrap_or(&empty_map);

        // Replace path parameters
        for param in &tool.parameters {
            if param.parameter_type == "path" {
                let param_value = args_obj
                    .get(&param.name)
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        anyhow::anyhow!("Missing required path parameter: {}", param.name)
                    })?;
                url = url.replace(&format!("{{{}}}", param.name), param_value);
            }
        }

        // Build query string
        let mut query_params = Vec::new();
        for param in &tool.parameters {
            if param.parameter_type == "query" {
                if let Some(value) = args_obj.get(&param.name) {
                    if let Some(str_value) = value.as_str() {
                        query_params.push(format!("{}={}", param.name, str_value));
                    }
                }
            }
        }
        if !query_params.is_empty() {
            url.push('?');
            url.push_str(&query_params.join("&"));
        }

        // Make HTTP request
        let mut request_builder = match tool.method.as_str() {
            "GET" => self.http_client.get(&url),
            "POST" => self.http_client.post(&url),
            "PUT" => self.http_client.put(&url),
            "DELETE" => self.http_client.delete(&url),
            "PATCH" => self.http_client.patch(&url),
            _ => return Err(anyhow::anyhow!("Unsupported HTTP method: {}", tool.method)),
        };

        // Add body for POST/PUT/PATCH requests
        if matches!(tool.method.as_str(), "POST" | "PUT" | "PATCH") {
            if let Some(body) = args_obj.get("body") {
                request_builder = request_builder.json(body);
            }
        }

        let response = request_builder
            .send()
            .await
            .context("Failed to make API request")?;
        let status = response.status();
        let response_text = response
            .text()
            .await
            .context("Failed to read response body")?;

        if status.is_success() {
            // Try to parse as JSON, fallback to text
            match serde_json::from_str::<Value>(&response_text) {
                Ok(json) => Ok(json),
                Err(_) => Ok(json!({ "response": response_text })),
            }
        } else {
            Err(anyhow::anyhow!(
                "API request failed with status {}: {}",
                status,
                response_text
            ))
        }
    }

    async fn list_available_apis(
        &self,
        category_filter: Option<&str>,
        limit: usize,
    ) -> Result<Value> {
        info!("Listing available APIs from APIs.guru");

        // Fetch API list from APIs.guru
        let api_list_url = "https://api.apis.guru/v2/list.json";
        let response = self
            .http_client
            .get(api_list_url)
            .send()
            .await
            .context("Failed to fetch API list")?;

        let api_list: HashMap<String, ApiGuruApi> =
            response.json().await.context("Failed to parse API list")?;

        let mut filtered_apis = Vec::new();
        let mut count = 0;

        for (api_name, api_info) in api_list.iter() {
            if count >= limit {
                break;
            }

            // Get the preferred version info
            let preferred_version = &api_info.preferred;
            if let Some(version_info) = api_info.versions.get(preferred_version) {
                // Apply category filter if specified
                let matches_category = if let Some(filter) = category_filter {
                    version_info
                        .info
                        .categories
                        .as_ref()
                        .map(|cats| {
                            cats.iter()
                                .any(|cat| cat.to_lowercase().contains(&filter.to_lowercase()))
                        })
                        .unwrap_or(false)
                } else {
                    true
                };

                if matches_category {
                    let api_summary = serde_json::json!({
                        "name": api_name,
                        "title": version_info.info.title,
                        "description": version_info.info.description.as_deref().unwrap_or("No description available"),
                        "version": version_info.info.version,
                        "categories": version_info.info.categories.as_ref().unwrap_or(&vec![]),
                        "openapi_version": version_info.openapi_ver,
                        "added": version_info.added,
                        "updated": version_info.updated,
                        "link": version_info.link
                    });
                    filtered_apis.push(api_summary);
                    count += 1;
                }
            }
        }

        let result = serde_json::json!({
            "total_found": filtered_apis.len(),
            "limit_applied": limit,
            "category_filter": category_filter,
            "apis": filtered_apis
        });

        info!("Found {} APIs matching criteria", filtered_apis.len());
        Ok(result)
    }
}

impl ServerHandler for DynamicApiServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            protocol_version: ProtocolVersion::V_2024_11_05,
            capabilities: ServerCapabilities::builder()
                .enable_tools()
                .build(),
            server_info: Implementation::from_build_env(),
            instructions: Some("This server dynamically generates MCP tools from OpenAPI specifications fetched from APIs.guru. Use the 'list_apis' tool to discover available APIs, then use the 'load_api' tool to load an API and generate tools for it.".to_string()),
        }
    }

    async fn initialize(
        &self,
        _request: InitializeRequestParam,
        _context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, McpError> {
        Ok(self.get_info())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParam>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let mut tools = Vec::new();

        // Add the built-in list_apis tool
        let list_apis_schema = serde_json::json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "category": {
                    "type": "string",
                    "description": "Optional category filter (e.g., 'ecommerce', 'social', 'financial')"
                },
                "limit": {
                    "type": "integer",
                    "description": "Maximum number of APIs to return (default: 50)",
                    "minimum": 1,
                    "maximum": 500
                }
            },
            "additionalProperties": false
        });

        let list_apis_json_object = serde_json::from_value::<JsonObject>(list_apis_schema).unwrap();

        tools.push(Tool {
            name: "list_apis".into(),
            description: Some(
                "List available APIs from APIs.guru with optional category filtering".into(),
            ),
            input_schema: Arc::new(list_apis_json_object),
            annotations: None,
        });

        // Add the built-in load_api tool
        let load_api_schema = serde_json::json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "api_name": {
                    "type": "string",
                    "description": "The name of the API to load from APIs.guru"
                }
            },
            "required": ["api_name"]
        });

        let load_api_json_object = serde_json::from_value::<JsonObject>(load_api_schema).unwrap();

        tools.push(Tool {
            name: "load_api".into(),
            description: Some("Load an API from APIs.guru and generate tools for it".into()),
            input_schema: Arc::new(load_api_json_object),
            annotations: None,
        });

        // Add all dynamically generated API tools
        let api_tools = self.tools.read().await;
        for (name, tool) in api_tools.iter() {
            let mut properties = serde_json::Map::new();
            let mut required = Vec::new();

            for param in &tool.parameters {
                let param_schema = match param.parameter_type.as_str() {
                    "path" => {
                        required.push(param.name.clone());
                        serde_json::json!({
                            "type": "string",
                            "description": param.description.as_deref().unwrap_or(&format!("Path parameter: {}", param.name))
                        })
                    }
                    "query" => {
                        if param.required {
                            required.push(param.name.clone());
                        }
                        serde_json::json!({
                            "type": "string",
                            "description": param.description.as_deref().unwrap_or(&format!("Query parameter: {}", param.name))
                        })
                    }
                    "body" => {
                        if param.required {
                            required.push(param.name.clone());
                        }
                        serde_json::json!({
                            "type": "object",
                            "description": param.description.as_deref().unwrap_or(&format!("Request body: {}", param.name))
                        })
                    }
                    _ => {
                        serde_json::json!({
                            "type": "string",
                            "description": param.description.as_deref().unwrap_or(&format!("Parameter: {}", param.name))
                        })
                    }
                };
                properties.insert(param.name.clone(), param_schema);
            }

            let input_schema = serde_json::json!({
                "$schema": "http://json-schema.org/draft-07/schema#",
                "type": "object",
                "properties": properties,
                "required": required
            });

            let as_json_object = serde_json::from_value::<JsonObject>(input_schema).unwrap();

            tools.push(Tool {
                name: name.clone().into(),
                description: Some(tool.description.clone().into()),
                input_schema: Arc::new(as_json_object),
                annotations: None,
            });
        }

        Ok(ListToolsResult {
            tools,
            next_cursor: None,
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParam,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        match request.name.as_ref() {
            "list_apis" => {
                let category = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("category"))
                    .and_then(|v| v.as_str());

                let limit = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("limit"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(50) as usize;

                match self.list_available_apis(category, limit).await {
                    Ok(apis) => Ok(CallToolResult::success(vec![Content::text(
                        serde_json::to_string_pretty(&apis)
                            .unwrap_or_else(|_| format!("{:?}", apis)),
                    )])),
                    Err(e) => Ok(CallToolResult::error(vec![Content::text(format!(
                        "Failed to list APIs: {}",
                        e
                    ))])),
                }
            }
            "load_api" => {
                let api_name = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("api_name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| McpError::invalid_request("Missing api_name parameter", None))?;

                match self.load_api_from_name(api_name).await {
                    Ok(()) => {
                        let tools = self.tools.read().await;
                        Ok(CallToolResult::success(vec![Content::text(format!(
                            "Successfully loaded API: {} with {} tools",
                            api_name,
                            tools.len()
                        ))]))
                    }
                    Err(e) => Ok(CallToolResult::error(vec![Content::text(format!(
                        "Failed to load API: {}",
                        e
                    ))])),
                }
            }
            tool_name => {
                // Handle dynamically generated API tools
                let arguments = request.arguments.unwrap_or_default();
                let arguments_value = serde_json::to_value(arguments).unwrap();
                match self.call_api_tool(tool_name, &arguments_value).await {
                    Ok(result) => Ok(CallToolResult::success(vec![Content::text(
                        serde_json::to_string_pretty(&result)
                            .unwrap_or_else(|_| format!("{:?}", result)),
                    )])),
                    Err(e) => Ok(CallToolResult::error(vec![Content::text(format!(
                        "Failed to call tool: {}",
                        e
                    ))])),
                }
            }
        }
    }
}

const BIND_ADDRESS: &str = "127.0.0.1:3000";

#[tokio::main]
async fn main() -> Result<()> {
    // Initialize logging
    tracing_subscriber::fmt::init();

    info!("Starting AutoMCP HTTP server on http://{}", BIND_ADDRESS);

    // Create the streamable HTTP service
    let service = StreamableHttpService::new(
        || Ok(DynamicApiServer::new()),
        LocalSessionManager::default().into(),
        Default::default(),
    );

    // Create Axum router and serve
    let router = axum::Router::new().nest_service("/mcp", service);
    let tcp_listener = tokio::net::TcpListener::bind(BIND_ADDRESS).await?;

    info!(
        "Server ready! Connect with MCP Inspector to http://{}/mcp",
        BIND_ADDRESS
    );

    let _ = axum::serve(tcp_listener, router)
        .with_graceful_shutdown(async { tokio::signal::ctrl_c().await.unwrap() })
        .await;

    Ok(())
}
