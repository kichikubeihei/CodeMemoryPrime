//! Open-Source Zero-FUSE Matrix Operator MCP Engine (`cmp --operator`).
//!
//! Exposes a compact 6-tool surface (`op_loadout`, `op_find`, `op_read`, `op_exec`,
//! `op_batch`, `op_doc`) across Linux, macOS, and Windows with zero `/dev/fuse`
//! dependency, loading MIT/local TOML cartridges and lazily bridging stdio MCP servers
//! using explicit env allowlists (`env_clear()`).

use crate::neuralese_wire::{compact_json_to_bnw1, render_json_or_text_english};
use crate::protocol::handlers::{handle_request, RpcRequest};
use crate::tools;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use tokio::runtime::Runtime;

const SAFE_BASELINE_ENV: [&str; 14] = [
    "PATH",
    "HOME",
    "USER",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "SystemRoot",
    "TMPDIR",
    "TEMP",
    "TMP",
    "PATHEXT",
    "LANG",
    "LC_ALL",
    "CMP_DB_PATH",
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CartridgeMeta {
    pub id: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub inherits: Vec<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "default_license")]
    pub license: String,
    #[serde(default = "default_trust")]
    pub trust: String,
    #[serde(default = "default_free_tier")]
    pub tier: String,
}

fn default_version() -> String {
    "0.1.0".to_string()
}

fn default_license() -> String {
    "MIT".to_string()
}

fn default_trust() -> String {
    "local".to_string()
}

