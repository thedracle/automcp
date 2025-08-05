# AutoMCP - Dynamic MCP Server Generator

AutoMCP is a dynamic Model Context Protocol (MCP) server that automatically generates tools from OpenAPI definitions. It fetches API specifications from [APIs.guru](https://api.apis.guru/v2/list.json) and creates MCP tools that wrap those APIs.

## Features

- **Dynamic Tool Generation**: Automatically generates MCP tools from OpenAPI/Swagger specifications
- **APIs.guru Integration**: Fetches API definitions from the comprehensive APIs.guru database
- **HTTP Server**: Provides a REST API endpoint for MCP communication
- **Parameter Extraction**: Automatically extracts path and query parameters from OpenAPI specs
- **Multiple HTTP Methods**: Supports GET, POST, PUT, DELETE, and PATCH operations

## Installation

1. Clone the repository:
```bash
git clone <repository-url>
cd automcp
```

2. Build the project:
```bash
cargo build --release
```

3. Run the server:
```bash
cargo run
```

The server will start on `http://localhost:3000`.

## Usage

### 1. Start the Server

```bash
cargo run
```

You should see output like:
```
Starting MCP server on http://127.0.0.1:3000
```

### 2. Load an API

To load an API and generate tools, send a POST request to the server with the `load_api` tool:

```bash
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "load_api",
      "arguments": {
        "api_name": "api.github.com"
      }
    }
  }'
```

### 3. List Available Tools

After loading an API, you can list the generated tools:

```bash
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/list",
    "params": {}
  }'
```

### 4. Call Generated Tools

Use the generated tools to make API calls:

```bash
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 3,
    "method": "tools/call",
    "params": {
      "name": "api_github_com_get_user",
      "arguments": {
        "username": "octocat"
      }
    }
  }'
```

## Available APIs

The server can load any API available in the [APIs.guru database](https://api.apis.guru/v2/list.json). Some popular examples include:

- `api.github.com` - GitHub API
- `api.openweathermap.org` - OpenWeatherMap API
- `api.spotify.com` - Spotify Web API
- `api.twitter.com` - Twitter API
- `api.stripe.com` - Stripe API

## Tool Naming Convention

Generated tools follow this naming pattern:
```
{api_name}_{http_method}_{path}
```

For example:
- `api_github_com_get_user` - GET /user
- `api_github_com_post_repos` - POST /repos
- `api_openweathermap_org_get_weather` - GET /weather

## Parameter Types

The server automatically extracts and handles:

1. **Path Parameters**: Parameters in URL paths like `/users/{username}`
2. **Query Parameters**: URL query string parameters
3. **Body Parameters**: JSON body for POST/PUT/PATCH requests

## Error Handling

The server provides detailed error messages for:
- Invalid API names
- Missing required parameters
- HTTP request failures
- JSON parsing errors

## Development

### Project Structure

```
src/
├── main.rs          # Main server implementation
Cargo.toml           # Dependencies and project configuration
README.md           # This file
```

### Key Components

- **DynamicMcpServer**: Main server struct that manages tools and API calls
- **ApiTool**: Represents a generated tool with metadata
- **ApiParameter**: Represents tool parameters extracted from OpenAPI specs
- **HTTP Handler**: Handles incoming MCP requests and routes them appropriately

### Adding Features

To extend the server:

1. **Authentication**: Add support for API keys and OAuth tokens
2. **Rate Limiting**: Implement request throttling
3. **Caching**: Cache API responses and OpenAPI specs
4. **Custom Headers**: Support for custom HTTP headers
5. **Response Formatting**: Better response formatting and error handling

## Troubleshooting

### Common Issues

1. **API Not Found**: Ensure the API name exists in APIs.guru
2. **Network Errors**: Check your internet connection
3. **Port Already in Use**: Change the port in `main.rs` if 3000 is occupied

### Debug Mode

Enable debug logging by setting the `RUST_LOG` environment variable:

```bash
RUST_LOG=debug cargo run
```

## License

This project is licensed under the MIT License.

## Contributing

1. Fork the repository
2. Create a feature branch
3. Make your changes
4. Add tests if applicable
5. Submit a pull request

## Acknowledgments

- [APIs.guru](https://apis.guru/) for providing the comprehensive API database
- [Model Context Protocol](https://modelcontextprotocol.io/) for the MCP specification
- [Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk) for the Rust implementation for MCP 