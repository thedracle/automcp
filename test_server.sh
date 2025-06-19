#!/bin/bash

# Test script for AutoMCP server
# Make sure the server is running on localhost:3000

SERVER_URL="http://localhost:3000"

echo "🚀 Testing AutoMCP Server"
echo "=========================="

# Test 1: Load GitHub API
echo ""
echo "📥 Loading GitHub API..."
curl -X POST $SERVER_URL/ \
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
  }' | jq '.'

# Wait a moment for the API to load
sleep 2

# Test 2: List available tools
echo ""
echo "📋 Listing available tools..."
curl -X POST $SERVER_URL/ \
  -H "Content-Type: application/json" \
  -d '{
    "jsonrpc": "2.0",
    "id": 2,
    "method": "tools/list",
    "params": {}
  }' | jq '.'

# Test 3: Call a specific GitHub API endpoint (if available)
echo ""
echo "🔍 Testing GitHub user endpoint..."
curl -X POST $SERVER_URL/ \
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
  }' | jq '.'

echo ""
echo "✅ Test completed!" 