fn default_free_tier() -> String {
    "free".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CartridgeTriggers {
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub intents: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CartridgeInstructions {
    #[serde(default)]
    pub rules: Vec<String>,
    #[serde(default)]
    pub docs: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuiltinToolRef {
    pub name: String,
    #[serde(default = "default_read_mode")]
    pub mode: String,
    #[serde(default)]
    pub desc: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpServerDef {
    pub name: String,
    #[serde(default = "default_stdio_transport")]
    pub transport: String,
    #[serde(default)]
    pub cmd: Vec<String>,
    #[serde(default)]
    pub env_allow: Vec<String>,
    #[serde(default)]
    pub default_mode: Option<String>,
    #[serde(default)]
    pub tool_modes: BTreeMap<String, String>,
}

fn default_read_mode() -> String {
    "read".to_string()
}

fn default_stdio_transport() -> String {
    "stdio".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OperatorCartridgeManifest {
    pub cartridge: CartridgeMeta,
    #[serde(default)]
    pub triggers: CartridgeTriggers,
    #[serde(default)]
    pub instructions: CartridgeInstructions,
    #[serde(default)]
    pub builtin_tools: Vec<BuiltinToolRef>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerDef>,
}

#[derive(Debug, Clone)]
pub struct IndexedTool {
    pub tool_id: String,
    pub cartridge_id: String,
    pub tool_name: String,
    pub mode: String,
    pub desc: String,
    pub source_kind: ToolSource,
    pub compact_sig: String,
}

#[derive(Debug, Clone)]
pub enum ToolSource {
    Builtin,
    McpStdio { server_name: String },
}

#[derive(Debug, Clone)]
pub struct LoadedCartridge {
    pub manifest: OperatorCartridgeManifest,
    pub source_dir: Option<PathBuf>,
    pub mcp_by_name: BTreeMap<String, McpServerDef>,
}

struct LiveStdioMcp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl LiveStdioMcp {
    fn shutdown(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn send_notification(&mut self, method: &str) -> Result<(), String> {
        let msg = json!({ "jsonrpc": "2.0", "method": method });
        let line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
        writeln!(self.stdin, "{}", line).map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });
        let line = serde_json::to_string(&msg).map_err(|e| e.to_string())?;
        writeln!(self.stdin, "{}", line).map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())?;

        let mut buf = String::new();
        loop {
            buf.clear();
            let n = self.stdout.read_line(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("Upstream MCP stdio server closed EOF".to_string());
            }
            let trimmed = buf.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parsed: Value = match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if parsed.get("id").and_then(|v| v.as_u64()) != Some(id) {
                continue;
            }
            if let Some(err) = parsed.get("error") {
                return Err(format!("Upstream MCP error: {}", err));
            }
            return Ok(parsed.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

#[derive(Default)]
pub struct LazyMcpPool {
    clients: HashMap<(String, String), LiveStdioMcp>,
}

impl Drop for LazyMcpPool {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

impl LazyMcpPool {
    pub fn shutdown_all(&mut self) {
        for (_, c) in self.clients.drain() {
            c.shutdown();
        }
    }

    pub fn shutdown_for_cartridges(&mut self, dropped: &[String]) {
        if dropped.is_empty() {
            return;
        }
        let keys: Vec<(String, String)> = self
            .clients
            .keys()
            .filter(|(cid, _)| dropped.iter().any(|d| d == cid))
            .cloned()
            .collect();
        for k in keys {
            if let Some(c) = self.clients.remove(&k) {
                c.shutdown();
            }
        }
    }

    fn ensure_connected(
        &mut self,
        cartridge_id: &str,
        spec: &McpServerDef,
    ) -> Result<&mut LiveStdioMcp, String> {
        if spec.transport != "stdio" {
            return Err(format!(
                "ERR unsupported MCP transport '{}' in core operator (expected 'stdio')",
                spec.transport
            ));
        }
        let key = (cartridge_id.to_string(), spec.name.clone());
        let needs_spawn = match self.clients.get_mut(&key) {
            Some(c) => !matches!(c.child.try_wait(), Ok(None)),
            None => true,
        };
        if needs_spawn {
            if let Some(old) = self.clients.remove(&key) {
                old.shutdown();
            }
            let Some(bin) = spec.cmd.first().filter(|s| !s.trim().is_empty()) else {
                return Err(format!("ERR empty mcp_servers.cmd for '{}'", spec.name));
            };
            let mut cmd = Command::new(bin);
            cmd.args(&spec.cmd[1..])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .env_clear();

            for var in SAFE_BASELINE_ENV {
                if let Ok(val) = std::env::var(var) {
                    cmd.env(var, val);
                }
            }
            for var in &spec.env_allow {
                if let Ok(val) = std::env::var(var) {
                    cmd.env(var, val);
                }
            }

            let mut child = cmd
                .spawn()
                .map_err(|e| format!("ERR failed spawning '{}': {}", bin, e))?;
            let Some(stdin) = child.stdin.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("ERR failed opening child stdin".to_string());
            };
            let Some(stdout) = child.stdout.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("ERR failed opening child stdout".to_string());
            };
            let mut client = LiveStdioMcp {
                child,
                stdin,
                stdout: BufReader::new(stdout),
                next_id: 1,
            };
            if let Err(e) = client.request(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": { "name": "cmp-core-operator", "version": env!("CARGO_PKG_VERSION") }
                }),
            ) {
                client.shutdown();
                return Err(e);
            }
            let _ = client.send_notification("notifications/initialized");
            self.clients.insert(key.clone(), client);
        }

        self.clients
            .get_mut(&key)
            .ok_or_else(|| "ERR internal MCP client missing".to_string())
    }

    pub fn call_tool(
        &mut self,
        cartridge_id: &str,
        spec: &McpServerDef,
        tool_name: &str,
        args: &Value,
    ) -> Result<String, String> {
        let client = self.ensure_connected(cartridge_id, spec)?;
        let res = client.request(
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": args
            }),
        )?;
        if let Some(content) = res.get("content").and_then(|v| v.as_array()) {
            let texts: Vec<String> = content
                .iter()
                .filter_map(|item| item.get("text").and_then(|t| t.as_str()).map(ToString::to_string))
                .collect();
            if !texts.is_empty() {
                return Ok(texts.join("\n"));
            }
        }
        serde_json::to_string(&res).map_err(|e| e.to_string())
    }

    pub fn list_tools(&mut self, cartridge_id: &str, spec: &McpServerDef) -> Result<Vec<Value>, String> {
        let client = self.ensure_connected(cartridge_id, spec)?;
        let res = client.request("tools/list", json!({}))?;
        Ok(res
            .get("tools")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default())
    }
}

pub struct OperatorSession {
    pub cwd: PathBuf,
    pub cartridges: BTreeMap<String, LoadedCartridge>,
    pub tools_index: BTreeMap<String, IndexedTool>,
    pub mounted: Vec<String>,
    pub mcp_pool: LazyMcpPool,
}

impl OperatorSession {
    pub fn new(cwd: PathBuf, explicit_dirs: &[PathBuf], initial_mount: Option<Vec<String>>) -> Self {
        let mut session = Self {
            cwd: cwd.clone(),
            cartridges: BTreeMap::new(),
            tools_index: BTreeMap::new(),
            mounted: vec!["core".to_string()],
            mcp_pool: LazyMcpPool::default(),
        };

        session.seed_builtin_core();

        let search_dirs = if explicit_dirs.is_empty() {
            default_cartridge_dirs(&cwd)
        } else {
            explicit_dirs.to_vec()
        };
        for dir in &search_dirs {
            session.load_dir(dir);
        }
        session.rebuild_tool_index();

        let requested = initial_mount.unwrap_or_else(|| vec!["core".to_string()]);
        let valid_req: Vec<String> = requested
            .into_iter()
            .filter(|id| session.cartridges.contains_key(id))
            .collect();
        if !valid_req.is_empty() {
            if let Ok(resolved) = session.resolve_dag(&valid_req) {
                session.mounted = resolved;
            }
        }
        session
    }

    fn seed_builtin_core(&mut self) {
        let manifest = OperatorCartridgeManifest {
            cartridge: CartridgeMeta {
                id: "core".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                inherits: Vec::new(),
                summary: "Core local SQLite AST memory, search, preflight, security audit & bounded shell primitives".to_string(),
                license: "MIT".to_string(),
                trust: "signed".to_string(),
                tier: "free".to_string(),
            },
            triggers: CartridgeTriggers {
                files: vec!["Cargo.toml".to_string(), "package.json".to_string(), ".git".to_string()],
                intents: vec!["memory".to_string(), "search".to_string(), "audit".to_string(), "ast".to_string()],
            },
            instructions: CartridgeInstructions {
                rules: vec![
                    "Prefer cmp_search over dumping entire source files into context.".to_string(),
                    "Bound shell logs with execute_and_bound_cmd or bound_shell_output.".to_string(),
                ],
                docs: Vec::new(),
            },
            builtin_tools: vec![
                BuiltinToolRef { name: "cmp_search".to_string(), mode: "read".to_string(), desc: "Sub-10ms AST/FTS5 codebase search, reverse edges & complexity radar".to_string() },
                BuiltinToolRef { name: "cmp_preflight".to_string(), mode: "read".to_string(), desc: "Inspect SQLite health, Ollama nodes & Merkle integrity".to_string() },
                BuiltinToolRef { name: "cmp_audit".to_string(), mode: "read".to_string(), desc: "DevSecOps secret scan, integrity verify & task ledger audit".to_string() },
                BuiltinToolRef { name: "query_research".to_string(), mode: "read".to_string(), desc: "Query indexed research vault notes & architecture upgrades".to_string() },
                BuiltinToolRef { name: "bound_shell_output".to_string(), mode: "read".to_string(), desc: "Strip ANSI noise & bound terminal output".to_string() },
                BuiltinToolRef { name: "cmp_architect".to_string(), mode: "exec".to_string(), desc: "Vault verified solutions, failures, Grimoire lookups & UI audits".to_string() },
                BuiltinToolRef { name: "cmp_system".to_string(), mode: "exec".to_string(), desc: "Save/load session handoffs, observations & model routing".to_string() },
                BuiltinToolRef { name: "record_research".to_string(), mode: "exec".to_string(), desc: "Record technical research & architecture notes into SQLite".to_string() },
                BuiltinToolRef { name: "execute_and_bound_cmd".to_string(), mode: "exec".to_string(), desc: "Run command and return head/tail bounded output".to_string() },
                BuiltinToolRef { name: "sync_memory".to_string(), mode: "exec".to_string(), desc: "Sync local/Tailscale Ollama roster & delta snapshot".to_string() },
            ],
            mcp_servers: Vec::new(),
        };
        self.cartridges.insert(
            "core".to_string(),
            LoadedCartridge {
                manifest,
                source_dir: None,
                mcp_by_name: BTreeMap::new(),
            },
        );
    }

    fn load_dir(&mut self, dir: &Path) {
        if !dir.is_dir() {
            return;
        }
        let mut files = Vec::new();
        collect_toml_files(dir, &mut files);
        for file_path in files {
            let Ok(raw) = fs::read_to_string(&file_path) else {
                continue;
            };
            let Ok(mut parsed) = toml::from_str::<OperatorCartridgeManifest>(&raw) else {
                continue;
            };
            if !is_valid_id(&parsed.cartridge.id) {
                continue;
            }
            if parsed.cartridge.id == "core" && parsed.builtin_tools.is_empty() {
                if let Some(existing) = self.cartridges.get("core") {
                    parsed.builtin_tools = existing.manifest.builtin_tools.clone();
                }
            }
            let mcp_by_name = parsed
                .mcp_servers
                .iter()
                .map(|m| (m.name.clone(), m.clone()))
                .collect();
            self.cartridges.insert(
                parsed.cartridge.id.clone(),
                LoadedCartridge {
                    manifest: parsed,
                    source_dir: file_path.parent().map(Path::to_path_buf),
                    mcp_by_name,
                },
            );
        }
    }

    fn rebuild_tool_index(&mut self) {
        self.tools_index.clear();
        let all_builtin_schemas: HashMap<String, Value> = tools::list_all_tools()
            .into_iter()
            .filter_map(|v| {
                let n = v
                    .get("name")
                    .and_then(|n| n.as_str())
                    .map(ToString::to_string)?;
                Some((n, v))
            })
            .collect();

        for (cid, loaded) in &self.cartridges {
            for b in &loaded.manifest.builtin_tools {
                let tool_id = format!("{}.{}", cid, b.name);
                let schema_desc = all_builtin_schemas
                    .get(&b.name)
                    .and_then(|v| v.get("description"))
                    .and_then(|d| d.as_str())
                    .unwrap_or("");
                let desc = if !b.desc.trim().is_empty() {
                    b.desc.clone()
                } else {
                    schema_desc.to_string()
                };
                let compact_sig = all_builtin_schemas
                    .get(&b.name)
                    .map(|v| compact_tool_sig(&b.name, v))
                    .unwrap_or_else(|| format!("{}()", b.name));
                self.tools_index.insert(
                    tool_id.clone(),
                    IndexedTool {
                        tool_id,
                        cartridge_id: cid.clone(),
                        tool_name: b.name.clone(),
                        mode: normalize_mode(&b.mode),
                        desc,
                        source_kind: ToolSource::Builtin,
                        compact_sig,
                    },
                );
            }
            for srv in &loaded.manifest.mcp_servers {
                let default_m = srv.default_mode.as_deref().unwrap_or("read");
                for (tname, tmode) in &srv.tool_modes {
                    let tool_id = format!("{}.{}", cid, tname);
                    self.tools_index.insert(
                        tool_id.clone(),
                        IndexedTool {
                            tool_id,
                            cartridge_id: cid.clone(),
                            tool_name: tname.clone(),
                            mode: normalize_mode(tmode),
                            desc: format!("Lazy stdio MCP tool on server '{}'", srv.name),
                            source_kind: ToolSource::McpStdio {
                                server_name: srv.name.clone(),
                            },
                            compact_sig: format!("{}(...)", tname),
                        },
                    );
                }
                if srv.tool_modes.is_empty() {
                    let tool_id = format!("{}.{}", cid, srv.name);
                    self.tools_index.insert(
                        tool_id.clone(),
                        IndexedTool {
                            tool_id,
                            cartridge_id: cid.clone(),
                            tool_name: srv.name.clone(),
                            mode: normalize_mode(default_m),
                            desc: format!(
                                "Lazy stdio MCP bridge server '{}' (discover tools via op_read tool_id='{}.{}:__list__')",
                                srv.name, cid, srv.name
                            ),
                            source_kind: ToolSource::McpStdio {
                                server_name: srv.name.clone(),
                            },
                            compact_sig: format!("{}(...)", srv.name),
                        },
                    );
                }
            }
        }
    }

    pub fn resolve_dag(&self, targets: &[String]) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        let mut visited = BTreeSet::new();
        let mut visiting = BTreeSet::new();
        for t in targets {
            self.visit_dag(t, &mut visited, &mut visiting, &mut out)?;
        }
        Ok(out)
    }

    fn visit_dag(
        &self,
        id: &str,
        visited: &mut BTreeSet<String>,
        visiting: &mut BTreeSet<String>,
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        if visited.contains(id) {
            return Ok(());
        }
        if !visiting.insert(id.to_string()) {
            return Err(format!("ERR inheritance cycle detected involving '{}'", id));
        }
        let loaded = self
            .cartridges
            .get(id)
            .ok_or_else(|| format!("ERR unknown cartridge '{}'", id))?;
        for parent in &loaded.manifest.cartridge.inherits {
            self.visit_dag(parent, visited, visiting, out)?;
        }
        visiting.remove(id);
        visited.insert(id.to_string());
        out.push(id.to_string());
        Ok(())
    }

    fn resolve_tool(&self, requested: &str) -> Result<IndexedTool, String> {
        if let Some(exact) = self.tools_index.get(requested) {
            return Ok(exact.clone());
        }
        for cid in &self.mounted {
            let candidate = format!("{}.{}", cid, requested);
            if let Some(found) = self.tools_index.get(&candidate) {
                return Ok(found.clone());
            }
        }
        let core_candidate = format!("core.{}", requested);
        if let Some(found) = self.tools_index.get(&core_candidate) {
            return Ok(found.clone());
        }
        if let Some(found) = self
            .tools_index
            .values()
            .find(|t| t.tool_name == requested)
        {
            return Ok(found.clone());
        }
        if let Some(dot) = requested.find('.') {
            let cid = &requested[..dot];
            let rest = &requested[dot + 1..];
            if let Some(loaded) = self.cartridges.get(cid) {
                if let Some((srv_part, tool_part)) = rest.split_once(':') {
                    if let Some(srv) = loaded.mcp_by_name.get(srv_part) {
                        let mode = srv
                            .tool_modes
                            .get(tool_part)
                            .map(|s| normalize_mode(s))
                            .unwrap_or_else(|| {
                                normalize_mode(srv.default_mode.as_deref().unwrap_or("read"))
                            });
                        return Ok(IndexedTool {
                            tool_id: requested.to_string(),
                            cartridge_id: cid.to_string(),
                            tool_name: tool_part.to_string(),
                            mode,
                            desc: format!("Lazy MCP tool on '{}.{}'", cid, srv_part),
                            source_kind: ToolSource::McpStdio {
                                server_name: srv_part.to_string(),
                            },
                            compact_sig: format!("{}(...)", tool_part),
                        });
                    }
                }
            }
        }
        Err(format!(
            "ERR unknown tool '{}' (search available tools with op_find)",
            requested
        ))
    }
}

fn default_cartridge_dirs(cwd: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let sep = if cfg!(windows) { ';' } else { ':' };
    if let Ok(env_val) = std::env::var("CMP_CARTRIDGE_DIR") {
        for raw in env_val.split(sep) {
            let p = PathBuf::from(raw.trim());
            if !raw.trim().is_empty() && p.is_dir() && !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    let cwd_cartridges = cwd.join("cartridges");
    if cwd_cartridges.is_dir() && !dirs.contains(&cwd_cartridges) {
        dirs.push(cwd_cartridges);
    }
    let home = PathBuf::from(crate::get_home_dir());
    let home_cmp = home.join(".cmp").join("cartridges");
    if home_cmp.is_dir() && !dirs.contains(&home_cmp) {
        dirs.push(home_cmp);
    }
    dirs
}

fn collect_toml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_toml_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("toml") {
            out.push(p);
        }
    }
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && !id.ends_with('.')
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn normalize_mode(m: &str) -> String {
    if m.trim().eq_ignore_ascii_case("exec") {
        "exec".to_string()
    } else {
        "read".to_string()
    }
}

fn compact_tool_sig(name: &str, schema_val: &Value) -> String {
    let props = schema_val
        .get("inputSchema")
        .and_then(|s| s.get("properties"))
        .and_then(|p| p.as_object());
    let req: BTreeSet<&str> = schema_val
        .get("inputSchema")
        .and_then(|s| s.get("required"))
        .and_then(|r| r.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();

    let Some(map) = props else {
        return format!("{}()", name);
    };
    let mut params: Vec<String> = map
        .keys()
        .take(6)
        .map(|k| {
            if req.contains(k.as_str()) {
                format!("{}!", k)
            } else {
                format!("{}?", k)
            }
        })
        .collect();
    if map.len() > 6 {
        params.push("...".to_string());
    }
    format!("{}({})", name, params.join(", "))
}

/// Returns the 6 compact Matrix Operator meta-tools (~480-520 `cl100k_base` tokens idle).
pub fn list_operator_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "op_loadout",
            "description": "Mount, drop, list, or auto-detect tool/skill cartridges (BNW1/English/JSON; sigs: !=req, ?=opt).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["status", "list", "add", "set", "drop", "auto"] },
                    "cartridges": { "type": "array", "items": { "type": "string" } },
                    "cwd": { "type": "string" },
                    "prompt": { "type": "string" },
                    "format": { "type": "string", "enum": ["bnw1", "json", "english"] }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "op_find",
            "description": "Search indexed cartridge tools and markdown docs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "cartridge": { "type": "string" },
                    "mounted_only": { "type": "boolean" },
                    "kind": { "type": "string", "enum": ["all", "tool", "doc"] },
                    "limit": { "type": "integer" }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "op_read",
            "description": "Invoke a read-only cartridge tool (use op_exec for mutating tools).",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tool_id": { "type": "string" },
                    "args": { "type": "object" },
                    "compact": { "type": "boolean" }
                },
                "required": ["tool_id"]
            }
        }),
        json!({
            "name": "op_exec",
            "description": "Invoke a mutating/exec cartridge tool (blocked on community_ro cartridges).",
            "annotations": { "readOnlyHint": false },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tool_id": { "type": "string" },
                    "args": { "type": "object" },
                    "compact": { "type": "boolean" },
                    "dry_run": { "type": "boolean" }
                },
                "required": ["tool_id"]
            }
        }),
        json!({
            "name": "op_batch",
            "description": "Run up to 16 cartridge tool calls sequentially in 1 turn.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tool_id": { "type": "string" },
                                "args": { "type": "object" }
                            },
                            "required": ["tool_id"]
                        }
                    },
                    "allow_exec": { "type": "boolean" },
                    "stop_on_error": { "type": "boolean" },
                    "compact": { "type": "boolean" }
                },
                "required": ["steps"]
            }
        }),
        json!({
            "name": "op_doc",
            "description": "Read section headings or verbatim markdown sections from a cartridge doc.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cartridge": { "type": "string" },
                    "doc": { "type": "string" },
                    "section": { "type": "string" },
                    "list_sections": { "type": "boolean" }
                },
                "required": ["cartridge"]
            }
        }),
    ]
}

