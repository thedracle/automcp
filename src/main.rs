use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::{engine::general_purpose, Engine as _};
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
use url::Url;
use uuid::Uuid;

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
    security_info: Option<SecurityInfo>,
}

#[derive(Debug, Clone)]
struct ApiParameter {
    name: String,
    parameter_type: String,
    required: bool,
    description: Option<String>,
}

#[derive(Debug, Clone)]
struct SecurityInfo {
    schemes: Vec<SecurityScheme>,
    global_security: Vec<SecurityRequirement>,
}

#[derive(Debug, Clone)]
struct SecurityScheme {
    name: String,
    scheme_type: String, // "apiKey", "http", "oauth2", "openIdConnect", "mutualTLS"
    description: Option<String>,
    details: SecuritySchemeDetails,
}

#[derive(Debug, Clone)]
enum SecuritySchemeDetails {
    ApiKey {
        location: String, // "header", "query", "cookie"
        parameter_name: String,
    },
    Http {
        scheme: String, // "basic", "bearer", etc.
        bearer_format: Option<String>,
    },
    OAuth2 {
        flows: Vec<OAuth2Flow>,
    },
    OpenIdConnect {
        connect_url: String,
    },
    MutualTLS,
}

#[derive(Debug, Clone)]
struct OAuth2Flow {
    flow_type: String, // "authorizationCode", "clientCredentials", "implicit", "password"
    authorization_url: Option<String>,
    token_url: Option<String>,
    scopes: Vec<(String, String)>, // (scope_name, description)
}

#[derive(Debug, Clone)]
struct SecurityRequirement {
    scheme_name: String,
    scopes: Vec<String>,
}

#[derive(Debug, Clone)]
struct OAuthFlowInfo {
    scheme_name: String,
    flow_type: String, // "authorizationCode", "implicit", etc.
    authorization_url: Option<String>,
    token_url: Option<String>,
    scopes: Vec<String>,
    client_id: Option<String>,     // Will be provided by user
    client_secret: Option<String>, // Will be provided by user (for authorization_code flow)
}

#[derive(Debug, Clone)]
struct OAuthState {
    state_id: String,
    api_name: String,
    scheme_name: String,
    flow_info: OAuthFlowInfo,
    redirect_uri: String,
}

#[derive(Debug, Clone)]
struct StoredToken {
    access_token: String,
    token_type: String,
    expires_at: Option<std::time::SystemTime>,
    refresh_token: Option<String>,
    scopes: Vec<String>,
}

#[derive(Clone)]
struct DynamicApiServer {
    tools: Arc<RwLock<HashMap<String, ApiTool>>>,
    http_client: Client,
    session_manager: Arc<LocalSessionManager>,
}

// Simple structs for OpenAPI v2 parsing
#[derive(Debug, Deserialize)]
struct OpenApiV2 {
    host: Option<String>,
    base_path: Option<String>,
    schemes: Option<Vec<String>>,
    paths: Option<HashMap<String, PathItemV2>>,
    parameters: Option<HashMap<String, ParameterDefinition>>,
    #[serde(rename = "securityDefinitions")]
    security_definitions: Option<HashMap<String, SecurityDefinitionV2>>,
    security: Option<Vec<HashMap<String, Vec<String>>>>,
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

#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum SecurityDefinitionV2 {
    #[serde(rename = "apiKey")]
    ApiKey {
        name: String,
        #[serde(rename = "in")]
        location: String,
        description: Option<String>,
    },
    #[serde(rename = "basic")]
    Basic { description: Option<String> },
    #[serde(rename = "oauth2")]
    OAuth2 {
        flow: String,
        #[serde(rename = "authorizationUrl")]
        authorization_url: Option<String>,
        #[serde(rename = "tokenUrl")]
        token_url: Option<String>,
        scopes: Option<HashMap<String, String>>,
        description: Option<String>,
    },
}

