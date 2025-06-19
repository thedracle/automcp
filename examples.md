# AutoMCP Examples

This document provides examples of how to use AutoMCP with various popular APIs.

## GitHub API

```bash
# Load GitHub API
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

# Get user information
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "api_github_com_get_user",
      "arguments": {
        "username": "octocat"
      }
    }
  }'
```

## OpenWeatherMap API

```bash
# Load OpenWeatherMap API
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "load_api",
      "arguments": {
        "api_name": "api.openweathermap.org"
      }
    }
  }'

# Get weather data (requires API key)
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "api_openweathermap_org_get_data_2_5_weather",
      "arguments": {
        "q": "London",
        "appid": "YOUR_API_KEY"
      }
    }
  }'
```

## Spotify Web API

```bash
# Load Spotify API
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "load_api",
      "arguments": {
        "api_name": "api.spotify.com"
      }
    }
  }'

# Search for tracks
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "api_spotify_com_get_search",
      "arguments": {
        "q": "artist:Queen",
        "type": "track"
      }
    }
  }'
```

## Stripe API

```bash
# Load Stripe API
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "load_api",
      "arguments": {
        "api_name": "api.stripe.com"
      }
    }
  }'

# List customers (requires API key)
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "api_stripe_com_get_v1_customers",
      "arguments": {
        "limit": "10"
      }
    }
  }'
```

## Twitter API

```bash
# Load Twitter API
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "load_api",
      "arguments": {
        "api_name": "api.twitter.com"
      }
    }
  }'

# Get user by username
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "api_twitter_com_get_2_users_by_username",
      "arguments": {
        "username": "twitter"
      }
    }
  }'
```

## NASA API

```bash
# Load NASA API
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "load_api",
      "arguments": {
        "api_name": "api.nasa.gov"
      }
    }
  }'

# Get APOD (Astronomy Picture of the Day)
curl -X POST http://localhost:3000/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "api_nasa_gov_get_planetary_apod",
      "arguments": {
        "date": "2024-01-01"
      }
    }
  }'
```

## Common API Names

Here are some popular APIs you can use:

| API Name | Description |
|----------|-------------|
| `api.github.com` | GitHub REST API |
| `api.openweathermap.org` | OpenWeatherMap API |
| `api.spotify.com` | Spotify Web API |
| `api.stripe.com` | Stripe API |
| `api.twitter.com` | Twitter API v2 |
| `api.nasa.gov` | NASA APIs |
| `api.pokemon.com` | Pokémon API |
| `api.coingecko.com` | CoinGecko API |
| `api.themoviedb.org` | The Movie Database API |
| `api.unsplash.com` | Unsplash API |

## Authentication

Many APIs require authentication. You can add authentication headers by modifying the server code to support:

1. **API Keys**: Add as query parameters or headers
2. **Bearer Tokens**: Add Authorization headers
3. **OAuth**: Handle OAuth flow

## Error Handling

The server will return detailed error messages for:

- Invalid API names
- Missing required parameters
- Authentication failures
- Rate limiting
- Network errors

## Rate Limiting

Be aware that many APIs have rate limits. The server doesn't currently handle rate limiting, so you may need to implement this for production use. 