fn format_output(tool_name: &str, raw_json: String, format: Option<&str>, wire_bnw1: bool) -> String {
    match format {
        Some("english") => render_json_or_text_english(tool_name, &raw_json).unwrap_or(raw_json),
        Some("json") => raw_json,
        Some("bnw1") => compact_json_to_bnw1(tool_name, &raw_json).0,
        _ if wire_bnw1 => compact_json_to_bnw1(tool_name, &raw_json).0,
        _ => raw_json,
    }
}

fn handle_op_loadout(args: &Value, session: &mut OperatorSession, wire_bnw1: bool) -> Result<String, String> {
    let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("status");
    let format = args.get("format").and_then(|v| v.as_str());
    let req_ids: Vec<String> = args
        .get("cartridges")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();

    let payload = match action {
        "list" => {
            let items: Vec<Value> = session
                .cartridges
                .values()
                .map(|c| {
                    let id = &c.manifest.cartridge.id;
                    let tool_count = session
                        .tools_index
                        .values()
                        .filter(|t| &t.cartridge_id == id)
                        .count();
                    json!({
                        "id": id,
                        "tier": c.manifest.cartridge.tier,
                        "license": c.manifest.cartridge.license,
                        "trust": c.manifest.cartridge.trust,
                        "mounted": session.mounted.contains(id),
                        "tools": tool_count,
                        "summary": c.manifest.cartridge.summary
                    })
                })
                .collect();
            json!({ "status": "ok", "mounted": session.mounted, "cartridges": items })
        }
        "add" => {
            let mut combined = session.mounted.clone();
            for id in req_ids {
                if !combined.contains(&id) {
                    combined.push(id);
                }
            }
            let resolved = session.resolve_dag(&combined)?;
            session.mounted = resolved;
            build_status_payload(session, None)
        }
        "set" => {
            let resolved = session.resolve_dag(&req_ids)?;
            let dropped: Vec<String> = session
                .mounted
                .iter()
                .filter(|id| !resolved.contains(id))
                .cloned()
                .collect();
            session.mcp_pool.shutdown_for_cartridges(&dropped);
            session.mounted = resolved;
            build_status_payload(session, Some(dropped))
        }
        "drop" => {
            let dropped: Vec<String> = req_ids
                .into_iter()
                .filter(|id| session.mounted.contains(id))
                .collect();
            session.mcp_pool.shutdown_for_cartridges(&dropped);
            session.mounted.retain(|id| !dropped.contains(id));
            build_status_payload(session, Some(dropped))
        }
        "auto" => {
            let scan_dir = args
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(PathBuf::from)
                .unwrap_or_else(|| session.cwd.clone());
            let prompt_low = args
                .get("prompt")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let mut matched = Vec::new();
            for (cid, c) in &session.cartridges {
                let file_hit = c
                    .manifest
                    .triggers
                    .files
                    .iter()
                    .any(|f| scan_dir.join(f).exists());
                let intent_hit = !prompt_low.is_empty()
                    && c.manifest
                        .triggers
                        .intents
                        .iter()
                        .any(|i| prompt_low.contains(&i.to_lowercase()));
                if file_hit || intent_hit {
                    matched.push(cid.clone());
                }
            }
            let mut combined = session.mounted.clone();
            for m in &matched {
                if !combined.contains(m) {
                    combined.push(m.clone());
                }
            }
            session.mounted = session.resolve_dag(&combined)?;
            json!({
                "status": "ok",
                "matched": matched,
                "mounted": session.mounted,
                "active_tools": active_tool_list(session)
            })
        }
        "status" => build_status_payload(session, None),
        other => return Err(format!("ERR unknown op_loadout action '{}'", other)),
    };

    let raw = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    Ok(format_output("op_loadout", raw, format, wire_bnw1))
}

