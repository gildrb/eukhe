---
name: mcp
description: "Discover MCP services and tool schemas; work in Notion, Linear or other tools."
---

# MCP Services

Use pre-imported `mcp` for all services; no per-service skill or package.

1. `await mcp.list_connections()` gives `connectionId` for dispatch. If not connected, `await mcp.search_plugins("notion")`; do not page the whole catalog.
2. Discover before calling: `await mcp.search_tools("search documents", connection_id="notion")`, then `await mcp.describe_tool("notion", "notion-search")` for `inputSchema`. Never guess names or arguments.
3. `await mcp.call_tool("notion", "notion-search", {"query": "roadmap"})` returns parsed Python (dict, else string).

## Recommend, never connect

Connecting is the user's; it never stops the task. Do what the task needs by another route (a CLI such as `gh`, local files, a draft), then name the missing connection in the final answer.

- An unconnected service that would help: in the final answer, name the catalog entry and `/plugins` or `/mcp login <service>`. You cannot connect, log in or ask for scopes.
- A service missing from the catalog: the catalog holds Linear, Notion, the entries of the user's `mcp-services.json` and the `mcpServers` setting. In the final answer, name `eukhe mcp add`, which adds it.
- `setup_required` needs a developer app or API key first: say so in the final answer; do not promise one click.
- A connection the user adds mid-task works on the next call.

## Failures

- `PermissionError`: the user's tool policy excludes the tool. Do not retry; take another route and name the excluded tool in the final answer.
- `KeyError`: no such tool or connection; re-list, tools change between sessions.
- `McpToolError`: the server reported an error. Report it; never blindly retry a write that may have run.
- Credentials missing: take another route; the final answer names `/plugins`, never environment variables.

Catalog fields, search scope and errors: [API reference](./references/api.md).