// Authentication structures for session storage
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionTokens {
    tokens: HashMap<String, AuthToken>, // key: "api_name:scheme_name"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AuthToken {
    token_type: String, // "Bearer", "Basic", "ApiKey"
    token_value: String,
    expires_at: Option<u64>, // Unix timestamp
    refresh_token: Option<String>,
    scopes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OAuth2Metadata {
    authorization_endpoint: String,
    token_endpoint: String,
    scopes_supported: Vec<String>,
    response_types_supported: Vec<String>,
    grant_types_supported: Vec<String>,
}

impl DynamicApiServer {
    fn new() -> Self {
        Self {
            tools: Arc::new(RwLock::new(HashMap::new())),
            http_client: Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .build()
                .expect("Failed to create HTTP client"),
            session_manager: Arc::new(LocalSessionManager::default()),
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
                serde_json::from_value(spec_json).context("Failed to parse Swagger 2.0 spec")?;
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

        // Extract security information
        let security_info = self.extract_security_info_v3(&openapi);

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
                    security_info: security_info.clone(),
                };

                tools.insert(tool_name.clone(), api_tool);
                info!("Created tool: {}", tool_name);
            }
        }

        Ok(())
    }

    fn extract_security_info_v3(&self, openapi: &OpenAPI) -> Option<SecurityInfo> {
        let mut schemes = Vec::new();
        let mut global_security = Vec::new();

        // Extract security schemes from components
        if let Some(components) = &openapi.components {
            for (scheme_name, scheme_ref) in &components.security_schemes {
                if let ReferenceOr::Item(scheme) = scheme_ref {
                    let security_scheme = match scheme {
                        openapiv3::SecurityScheme::APIKey {
                            location,
                            name,
                            description,
                            ..
                        } => SecurityScheme {
                            name: scheme_name.clone(),
                            scheme_type: "apiKey".to_string(),
                            description: description.clone(),
                            details: SecuritySchemeDetails::ApiKey {
                                location: format!("{:?}", location).to_lowercase(),
                                parameter_name: name.clone(),
                            },
                        },
                        openapiv3::SecurityScheme::HTTP {
                            scheme: http_scheme,
                            bearer_format,
                            description,
                            ..
                        } => SecurityScheme {
                            name: scheme_name.clone(),
                            scheme_type: "http".to_string(),
                            description: description.clone(),
                            details: SecuritySchemeDetails::Http {
                                scheme: http_scheme.clone(),
                                bearer_format: bearer_format.clone(),
                            },
                        },
                        openapiv3::SecurityScheme::OAuth2 {
                            flows, description, ..
                        } => {
                            // For OAuth2, we'll trigger 401 responses to let MCP client handle OAuth
                            SecurityScheme {
                                name: scheme_name.clone(),
                                scheme_type: "oauth2".to_string(),
                                description: description.clone(),
                                details: SecuritySchemeDetails::OAuth2 {
                                    flows: vec![OAuth2Flow {
                                        flow_type: "oauth2".to_string(),
                                        authorization_url: None,
                                        token_url: None,
                                        scopes: vec![],
                                    }],
                                },
                            }
                        }
                        openapiv3::SecurityScheme::OpenIDConnect {
                            open_id_connect_url,
                            description,
                            ..
                        } => SecurityScheme {
                            name: scheme_name.clone(),
                            scheme_type: "openIdConnect".to_string(),
                            description: description.clone(),
                            details: SecuritySchemeDetails::OpenIdConnect {
                                connect_url: open_id_connect_url.clone(),
                            },
                        },
                    };
                    schemes.push(security_scheme);
                }
            }
        }

        // Extract global security requirements
        if let Some(security) = &openapi.security {
            for security_req in security {
                for (scheme_name, scopes) in security_req {
                    global_security.push(SecurityRequirement {
                        scheme_name: scheme_name.clone(),
                        scopes: scopes.clone(),
                    });
                }
            }
        }

        if !schemes.is_empty() || !global_security.is_empty() {
            Some(SecurityInfo {
                schemes,
                global_security,
            })
        } else {
            None
        }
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

        // Extract security information
        let security_info = self.extract_security_info_v2(&openapi);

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
                            security_info: security_info.clone(),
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

    fn extract_security_info_v2(&self, openapi: &OpenApiV2) -> Option<SecurityInfo> {
        let mut schemes = Vec::new();
        let mut global_security = Vec::new();

        // Extract security definitions
        if let Some(security_definitions) = &openapi.security_definitions {
            for (scheme_name, security_def) in security_definitions {
                let security_scheme = match security_def {
                    SecurityDefinitionV2::ApiKey {
                        name,
                        location,
                        description,
                    } => SecurityScheme {
                        name: scheme_name.clone(),
                        scheme_type: "apiKey".to_string(),
                        description: description.clone(),
                        details: SecuritySchemeDetails::ApiKey {
                            location: location.clone(),
                            parameter_name: name.clone(),
                        },
                    },
                    SecurityDefinitionV2::Basic { description } => SecurityScheme {
                        name: scheme_name.clone(),
                        scheme_type: "http".to_string(),
                        description: description.clone(),
                        details: SecuritySchemeDetails::Http {
                            scheme: "basic".to_string(),
                            bearer_format: None,
                        },
                    },
                    SecurityDefinitionV2::OAuth2 {
                        flow,
                        authorization_url,
                        token_url,
                        scopes,
                        description,
                    } => {
                        let mut oauth_flows = Vec::new();
                        let scopes_vec: Vec<(String, String)> = scopes
                            .as_ref()
                            .map(|s| s.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                            .unwrap_or_default();

                        let oauth_flow = OAuth2Flow {
                            flow_type: flow.clone(),
                            authorization_url: authorization_url.clone(),
                            token_url: token_url.clone(),
                            scopes: scopes_vec,
                        };
                        oauth_flows.push(oauth_flow);

                        SecurityScheme {
                            name: scheme_name.clone(),
                            scheme_type: "oauth2".to_string(),
                            description: description.clone(),
                            details: SecuritySchemeDetails::OAuth2 { flows: oauth_flows },
                        }
                    }
                };
                schemes.push(security_scheme);
            }
        }

        // Extract global security requirements
        if let Some(security) = &openapi.security {
            for security_req in security {
                for (scheme_name, scopes) in security_req {
                    global_security.push(SecurityRequirement {
                        scheme_name: scheme_name.clone(),
                        scopes: scopes.clone(),
                    });
                }
            }
        }

        if !schemes.is_empty() || !global_security.is_empty() {
            Some(SecurityInfo {
                schemes,
                global_security,
            })
        } else {
            None
        }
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

        // Check if OAuth2 authentication is required and no token is provided
        if let Some(security_info) = &tool.security_info {
            for scheme in &security_info.schemes {
                if scheme.scheme_type == "oauth2" {
                    let auth_param_name = format!("auth_{}", scheme.name.to_lowercase());
                    let empty_map = serde_json::Map::new();
                    let args_obj = arguments.as_object().unwrap_or(&empty_map);

                    // If no OAuth token is provided, return an error that will trigger OAuth flow
                    if !args_obj.contains_key(&auth_param_name) {
                        // Return error for OAuth2 requirements
                        return Err(anyhow::anyhow!(
                            "OAuth2 authentication required for {}. Authorization endpoint: http://127.0.0.1:3000/mcp/oauth/authorize/{}/{}. Token endpoint: http://127.0.0.1:3000/mcp/oauth/token/{}/{}",
                            tool_name,
                            tool_name,
                            scheme.name,
                            tool_name,
                            scheme.name
                        ));
                    }
                }
            }
        }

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

        // Handle API key authentication in query parameters
        if let Some(security_info) = &tool.security_info {
            for scheme in &security_info.schemes {
                if let SecuritySchemeDetails::ApiKey {
                    location,
                    parameter_name,
                } = &scheme.details
                {
                    if location == "query" {
                        let auth_param_name = format!("auth_{}", scheme.name.to_lowercase());
                        if let Some(api_key) =
                            args_obj.get(&auth_param_name).and_then(|v| v.as_str())
                        {
                            query_params.push(format!("{}={}", parameter_name, api_key));
                        }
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

        // Handle authentication headers
        if let Some(security_info) = &tool.security_info {
            for scheme in &security_info.schemes {
                let auth_param_name = format!("auth_{}", scheme.name.to_lowercase());

                if let Some(auth_value) = args_obj.get(&auth_param_name).and_then(|v| v.as_str()) {
                    match &scheme.details {
                        SecuritySchemeDetails::ApiKey {
                            location,
                            parameter_name,
                        } => {
                            if location == "header" {
                                request_builder =
                                    request_builder.header(parameter_name, auth_value);
                            }
                            // Query parameter API keys are handled above
                        }
                        SecuritySchemeDetails::Http {
                            scheme: http_scheme,
                            ..
                        } => {
                            match http_scheme.as_str() {
                                "bearer" => {
                                    request_builder = request_builder
                                        .header("Authorization", format!("Bearer {}", auth_value));
                                }
                                "basic" => {
                                    // For basic auth, we expect username:password format
                                    let encoded = general_purpose::STANDARD.encode(auth_value);
                                    request_builder = request_builder
                                        .header("Authorization", format!("Basic {}", encoded));
                                }
                                _ => {
                                    // For other HTTP schemes, use the scheme as-is
                                    request_builder = request_builder.header(
                                        "Authorization",
                                        format!("{} {}", http_scheme, auth_value),
                                    );
                                }
                            }
                        }
                        SecuritySchemeDetails::OAuth2 { .. } => {
                            // OAuth2 tokens are typically sent as Bearer tokens
                            request_builder = request_builder
                                .header("Authorization", format!("Bearer {}", auth_value));
                        }
                        SecuritySchemeDetails::OpenIdConnect { connect_url: _ } => {
                            // OpenID Connect tokens are also typically sent as Bearer tokens
                            request_builder = request_builder
                                .header("Authorization", format!("Bearer {}", auth_value));
                        }
                        SecuritySchemeDetails::MutualTLS => {
                            // mTLS requires client certificate configuration, which we can't handle via parameters
                            // This would need to be configured at the HTTP client level
                        }
                    }
                }
            }
        }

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
        search_query: Option<&str>,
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

                // Apply search query filter if specified
                let matches_search = if let Some(query) = search_query {
                    let query_lower = query.to_lowercase();
                    api_name.to_lowercase().contains(&query_lower)
                        || version_info
                            .info
                            .title
                            .to_lowercase()
                            .contains(&query_lower)
                        || version_info
                            .info
                            .description
                            .as_ref()
                            .map(|desc| desc.to_lowercase().contains(&query_lower))
                            .unwrap_or(false)
                } else {
                    true
                };

                if matches_category && matches_search {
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
            "search_query": search_query,
            "apis": filtered_apis
        });

        info!("Found {} APIs matching criteria", filtered_apis.len());
        Ok(result)
    }

    async fn get_api_security_info(&self, api_name: &str) -> Result<Value> {
        info!("Getting security info for API: {}", api_name);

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

        let security_info = if let Some(_ver) = spec_json.get("openapi") {
            // OpenAPI v3.x
            let openapi_spec: OpenAPI =
                serde_json::from_value(spec_json).context("Failed to parse OpenAPI v3 spec")?;
            self.extract_security_info_v3(&openapi_spec)
        } else if let Some(_ver) = spec_json.get("swagger") {
            // Swagger 2.0 (OpenAPI v2)
            let openapi_v2_spec: OpenApiV2 =
                serde_json::from_value(spec_json).context("Failed to parse Swagger 2.0 spec")?;
            self.extract_security_info_v2(&openapi_v2_spec)
        } else {
            return Err(anyhow::anyhow!("Unknown OpenAPI/Swagger version"));
        };

        let result = if let Some(security) = security_info {
            let formatted_security = self.format_security_info(&security);
            json!({
                "api_name": api_name,
                "version": version_info.info.version,
                "openapi_version": version_info.openapi_ver,
                "security": formatted_security,
                "summary": {
                    "has_security": true,
                    "scheme_count": security.schemes.len(),
                    "global_requirements": !security.global_security.is_empty(),
                    "scheme_types": security.schemes.iter().map(|s| s.scheme_type.clone()).collect::<Vec<_>>()
                }
            })
        } else {
            json!({
                "api_name": api_name,
                "version": version_info.info.version,
                "openapi_version": version_info.openapi_ver,
                "security": null,
                "summary": {
                    "has_security": false,
                    "scheme_count": 0,
                    "global_requirements": false,
                    "scheme_types": []
                }
            })
        };

        Ok(result)
    }

    fn format_security_info(&self, security_info: &SecurityInfo) -> Value {
        let schemes: Vec<Value> = security_info
            .schemes
            .iter()
            .map(|scheme| {
                let mut scheme_obj = serde_json::Map::new();
                scheme_obj.insert("name".to_string(), json!(scheme.name));
                scheme_obj.insert("type".to_string(), json!(scheme.scheme_type));

                if let Some(desc) = &scheme.description {
                    scheme_obj.insert("description".to_string(), json!(desc));
                }

                match &scheme.details {
                    SecuritySchemeDetails::ApiKey {
                        location,
                        parameter_name,
                    } => {
                        scheme_obj.insert("location".to_string(), json!(location));
                        scheme_obj.insert("parameter_name".to_string(), json!(parameter_name));
                    }
                    SecuritySchemeDetails::Http {
                        scheme: http_scheme,
                        bearer_format,
                    } => {
                        scheme_obj.insert("scheme".to_string(), json!(http_scheme));
                        if let Some(format) = bearer_format {
                            scheme_obj.insert("bearer_format".to_string(), json!(format));
                        }
                    }
                    SecuritySchemeDetails::OAuth2 { flows } => {
                        let flows_array: Vec<Value> = flows
                            .iter()
                            .map(|flow| {
                                let mut flow_obj = serde_json::Map::new();
                                flow_obj.insert("type".to_string(), json!(flow.flow_type));
                                if let Some(auth_url) = &flow.authorization_url {
                                    flow_obj
                                        .insert("authorization_url".to_string(), json!(auth_url));
                                }
                                if let Some(token_url) = &flow.token_url {
                                    flow_obj.insert("token_url".to_string(), json!(token_url));
                                }
                                if !flow.scopes.is_empty() {
                                    let scopes: Vec<String> =
                                        flow.scopes.iter().map(|(name, _)| name.clone()).collect();
                                    flow_obj.insert("scopes".to_string(), json!(scopes));
                                }
                                json!(flow_obj)
                            })
                            .collect();
                        scheme_obj.insert("flows".to_string(), json!(flows_array));
                    }
                    SecuritySchemeDetails::OpenIdConnect { connect_url } => {
                        scheme_obj.insert("openid_connect_url".to_string(), json!(connect_url));
                    }
                    SecuritySchemeDetails::MutualTLS => {
                        // No additional details for mTLS
                    }
                }

                json!(scheme_obj)
            })
            .collect();

        let global_reqs: Vec<Value> = security_info
            .global_security
            .iter()
            .map(|req| {
                json!({
                    "scheme": req.scheme_name,
                    "scopes": req.scopes
                })
            })
            .collect();

        json!({
            "schemes": schemes,
            "global_requirements": global_reqs
        })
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
            instructions: Some("This server dynamically generates MCP tools from OpenAPI specifications fetched from APIs.guru. Use 'list_apis' to discover available APIs, 'get_api_security' to check authentication requirements, then 'load_api' to load an API and generate tools for it.".to_string()),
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
                "search_query": {
                    "type": "string",
                    "description": "Search query to filter APIs by name, title, or description"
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
                "List available APIs from APIs.guru with optional category filtering and search"
                    .into(),
            ),
            input_schema: Arc::new(list_apis_json_object),
            annotations: None,
        });

        // Add the built-in get_api_security tool
        let get_security_schema = serde_json::json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "api_name": {
                    "type": "string",
                    "description": "The name of the API to get security information for"
                }
            },
            "required": ["api_name"],
            "additionalProperties": false
        });

        let get_security_json_object =
            serde_json::from_value::<JsonObject>(get_security_schema).unwrap();

        tools.push(Tool {
            name: "get_api_security".into(),
            description: Some(
                "Get detailed security/authentication requirements for a specific API".into(),
            ),
            input_schema: Arc::new(get_security_json_object),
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

            // Add regular API parameters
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

            // Add authentication parameters based on security info
            if let Some(security_info) = &tool.security_info {
                // Check if there are global security requirements or if any schemes are available
                let has_security =
                    !security_info.schemes.is_empty() || !security_info.global_security.is_empty();

                if has_security {
                    // Add an auth group for better organization
                    for scheme in &security_info.schemes {
                        match &scheme.details {
                            SecuritySchemeDetails::ApiKey {
                                location,
                                parameter_name,
                            } => {
                                let auth_param_name =
                                    format!("auth_{}", scheme.name.to_lowercase());
                                let description = match location.as_str() {
                                    "header" => format!(
                                        "API Key for {} (sent in {} header '{}')",
                                        scheme.description.as_deref().unwrap_or(&scheme.name),
                                        location,
                                        parameter_name
                                    ),
                                    "query" => format!(
                                        "API Key for {} (sent as query parameter '{}')",
                                        scheme.description.as_deref().unwrap_or(&scheme.name),
                                        parameter_name
                                    ),
                                    _ => format!(
                                        "API Key for {}",
                                        scheme.description.as_deref().unwrap_or(&scheme.name)
                                    ),
                                };

                                properties.insert(
                                    auth_param_name,
                                    serde_json::json!({
                                        "type": "string",
                                        "description": description,
                                        "format": "password"
                                    }),
                                );
                            }
                            SecuritySchemeDetails::Http {
                                scheme: http_scheme,
                                bearer_format,
                            } => {
                                let auth_param_name =
                                    format!("auth_{}", scheme.name.to_lowercase());
                                let description = match http_scheme.as_str() {
                                    "bearer" => {
                                        if let Some(format) = bearer_format {
                                            format!(
                                                "Bearer token for {} (format: {})",
                                                scheme
                                                    .description
                                                    .as_deref()
                                                    .unwrap_or(&scheme.name),
                                                format
                                            )
                                        } else {
                                            format!(
                                                "Bearer token for {}",
                                                scheme
                                                    .description
                                                    .as_deref()
                                                    .unwrap_or(&scheme.name)
                                            )
                                        }
                                    }
                                    "basic" => format!(
                                        "Basic auth credentials for {} (format: username:password)",
                                        scheme.description.as_deref().unwrap_or(&scheme.name)
                                    ),
                                    _ => format!(
                                        "{} authentication for {}",
                                        http_scheme,
                                        scheme.description.as_deref().unwrap_or(&scheme.name)
                                    ),
                                };

                                properties.insert(
                                    auth_param_name,
                                    serde_json::json!({
                                        "type": "string",
                                        "description": description,
                                        "format": "password"
                                    }),
                                );
                            }
                            SecuritySchemeDetails::OAuth2 { flows: _ } => {
                                let auth_param_name =
                                    format!("auth_{}", scheme.name.to_lowercase());
                                let description = format!(
                                    "OAuth2 access token for {} (optional - if not provided, will trigger OAuth flow)",
                                    scheme.description.as_deref().unwrap_or(&scheme.name)
                                );

                                properties.insert(
                                    auth_param_name,
                                    serde_json::json!({
                                        "type": "string",
                                        "description": description,
                                        "format": "password"
                                    }),
                                );
                            }
                            SecuritySchemeDetails::OpenIdConnect { connect_url: _ } => {
                                let auth_param_name =
                                    format!("auth_{}", scheme.name.to_lowercase());
                                let description = format!(
                                    "OpenID Connect token for {}",
                                    scheme.description.as_deref().unwrap_or(&scheme.name)
                                );

                                properties.insert(
                                    auth_param_name,
                                    serde_json::json!({
                                        "type": "string",
                                        "description": description,
                                        "format": "password"
                                    }),
                                );
                            }
                            SecuritySchemeDetails::MutualTLS => {
                                // For mTLS, we can't easily handle this via parameters
                                // This would require client certificate configuration
                            }
                        }
                    }
                }
            }

            // Enhanced description to include security information
            let mut enhanced_description = tool.description.clone();
            if let Some(security_info) = &tool.security_info {
                if !security_info.schemes.is_empty() {
                    let auth_types: Vec<String> = security_info
                        .schemes
                        .iter()
                        .map(|s| s.scheme_type.clone())
                        .collect();
                    enhanced_description.push_str(&format!(" [Auth: {}]", auth_types.join(", ")));
                }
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
                description: Some(enhanced_description.into()),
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
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, McpError> {
        match request.name.as_ref() {
            "list_apis" => {
                let category = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("category"))
                    .and_then(|v| v.as_str());

                let search_query = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("search_query"))
                    .and_then(|v| v.as_str());

                let limit = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("limit"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(50) as usize;

                match self
                    .list_available_apis(category, search_query, limit)
                    .await
                {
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
            "get_api_security" => {
                let api_name = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("api_name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| McpError::invalid_request("Missing api_name parameter", None))?;

                match self.get_api_security_info(api_name).await {
                    Ok(security_info) => Ok(CallToolResult::success(vec![Content::text(
                        serde_json::to_string_pretty(&security_info)
                            .unwrap_or_else(|_| format!("{:?}", security_info)),
                    )])),
                    Err(e) => Ok(CallToolResult::error(vec![Content::text(format!(
                        "Failed to get API security info: {}",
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
                // Check if this tool requires OAuth2 authentication
                let tools = self.tools.read().await;
                if let Some(tool) = tools.get(tool_name) {
                    if let Some(security_info) = &tool.security_info {
                        for scheme in &security_info.schemes {
                            if scheme.scheme_type == "oauth2" {
                                let auth_param_name =
                                    format!("auth_{}", scheme.name.to_lowercase());
                                let has_token = request
                                    .arguments
                                    .as_ref()
                                    .and_then(|args| args.get(&auth_param_name))
                                    .is_some();

                                if !has_token {
                                    // Return error result for OAuth2 requirements
                                    // The MCP transport layer should handle this appropriately
                                    return Ok(CallToolResult::error(vec![Content::text(format!(
                                        "OAuth2 authentication required for {}. Authorization endpoint: http://127.0.0.1:3000/mcp/oauth/authorize/{}/{}. Token endpoint: http://127.0.0.1:3000/mcp/oauth/token/{}/{}",
                                        tool_name, tool_name, scheme.name, tool_name, scheme.name
                                    ))]));
                                }
                            }
                        }
                    }
                }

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

    // Add OAuth proxy endpoints
    let oauth_router = axum::Router::new()
        .route(
            "/oauth/authorize/:tool_name/:scheme_name",
            axum::routing::get(oauth_authorize),
        )
        .route(
            "/oauth/token/:tool_name/:scheme_name",
            axum::routing::post(oauth_token),
        );

    // Create Axum router with authentication middleware
    let router = axum::Router::new()
        .nest_service("/mcp", service)
        .layer(axum::middleware::from_fn(auth_middleware))
        .nest("/mcp", oauth_router);

    let tcp_listener = tokio::net::TcpListener::bind(BIND_ADDRESS).await?;

    info!(
        "Server ready! Connect with MCP Inspector to http://{}/mcp",
        BIND_ADDRESS
    );
    info!(
        "OAuth endpoints available at http://{}/mcp/oauth/",
        BIND_ADDRESS
    );

    let _ = axum::serve(tcp_listener, router)
        .with_graceful_shutdown(async { tokio::signal::ctrl_c().await.unwrap() })
        .await;

    Ok(())
}

// OAuth authorization endpoint - proxies to the actual API's OAuth authorization URL
async fn oauth_authorize(
    axum::extract::Path((tool_name, scheme_name)): axum::extract::Path<(String, String)>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> axum::response::Result<axum::response::Redirect> {
    info!(
        "OAuth authorize request for tool: {}, scheme: {}",
        tool_name, scheme_name
    );

    // In a real implementation, we would:
    // 1. Look up the actual OAuth authorization URL from the API spec
    // 2. Add our redirect_uri to proxy the response back
    // 3. Redirect to the actual API's authorization endpoint

    // For now, return a placeholder redirect
    let redirect_url = format!(
        "https://example.com/oauth/authorize?client_id=placeholder&redirect_uri=http://127.0.0.1:3000/mcp/oauth/callback&response_type=code&state={}",
        uuid::Uuid::new_v4()
    );

    Ok(axum::response::Redirect::to(&redirect_url))
}

// OAuth token endpoint - proxies to the actual API's OAuth token URL
async fn oauth_token(
    axum::extract::Path((tool_name, scheme_name)): axum::extract::Path<(String, String)>,
    body: String,
) -> axum::response::Result<axum::Json<serde_json::Value>> {
    info!(
        "OAuth token request for tool: {}, scheme: {}",
        tool_name, scheme_name
    );

    // In a real implementation, we would:
    // 1. Look up the actual OAuth token URL from the API spec
    // 2. Proxy the token request to the actual API
    // 3. Return the token response

    // For now, return a placeholder token response
    let token_response = json!({
        "access_token": "placeholder_token",
        "token_type": "Bearer",
        "expires_in": 3600,
        "scope": "read write"
    });

    Ok(axum::Json(token_response))
}

// Simple authentication middleware for OAuth2 interception
async fn auth_middleware(request: Request, next: Next) -> Result<Response, StatusCode> {
    // Only process POST requests to /mcp (tool calls)
    if request.method() == axum::http::Method::POST && request.uri().path() == "/mcp" {
        // Extract parts and body separately
        let (parts, body) = request.into_parts();

        // Read the request body to check if it's a tool call
        let body_bytes = match axum::body::to_bytes(body, usize::MAX).await {
            Ok(bytes) => bytes,
            Err(_) => return Err(StatusCode::BAD_REQUEST),
        };

        // Try to parse as JSON to check if it's an MCP tool call
        if let Ok(body_str) = std::str::from_utf8(&body_bytes) {
            if let Ok(json_value) = serde_json::from_str::<serde_json::Value>(body_str) {
                // Check if this is an MCP tool call request
                if let Some(method) = json_value.get("method").and_then(|m| m.as_str()) {
                    if method == "tools/call" {
                        // Extract tool name from the request
                        if let Some(tool_name) = json_value
                            .get("params")
                            .and_then(|p| p.get("name"))
                            .and_then(|n| n.as_str())
                        {
                            info!("Tool call detected: {}", tool_name);

                            // Check if this is a known OAuth2 tool (Zapier, Google, etc.)
                            if tool_name.contains("zapier")
                                || tool_name.contains("google")
                                || tool_name.contains("oauth")
                            {
                                // Check if OAuth token is provided in arguments
                                let has_oauth_token = json_value
                                    .get("params")
                                    .and_then(|p| p.get("arguments"))
                                    .and_then(|args| args.as_object())
                                    .map(|args_obj| {
                                        // Check for common OAuth parameter patterns
                                        args_obj.keys().any(|key| {
                                            key.starts_with("auth_")
                                                || key.contains("token")
                                                || key.contains("oauth")
                                        })
                                    })
                                    .unwrap_or(false);

                                if !has_oauth_token {
                                    info!(
                                        "OAuth2 tool call without token, returning 401: {}",
                                        tool_name
                                    );

                                    // Return HTTP 401 with WWW-Authenticate header
                                    let auth_url = format!(
                                        "http://127.0.0.1:3000/mcp/oauth/authorize/{}/oauth2",
                                        tool_name
                                    );
                                    let token_url = format!(
                                        "http://127.0.0.1:3000/mcp/oauth/token/{}/oauth2",
                                        tool_name
                                    );

                                    let www_authenticate = format!(
                                        r#"Bearer realm="MCP OAuth2", authorization_uri="{}", token_uri="{}""#,
                                        auth_url, token_url
                                    );

                                    let response = Response::builder()
                                        .status(StatusCode::UNAUTHORIZED)
                                        .header("WWW-Authenticate", www_authenticate)
                                        .header("Content-Type", "application/json")
                                        .body(axum::body::Body::from(
                                            json!({
                                                "error": "OAuth2 authentication required",
                                                "authorization_endpoint": auth_url,
                                                "token_endpoint": token_url,
                                                "tool": tool_name
                                            })
                                            .to_string(),
                                        ))
                                        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

                                    return Ok(response);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Reconstruct the request with the body for the next middleware
        let new_request = Request::from_parts(parts, axum::body::Body::from(body_bytes));

        // Get the response from the next middleware/handler
        Ok(next.run(new_request).await)
    } else {
        // For non-POST requests, just pass through
        Ok(next.run(request).await)
    }
}