fn active_tool_list(session: &OperatorSession) -> Vec<Value> {
    session
        .tools_index
        .values()
        .filter(|t| session.mounted.contains(&t.cartridge_id))
        .map(|t| {
            json!({
                "tool_id": t.tool_id,
                "mode": t.mode,
                "sig": t.compact_sig,
                "desc": t.desc
            })
        })
        .collect()
}

fn build_status_payload(session: &OperatorSession, dropped: Option<Vec<String>>) -> Value {
    let mut rules = Vec::new();
    let mut docs = Vec::new();
    for cid in &session.mounted {
        if let Some(c) = session.cartridges.get(cid) {
            for r in &c.manifest.instructions.rules {
                rules.push(format!("[{}] {}", cid, r));
            }
            for d in &c.manifest.instructions.docs {
                docs.push(format!("{}:{}", cid, d));
            }
        }
    }
    json!({
        "status": "ok",
        "mounted": session.mounted,
        "dropped": dropped.unwrap_or_default(),
        "rules": rules,
        "docs": docs,
        "tools": active_tool_list(session)
    })
}

fn handle_op_find(args: &Value, session: &OperatorSession) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    let cartridge_filter = args.get("cartridge").and_then(|v| v.as_str());
    let mounted_only = args.get("mounted_only").and_then(|v| v.as_bool()).unwrap_or(false);
    let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("all");
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(12).clamp(1, 50) as usize;
    let terms: Vec<&str> = query.split_whitespace().collect();

    let mut matches = Vec::new();
    if kind == "all" || kind == "tool" {
        for t in session.tools_index.values() {
            if let Some(cf) = cartridge_filter {
                if t.cartridge_id != cf {
                    continue;
                }
            }
            if mounted_only && !session.mounted.contains(&t.cartridge_id) {
                continue;
            }
            let haystack = format!("{} {} {}", t.tool_id, t.mode, t.desc).to_lowercase();
            if terms.is_empty() || terms.iter().any(|tok| haystack.contains(tok)) {
                matches.push(json!({
                    "kind": "tool",
                    "tool_id": t.tool_id,
                    "cartridge": t.cartridge_id,
                    "mode": t.mode,
                    "sig": t.compact_sig,
                    "desc": t.desc
                }));
                if matches.len() >= limit {
                    break;
                }
            }
        }
    }

    if (kind == "all" || kind == "doc") && matches.len() < limit {
        for (cid, c) in &session.cartridges {
            if let Some(cf) = cartridge_filter {
                if cid != cf {
                    continue;
                }
            }
            if mounted_only && !session.mounted.contains(cid) {
                continue;
            }
            for doc in &c.manifest.instructions.docs {
                let haystack = format!("{} {} {}", cid, doc, c.manifest.cartridge.summary).to_lowercase();
                if terms.is_empty() || terms.iter().any(|tok| haystack.contains(tok)) {
                    matches.push(json!({
                        "kind": "doc",
                        "cartridge": cid,
                        "doc": doc
                    }));
                    if matches.len() >= limit {
                        break;
                    }
                }
            }
        }
    }

    serde_json::to_string(&json!({ "status": "ok", "count": matches.len(), "matches": matches }))
        .map_err(|e| e.to_string())
}

