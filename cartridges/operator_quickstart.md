# Open-Source Matrix Operator Quickstart (`cmp --operator`)

Launch CodeMemoryPrime in zero-FUSE progressive disclosure mode across Linux, macOS, and Windows:

```json
{
  "mcpServers": {
    "CodeMemoryPrime": {
      "command": "cmp",
      "args": ["--operator"]
    }
  }
}
```

## The 6 Meta-Tools

1. `op_loadout`: `status`, `list`, `add`, `set`, `drop`, or `auto` (scans files & prompt intents).
2. `op_find`: Search indexed tools & docs without loading raw tool schemas into context.
3. `op_read`: Execute read-only tools cleanly.
4. `op_exec`: Execute mutating tools (blocked automatically on `trust = "community_ro"` cartridges).
5. `op_batch`: Run up to 16 sequential steps (`allow_exec = true` required for mutating steps).
6. `op_doc`: Fetch `#` / `##` headings (`list_sections: true`) or verbatim sections (`section: "..."`).

## Wrapping Existing Raw MCP Servers

Place a `.toml` cartridge inside `~/.cmp/cartridges/` or `./cartridges/` (see `example_mcp_bridge.toml`). Upstream stdio processes spawn lazily only when called, run with `env_clear()` plus explicit `env_allow` variable names, and shut down automatically when dropped.
