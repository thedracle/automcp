#!/bin/bash

echo "Testing get_api_security tool..."

# Test with GitHub API (should have OAuth/token auth)
echo "=== Testing GitHub API Security ==="
curl -X POST http://127.0.0.1:3000/mcp \
  -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "get_api_security",
      "arguments": {
        "api_name": "api.github.com"
      }
    }
  }' | grep -o '"text":"[^"]*"' | sed 's/"text":"//g' | sed 's/"$//g' | python3 -m json.tool

echo -e "\n=== Testing Stripe API Security ==="
curl -X POST http://127.0.0.1:3000/mcp \
  -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/call",
    "params": {
      "name": "get_api_security",
      "arguments": {
        "api_name": "api.stripe.com"
      }
    }
  }' | grep -o '"text":"[^"]*"' | sed 's/"text":"//g' | sed 's/"$//g' | python3 -m json.tool

echo -e "\n=== Testing OpenWeatherMap API Security ==="
curl -X POST http://127.0.0.1:3000/mcp \
  -H "Content-Type: application/json" \
  -H "Accept: application/json, text/event-stream" \
  -d '{
    "jsonrpc": "2.0",
    "id": 3,
    "method": "tools/call",
    "params": {
      "name": "get_api_security",
      "arguments": {
        "api_name": "api.openweathermap.org"
      }
    }
  }' | grep -o '"text":"[^"]*"' | sed 's/"text":"//g' | sed 's/"$//g' | python3 -m json.tool

echo "Testing complete!" 