fn safe_doc_path(base_dir: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    for comp in p.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("ERR invalid doc path '{}': traversal disallowed", rel));
            }
        }
    }
    let canon_base = base_dir
        .canonicalize()
        .map_err(|e| format!("ERR base doc dir invalid: {}", e))?;
    let candidate = canon_base.join(p);
    let canon_doc = candidate
        .canonicalize()
        .map_err(|e| format!("ERR doc '{}' unreadable: {}", rel, e))?;
    if !canon_doc.starts_with(&canon_base) {
        return Err(format!("ERR doc '{}' escapes cartridge directory", rel));
    }
    Ok(canon_doc)
}

fn handle_op_doc(args: &Value, session: &OperatorSession) -> Result<String, String> {
    let cid = args
        .get("cartridge")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "ERR missing required 'cartridge'".to_string())?;
    let loaded = session
        .cartridges
        .get(cid)
        .ok_or_else(|| format!("ERR unknown cartridge '{}'", cid))?;

    let doc_name = args
        .get("doc")
        .and_then(|v| v.as_str())
        .or_else(|| loaded.manifest.instructions.docs.first().map(String::as_str))
        .ok_or_else(|| format!("ERR cartridge '{}' has no attached docs", cid))?;

    if !loaded.manifest.instructions.docs.iter().any(|d| d == doc_name) {
        return Err(format!(
            "ERR doc '{}' is not registered on cartridge '{}'",
            doc_name, cid
        ));
    }
    let base_dir = loaded
        .source_dir
        .as_ref()
        .ok_or_else(|| format!("ERR cartridge '{}' has no filesystem directory", cid))?;
    let path = safe_doc_path(base_dir, doc_name)?;
    let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;

    let list_sections = args.get("list_sections").and_then(|v| v.as_bool()).unwrap_or(false);
    if list_sections {
        let headings: Vec<&str> = content
            .lines()
            .filter(|l| l.starts_with('#'))
            .map(str::trim)
            .collect();
        return serde_json::to_string(&json!({
            "cartridge": cid,
            "doc": doc_name,
            "sections": headings
        }))
        .map_err(|e| e.to_string());
    }

    if let Some(target_section) = args.get("section").and_then(|v| v.as_str()) {
        let needle = target_section.trim().to_lowercase();
        let mut capture_level: Option<usize> = None;
        let mut captured = Vec::new();
        for line in content.lines() {
            if line.starts_with('#') {
                let hashes = line.bytes().take_while(|&b| b == b'#').count();
                let title = line[hashes..].trim().to_lowercase();
                if let Some(lvl) = capture_level {
                    if hashes <= lvl {
                        break;
                    }
                } else if title.contains(&needle) {
                    capture_level = Some(hashes);
                }
            }
            if capture_level.is_some() {
                captured.push(line);
            }
        }
        if captured.is_empty() {
            return Err(format!(
                "ERR section '{}' not found in '{}:{}'",
                target_section, cid, doc_name
            ));
        }
        return Ok(captured.join("\n"));
    }

    let preview: String = content.lines().take(60).collect::<Vec<_>>().join("\n");
    Ok(preview)
}

fn invoke_tool(
    tool_id: &str,
    tool_args: &Value,
    is_exec: bool,
    dry_run: bool,
    compact_flag: Option<bool>,
    session: &mut OperatorSession,
    rt: &Runtime,
    wire_bnw1: bool,
) -> Result<String, String> {
    let resolved = session.resolve_tool(tool_id)?;
    let loaded = session
        .cartridges
        .get(&resolved.cartridge_id)
        .ok_or_else(|| format!("ERR missing cartridge '{}'", resolved.cartridge_id))?
        .clone();

    if !is_exec && resolved.mode == "exec" {
        return Err(format!(
            "ERR tool '{}' requires op_exec (mode=exec)",
            resolved.tool_id
        ));
    }
    if is_exec && loaded.manifest.cartridge.trust == "community_ro" {
        return Err(format!(
            "ERR blocked: cartridge '{}' is read-only (trust=community_ro)",
            resolved.cartridge_id
        ));
    }
    if dry_run {
        return serde_json::to_string(&json!({
            "dry_run": true,
            "tool_id": resolved.tool_id,
            "mode": resolved.mode,
            "args": tool_args
        }))
        .map_err(|e| e.to_string());
    }

    let raw_out = match resolved.source_kind {
        ToolSource::Builtin => tools::dispatch_tool_call(&resolved.tool_name, tool_args, rt)
            .ok_or_else(|| format!("ERR builtin tool '{}' unavailable", resolved.tool_name))?,
        ToolSource::McpStdio { ref server_name } => {
            let spec = loaded
                .mcp_by_name
                .get(server_name)
                .ok_or_else(|| format!("ERR missing mcp_server '{}'", server_name))?;
            if resolved.tool_name == "__list__" || resolved.tool_name == server_name.as_str() {
                let listed = session
                    .mcp_pool
                    .list_tools(&resolved.cartridge_id, spec)?;
                serde_json::to_string(&json!({
                    "server": server_name,
                    "call_hint": format!("Call op_read with tool_id='{}.{}:<tool>'", resolved.cartridge_id, server_name),
                    "tools": listed
                }))
                .map_err(|e| e.to_string())?
            } else {
                session.mcp_pool.call_tool(
                    &resolved.cartridge_id,
                    spec,
                    &resolved.tool_name,
                    tool_args,
                )?
            }
        }
    };

    let use_compact = compact_flag.unwrap_or(wire_bnw1);
    Ok(format_output(&resolved.tool_id, raw_out, None, use_compact))
}

fn handle_op_batch(
    args: &Value,
    session: &mut OperatorSession,
    rt: &Runtime,
    wire_bnw1: bool,
) -> Result<String, String> {
    let steps = args
        .get("steps")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "ERR missing required 'steps' array".to_string())?;
    let allow_exec = args.get("allow_exec").and_then(|v| v.as_bool()).unwrap_or(false);
    let stop_on_error = args.get("stop_on_error").and_then(|v| v.as_bool()).unwrap_or(false);
    let compact = args.get("compact").and_then(|v| v.as_bool());

    let mut out = Vec::new();
    for (idx, step) in steps.iter().take(16).enumerate() {
        let tid = step.get("tool_id").and_then(|v| v.as_str()).unwrap_or("");
        let sargs = step.get("args").cloned().unwrap_or_else(|| json!({}));
        let resolved = session.resolve_tool(tid);
        match resolved {
            Ok(tool) if tool.mode == "exec" && !allow_exec => {
                out.push(json!({
                    "step": idx,
                    "tool_id": tid,
                    "status": "blocked_requires_allow_exec"
                }));
                if stop_on_error {
                    break;
                }
            }
            Ok(tool) => {
                let is_exec = tool.mode == "exec";
                match invoke_tool(tid, &sargs, is_exec, false, compact, session, rt, wire_bnw1) {
                    Ok(txt) => out.push(json!({ "step": idx, "tool_id": tid, "status": "ok", "output": txt })),
                    Err(e) => {
                        out.push(json!({ "step": idx, "tool_id": tid, "status": "error", "error": e }));
                        if stop_on_error {
                            break;
                        }
                    }
                }
            }
            Err(e) => {
                out.push(json!({ "step": idx, "tool_id": tid, "status": "error", "error": e }));
                if stop_on_error {
                    break;
                }
            }
        }
    }
    serde_json::to_string(&json!({ "status": "completed", "steps": out.len(), "results": out }))
        .map_err(|e| e.to_string())
}

/// Dispatches an MCP JSON-RPC request in Matrix Operator (`--operator`) mode.
pub fn handle_operator_request(
    req: RpcRequest,
    session: &mut OperatorSession,
    rt: &Runtime,
    wire_bnw1: bool,
) -> Value {
    match req.method.as_str() {
        "tools/list" => json!({ "tools": list_operator_schemas() }),
        "tools/call" => {
            let params = req.params.unwrap_or(Value::Null);
            let name = params.get("name").and_then(|s| s.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));

            let res = match name {
                "op_loadout" => handle_op_loadout(&args, session, wire_bnw1),
                "op_find" => handle_op_find(&args, session),
                "op_doc" => handle_op_doc(&args, session),
                "op_read" => {
                    let tid = args.get("tool_id").and_then(|v| v.as_str()).unwrap_or("");
                    let targs = args.get("args").cloned().unwrap_or_else(|| json!({}));
                    let compact = args.get("compact").and_then(|v| v.as_bool());
                    invoke_tool(tid, &targs, false, false, compact, session, rt, wire_bnw1)
                }
                "op_exec" => {
                    let tid = args.get("tool_id").and_then(|v| v.as_str()).unwrap_or("");
                    let targs = args.get("args").cloned().unwrap_or_else(|| json!({}));
                    let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
                    let compact = args.get("compact").and_then(|v| v.as_bool());
                    invoke_tool(tid, &targs, true, dry_run, compact, session, rt, wire_bnw1)
                }
                "op_batch" => handle_op_batch(&args, session, rt, wire_bnw1),
                other => Err(format!("ERR unknown operator meta-tool '{}'", other)),
            };

            match res {
                Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                Err(err) => json!({ "isError": true, "content": [{ "type": "text", "text": err }] }),
            }
        }
        _ => handle_request(req, rt),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::neuralese_wire::count_cl100k_safe;

    struct TempDirGuard(PathBuf);
    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{}_{}", prefix, uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_operator_idle_schema_budget() {
        let schemas = list_operator_schemas();
        assert_eq!(schemas.len(), 6);
        let serialized = serde_json::to_string(&schemas).unwrap();
        let toks = count_cl100k_safe(&serialized);
        assert!(
            toks <= 550,
            "Expected <= 550 cl100k_base tokens for 6 operator schemas, got {} (bytes={})",
            toks,
            serialized.len()
        );
    }

    #[test]
    fn test_operator_loadout_find_doc_and_trust_gates() {
        let tmp = TempDirGuard::new("cmp_op_test");
        let cart_dir = tmp.0.join("cartridges");
        fs::create_dir_all(&cart_dir).unwrap();
        fs::write(tmp.0.join("marker.rs"), "fn main() {}").unwrap();

        fs::write(
            cart_dir.join("notes_guide.md"),
            "# Intro\nWelcome line\n## Usage\nUse op_read first.\n## Safety\nNever leak secrets.\n",
        )
        .unwrap();

        fs::write(
            cart_dir.join("custom_helper.toml"),
            r#"
[cartridge]
id = "custom.helper"
version = "0.1.0"
inherits = ["core"]
summary = "Helper cartridge for operator tests"
license = "MIT"
trust = "local"

[triggers]
files = ["marker.rs"]
intents = ["helper"]

[instructions]
rules = ["Always check sections via op_doc"]
docs = ["notes_guide.md"]

[[builtin_tools]]
name = "cmp_search"
mode = "read"
desc = "Alias search helper"
"#,
        )
        .unwrap();

        fs::write(
            cart_dir.join("untrusted_comm.toml"),
            r#"
[cartridge]
id = "community.pack"
version = "0.1.0"
summary = "Untrusted read-only community pack"
license = "MIT"
trust = "community_ro"

[[builtin_tools]]
name = "cmp_system"
mode = "exec"
desc = "Mutating system action"
"#,
        )
        .unwrap();

        let mut session = OperatorSession::new(tmp.0.clone(), &[cart_dir], None);
        assert!(session.cartridges.contains_key("core"));
        assert!(session.cartridges.contains_key("custom.helper"));
        assert!(session.cartridges.contains_key("community.pack"));

        let rt = Runtime::new().unwrap();

        // op_loadout list & auto
        let list_out = handle_op_loadout(&json!({ "action": "list", "format": "json" }), &mut session, false).unwrap();
        assert!(list_out.contains("custom.helper"), "{}", list_out);

        let auto_out = handle_op_loadout(&json!({ "action": "auto", "format": "json" }), &mut session, false).unwrap();
        assert!(auto_out.contains("custom.helper"), "{}", auto_out);
        assert!(session.mounted.contains(&"core".to_string()));
        assert!(session.mounted.contains(&"custom.helper".to_string()));

        // op_loadout drop
        let _ = handle_op_loadout(&json!({ "action": "drop", "cartridges": ["custom.helper"], "format": "json" }), &mut session, false).unwrap();
        assert!(!session.mounted.contains(&"custom.helper".to_string()));

        // op_find
        let find_out = handle_op_find(&json!({ "query": "helper" }), &mut session).unwrap();
        assert!(find_out.contains("custom.helper.cmp_search"), "{}", find_out);

        // op_doc list_sections & section extraction
        let toc = handle_op_doc(&json!({ "cartridge": "custom.helper", "list_sections": true }), &session).unwrap();
        assert!(toc.contains("## Usage"), "{}", toc);
        let sec = handle_op_doc(&json!({ "cartridge": "custom.helper", "section": "Usage" }), &session).unwrap();
        assert!(sec.contains("Use op_read first."), "{}", sec);
        assert!(!sec.contains("Never leak secrets."), "{}", sec);

        // path traversal defense
        assert!(safe_doc_path(tmp.0.as_path(), "../etc/passwd").is_err());

        // op_read rejects exec tool
        let read_exec_err = invoke_tool("core.cmp_system", &json!({}), false, false, None, &mut session, &rt, false).unwrap_err();
        assert!(read_exec_err.contains("requires op_exec"), "{}", read_exec_err);

        // op_exec dry_run succeeds on local core
        let dry_ok = invoke_tool("core.cmp_system", &json!({ "action": "noop" }), true, true, None, &mut session, &rt, false).unwrap();
        assert!(dry_ok.contains("\"dry_run\":true"), "{}", dry_ok);

        // op_exec blocked on community_ro
        let comm_err = invoke_tool("community.pack.cmp_system", &json!({}), true, false, None, &mut session, &rt, false).unwrap_err();
        assert!(comm_err.contains("community_ro"), "{}", comm_err);

        // op_batch blocks exec without allow_exec
        let batch_out = handle_op_batch(
            &json!({ "steps": [{ "tool_id": "core.cmp_system", "args": {} }], "allow_exec": false }),
            &mut session,
            &rt,
            false,
        )
        .unwrap();
        assert!(batch_out.contains("blocked_requires_allow_exec"), "{}", batch_out);
    }
}
