use std::io::{self, BufRead, Write};
use std::path::Path;
use serde_json::{json, Value};
use tokio::runtime::Runtime;
use tracing::info;
use codememory_prime::protocol::handlers::{RpcRequest, handle_request};

fn code_mode_schemas() -> Vec<Value> {
    vec![
        json!({
            "name": "cmp_discover",
            "description": "Search available CodeMemoryPrime tools and actions on demand to avoid full schema prompt bloat.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Keyword(s) matching tool name, description, or action." },
                    "limit": { "type": "integer", "description": "Max tools to return (default 8)." }
                }
            }
        }),
        json!({
            "name": "cmp_batch",
            "description": "Execute up to 32 CodeMemoryPrime tool steps in a single round-trip. Mutating calls require allow_mutating=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "steps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tool": { "type": "string" },
                                "arguments": { "type": "object" }
                            },
                            "required": ["tool"]
                        }
                    },
                    "allow_mutating": { "type": "boolean" },
                    "dry_run": { "type": "boolean" },
                    "stop_on_error": { "type": "boolean" }
                },
                "required": ["steps"]
            }
        }),
    ]
}

fn is_mutating_step(tool: &str, args: &Value) -> bool {
    let tool_low = tool.to_lowercase();
    let action_low = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_lowercase();
    let mutating = ["delete", "clear", "write", "reset", "prune", "purge", "remove", "clean_stale"];
    mutating
        .iter()
        .any(|kw| tool_low.contains(kw) || action_low.contains(kw))
}

fn handle_code_mode_request(req: RpcRequest, rt: &Runtime, wire_bnw1: bool) -> Value {
    match req.method.as_str() {
        "tools/list" => json!({ "tools": code_mode_schemas() }),
        "tools/call" => {
            let params = req.params.unwrap_or(Value::Null);
            let name = params.get("name").and_then(|s| s.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let req_format = args
                .get("format")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_ascii_lowercase());

            let raw_text = match name {
                "cmp_discover" => {
                    let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                    let tokens: Vec<&str> = query.split_whitespace().collect();
                    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(8).min(50) as usize;

                    let all = codememory_prime::tools::list_all_tools();
                    let mut matches: Vec<Value> = all
                        .into_iter()
                        .filter(|t| {
                            if tokens.is_empty() {
                                return true;
                            }
                            let text = t.to_string().to_lowercase();
                            tokens.iter().any(|tok| text.contains(tok))
                        })
                        .take(limit)
                        .collect();

                    if matches.is_empty() {
                        matches = codememory_prime::tools::list_all_tools().into_iter().take(limit).collect();
                    }
                    json!({ "status": "success", "matched_count": matches.len(), "tools": matches }).to_string()
                }
                "cmp_batch" => {
                    let allow_mutating = args.get("allow_mutating").and_then(|v| v.as_bool()).unwrap_or(false);
                    let dry_run = args.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
                    let stop_on_error = args.get("stop_on_error").and_then(|v| v.as_bool()).unwrap_or(false);
                    let steps = args.get("steps").and_then(|v| v.as_array()).cloned().unwrap_or_default();

                    let mut results = Vec::new();
                    for (idx, step) in steps.iter().take(32).enumerate() {
                        let tool = step.get("tool").and_then(|v| v.as_str()).unwrap_or("");
                        let step_args = step.get("arguments").cloned().unwrap_or_else(|| json!({}));

                        if tool == "cmp_batch" {
                            results.push(json!({ "step": idx, "tool": tool, "status": "blocked", "reason": "Recursive cmp_batch calls are disallowed" }));
                            if stop_on_error { break; }
                            continue;
                        }
                        if is_mutating_step(tool, &step_args) && !allow_mutating {
                            results.push(json!({
                                "step": idx,
                                "tool": tool,
                                "status": "blocked_requires_approval",
                                "requiresApproval": true,
                                "reason": "Pass allow_mutating=true to run mutating tools in cmp_batch"
                            }));
                            if stop_on_error { break; }
                            continue;
                        }
                        if dry_run {
                            results.push(json!({ "step": idx, "tool": tool, "status": "dry_run_ok" }));
                            continue;
                        }
                        match codememory_prime::tools::dispatch_tool_call(tool, &step_args, rt) {
                            Some(out) => results.push(json!({ "step": idx, "tool": tool, "status": "ok", "output": out })),
                            None => {
                                results.push(json!({ "step": idx, "tool": tool, "status": "error", "error": format!("Unknown tool '{}'", tool) }));
                                if stop_on_error { break; }
                            }
                        }
                    }
                    json!({ "status": "completed", "steps_run": results.len(), "results": results }).to_string()
                }
                _ => return handle_request(RpcRequest {
                    jsonrpc: req.jsonrpc,
                    id: req.id,
                    method: "tools/call".to_string(),
                    params: Some(params),
                }, rt),
            };

            let result_text = match req_format.as_deref() {
                Some("english" | "rae1" | "audit") => {
                    codememory_prime::neuralese_wire::render_json_or_text_english(name, &raw_text)
                        .unwrap_or(raw_text)
                }
                Some("json") => raw_text,
                Some("bnw1" | "neuralese" | "n1") => {
                    codememory_prime::neuralese_wire::compact_json_to_bnw1(name, &raw_text).0
                }
                _ if wire_bnw1 => {
                    codememory_prime::neuralese_wire::compact_json_to_bnw1(name, &raw_text).0
                }
                _ => raw_text,
            };

            json!({
                "content": [{ "type": "text", "text": result_text }]
            })
        }
        _ => handle_request(req, rt),
    }
}

fn handle_wire_cli(args: &[String]) {
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("help");
    let as_json = args.iter().any(|a| a == "--json");
    let key = args
        .windows(2)
        .find(|w| w[0] == "--key")
        .map(|w| w[1].as_bytes().to_vec());

    match sub {
        "audit" => {
            let Some(file_path) = args.get(3).filter(|a| !a.starts_with("--")) else {
                eprintln!("Usage: cmp wire audit <FILE> [--key KEY] [--json]");
                std::process::exit(1);
            };
            let bytes = match std::fs::read(file_path) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("Failed reading '{}': {}", file_path, e);
                    std::process::exit(1);
                }
            };
            match codememory_prime::neuralese_wire::audit_wire_bytes_or_text(&bytes, key.as_deref()) {
                Ok(rep) => {
                    if as_json {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
                    } else {
                        print!("{}", rep.english);
                        println!(
                            "\n--- Parity: BF30={} BNW1={} RAE1={} IR_BLAKE3={} Provenance={:?} ---",
                            rep.roundtrip_bf30_ok,
                            rep.roundtrip_bnw1_ok,
                            rep.roundtrip_rae1_ok,
                            rep.ir_blake3,
                            rep.provenance_status
                        );
                    }
                }
                Err(e) => {
                    eprintln!("Audit error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "export-delta" => {
            let Some(out_path) = args.get(3).filter(|a| !a.starts_with("--")) else {
                eprintln!("Usage: cmp wire export-delta <OUT.bf30> [--device NAME] [--key KEY] [--json]");
                std::process::exit(1);
            };
            let device = args
                .windows(2)
                .find(|w| w[0] == "--device")
                .map(|w| w[1].clone())
                .unwrap_or_else(|| "local-node".to_string());
            let db_path = codememory_prime::get_db_path();
            let conn = match codememory_prime::db::open_db(&db_path) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("Failed opening DB '{}': {}", db_path, e);
                    std::process::exit(1);
                }
            };
            match codememory_prime::mesh_sync::export_memory_delta_bf30(&conn, &device, key.as_deref()) {
                Ok(blob) => {
                    if let Err(e) = std::fs::write(out_path, &blob) {
                        eprintln!("Failed writing '{}': {}", out_path, e);
                        std::process::exit(1);
                    }
                    if as_json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": true,
                                "out_path": out_path,
                                "bytes": blob.len(),
                                "device": device,
                                "signed": key.is_some()
                            }))
                            .unwrap_or_default()
                        );
                    } else {
                        println!("Exported BF30 memory delta ({} bytes) to {}", blob.len(), out_path);
                    }
                }
                Err(e) => {
                    eprintln!("Export failed: {}", e);
                    std::process::exit(1);
                }
            }
        }
        _ => {
            println!("CMP Neuralese Wire Commands:");
            println!("  cmp wire audit <FILE> [--key KEY] [--json]");
            println!("  cmp wire export-delta <OUT.bf30> [--device NAME] [--key KEY] [--json]");
        }
    }
}

fn run_home_audit(workspace: &str, json_mode: bool) {
    let ws = Path::new(workspace);
    let root_agents = ws.join("AGENTS.md").is_file();
    let home = std::env::var("HOME").unwrap_or_default();
    let home_path = Path::new(&home);

    let claude_json = home_path.join(".claude.json");
    let claude_settings = home_path.join(".claude/settings.json");
    let codex_cfg = home_path.join(".codex/config.toml");

    let claude_settings_txt = std::fs::read_to_string(&claude_settings).unwrap_or_default();
    let env_add_dirs = std::env::var("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD")
        .ok()
        .filter(|v| !v.is_empty());
    let has_add_dir_rule_flag = env_add_dirs.as_deref() == Some("1")
        || claude_settings_txt.contains("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD");

    let mut repos_checked = Vec::new();
    if let Ok(entries) = std::fs::read_dir(ws) {
        let mut names: Vec<_> = entries.flatten().filter(|e| e.path().is_dir()).collect();
        names.sort_by_key(|e| e.file_name());
        for entry in names {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let p = entry.path();
            if p.join(".git").exists() {
                let instr: Vec<&str> = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"]
                    .into_iter()
                    .filter(|f| p.join(f).is_file())
                    .collect();
                repos_checked.push(json!({
                    "repo": name,
                    "instruction_files": instr
                }));
            }
        }
    }

    let report = json!({
        "workspace": ws.display().to_string(),
        "root_agents_md_present": root_agents,
        "claude_json_present": claude_json.is_file(),
        "claude_settings_present": claude_settings.is_file(),
        "claude_additional_dir_md_enabled": has_add_dir_rule_flag,
        "codex_config_present": codex_cfg.is_file(),
        "git_repos_scanned": repos_checked.len(),
        "repos": repos_checked,
        "recommendations": if !has_add_dir_rule_flag {
            vec!["Set CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1 with --add-dir when launching Claude Code across multiple sibling repos under the Home Repo."]
        } else {
            Vec::<&str>::new()
        }
    });

    if json_mode {
        codememory_prime::broken_pipe::write_stdout_line(
            &serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    } else {
        println!("=== Sovereign Home Repo Instruction Audit ===");
        println!("Workspace:             {}", ws.display());
        println!("Root AGENTS.md:        {}", root_agents);
        println!("Claude add-dir MD=1:   {}", has_add_dir_rule_flag);
        println!("Codex config present:  {}", codex_cfg.is_file());
        println!("Git repos discovered:  {}", repos_checked.len());
    }
}

fn find_runtime_bin(name: &str, fallbacks: &[&str]) -> Option<String> {
    if let Ok(out) = std::process::Command::new("which").arg(name).output() {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() && Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    for raw in fallbacks {
        let expanded = raw.replace("$HOME", &home);
        if Path::new(&expanded).is_file() {
            return Some(expanded);
        }
    }
    None
}

fn run_runtime_audit(json_mode: bool) {
    let home = std::env::var("HOME").unwrap_or_default();
    let herdr_bin = find_runtime_bin("herdr", &["$HOME/.local/bin/herdr", "/usr/local/bin/herdr"]);
    let herdr_sock_default = format!("{}/.config/herdr/herdr.sock", home);
    let herdr_status_txt = herdr_bin
        .as_ref()
        .and_then(|bin| std::process::Command::new(bin).arg("status").output().ok())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let herdr_running = herdr_status_txt.contains("status: running")
        || Path::new(&herdr_sock_default).exists();

    let chromium_path = find_runtime_bin("chromium", &["/usr/bin/chromium", "/usr/bin/chromium-browser"])
        .or_else(|| find_runtime_bin("google-chrome", &["/usr/bin/google-chrome"]));
    let npx_path = find_runtime_bin(
        "npx",
        &[
            "$HOME/.local/share/mise/installs/node/latest/bin/npx",
            "/usr/bin/npx",
            "/usr/local/bin/npx",
        ],
    );
    let chrome_exe = chromium_path
        .clone()
        .unwrap_or_else(|| "/usr/bin/chromium".to_string());
    let chrome_args = vec![
        "-y".to_string(),
        "chrome-devtools-mcp@latest".to_string(),
        "--isolated".to_string(),
        format!("--executablePath={}", chrome_exe),
    ];

    let report = json!({
        "herdr": {
            "installed": herdr_bin.is_some(),
            "binary_path": herdr_bin,
            "server_running": herdr_running,
            "socket_path": if Path::new(&herdr_sock_default).exists() { Some(herdr_sock_default) } else { None },
        },
        "chrome_devtools_mcp": {
            "ready": chromium_path.is_some() && npx_path.is_some(),
            "chromium_path": chromium_path,
            "npx_path": npx_path,
            "command": npx_path.clone().unwrap_or_else(|| "npx".to_string()),
            "args": chrome_args
        }
    });

    if json_mode {
        codememory_prime::broken_pipe::write_stdout_line(
            &serde_json::to_string_pretty(&report).unwrap_or_default(),
        );
    } else {
        println!("=== Sovereign Runtime Interop (herdr + chrome-devtools-mcp) ===");
        println!("Herdr Installed / Running: {} / {}", report["herdr"]["installed"], report["herdr"]["server_running"]);
        println!("Chrome DevTools MCP Ready: {} ({})", report["chrome_devtools_mcp"]["ready"], chrome_exe);
    }
}

fn main() {
    codememory_prime::broken_pipe::install_broken_pipe_guard();
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
        
    info!("Starting CodeMemoryPrime (CMP) server");

    let rt = match Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[CMP Error] Failed to initialize async runtime: {}", e);
            return;
        }
    };

    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        match args[1].as_str() {
            "install" | "--install" | "setup" | "--setup" => {
                codememory_prime::installer::handle_install(&args);
                return;
            }
            "status" | "--status" => {
                codememory_prime::installer::handle_status();
                return;
            }
            "hook" | "--hook" => {
                let subcmd = args.get(2).map(|s| s.as_str()).unwrap_or("run");
                let repo = args.get(3).map(|s| s.as_str()).unwrap_or(".");
                match subcmd {
                    "install" => match codememory_prime::installer::install_git_hook(repo) {
                        Ok(p) => println!("✔ [CMP Hook] Successfully installed native pre-commit hook at {}", p.display()),
                        Err(e) => {
                            eprintln!("❌ [CMP Hook Error] {}", e);
                            std::process::exit(1);
                        }
                    },
                    "pre-commit" | "run" => match codememory_prime::installer::run_pre_commit_audit(repo) {
                        Ok(_) => std::process::exit(0),
                        Err(_) => std::process::exit(1),
                    },
                    other => {
                        eprintln!("Unknown hook command: '{}'. Use 'cmp hook install' or 'cmp hook pre-commit'.", other);
                        std::process::exit(1);
                    }
                }
                return;
            }
            "preflight" | "--preflight" | "cmp_preflight" => {
                println!("{}", codememory_prime::tools::run_preflight_audit(&rt));
                return;
            }
            "sync" | "--sync" | "sync_memory" | "sync-memory" => {
                let ep = args.get(2).map(|s| s.as_str());
                println!("{}", codememory_prime::tools::run_sync_memory(ep, &rt));
                return;
            }
            "research" | "--research" => {
                let keyword = args.get(2).map(|s| s.as_str()).unwrap_or("");
                let db_path = codememory_prime::get_db_path();
                if let Ok(conn) = codememory_prime::db::open_db(&db_path) {
                    match codememory_prime::research_vault::query_research(&conn, "all", keyword, 10) {
                        Ok(recs) => {
                            if recs.is_empty() {
                                println!("No research records found.");
                            } else {
                                println!("=== Research & Video Records ({}) ===", recs.len());
                                for r in recs {
                                    println!("\n• [{}] {}", r.title, r.media_url);
                                    println!("  Project: {} | Type: {} | Date: {}", r.target_project, r.media_type, r.created_at);
                                    println!("  Takeaways: {}", r.key_takeaways);
                                    println!("  Upgrades:  {}", r.proposed_upgrades);
                                }
                            }
                        }
                        Err(e) => eprintln!("Error querying research: {}", e),
                    }
                }
                return;
            }
            "--help" | "-h" => {
                println!("CodeMemoryPrime (CMP) - Unified Codebase Memory & Intelligence Engine");
                println!("\nUsage:");
                println!("  cmp                      Start MCP stdio JSON-RPC server (default)");
                println!("  cmp --operator           Start 6-tool zero-FUSE Matrix Operator MCP gateway (~480-520 idle tokens)");
                println!("  cmp --code-mode          Start 2-tool Code Mode MCP gateway (cmp_discover + cmp_batch)");
                println!("  cmp home-audit [--json]  Read-only Home Repo cross-repo rule loading audit");
                println!("  cmp runtime [--json]     Inspect herdr detached fleet & isolated chrome-devtools-mcp");
                println!("  cmp serve                Start MCP stdio JSON-RPC server (explicit)");
                println!("  cmp install [--all]      Auto-detect and configure Claude, Cursor, Windsurf, VS Code & Antigravity");
                println!("  cmp status               Inspect installed binary, SQLite DB, Grimoire contracts & IDE wiring");
                println!("  cmp preflight            Run full system preflight audit");
                println!("  cmp sync-memory [URL]    Sync GPU roster and export local delta snapshot");
                println!("  cmp research [KEYWORD]   Query recorded video analyses & architecture upgrades");
                println!("  cmp wire <audit|export-delta>  Audit BF30/BNW1/RAE1 wire files or export BF30 delta");
                println!("\nNote: Automated multi-device cloud sync (Cloudflare R2, Tailscale daemon) is in CodeMemoryPrime-Pro (`cmp-pro`).");
                return;
            }
            "wire" | "--wire-cli" => {
                handle_wire_cli(&args);
                return;
            }
            "home-audit" | "--home-audit" => {
                let json_mode = args.iter().any(|a| a == "--json");
                let workspace = args
                    .windows(2)
                    .find(|w| w[0] == "--workspace")
                    .map(|w| w[1].as_str())
                    .unwrap_or(".");
                run_home_audit(workspace, json_mode);
                return;
            }
            "runtime" | "--runtime" => {
                let json_mode = args.iter().any(|a| a == "--json");
                run_runtime_audit(json_mode);
                return;
            }
            "serve" | "--serve" => {
                // Proceed to start the MCP stdio JSON-RPC server below
            }
            _ => {}
        }
    }

    let operator_mode = args.iter().any(|a| a == "--operator")
        || std::env::var("CMP_MODE")
            .map(|v| v.eq_ignore_ascii_case("operator"))
            .unwrap_or(false);
    let code_mode = !operator_mode
        && (args.iter().any(|a| a == "--code-mode")
            || std::env::var("CMP_MODE")
                .map(|v| v.eq_ignore_ascii_case("code_mode"))
                .unwrap_or(false));
    let wire_arg = args
        .windows(2)
        .find(|w| w[0] == "--wire")
        .map(|w| w[1].to_ascii_lowercase())
        .or_else(|| std::env::var("CMP_WIRE_FORMAT").ok().map(|v| v.trim().to_ascii_lowercase()));
    let wire_bnw1 = match wire_arg.as_deref() {
        Some("json") => false,
        Some("bnw1" | "neuralese" | "n1") => true,
        _ => code_mode,
    };

    let mut cartridge_dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut initial_mount: Option<Vec<String>> = None;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--cartridge-dir" {
            if let Some(dir) = args.get(i + 1) {
                cartridge_dirs.push(std::path::PathBuf::from(dir));
                i += 2;
                continue;
            }
        } else if args[i] == "--mount" {
            if let Some(list) = args.get(i + 1) {
                let ids: Vec<String> = list
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if !ids.is_empty() {
                    initial_mount = Some(ids);
                }
                i += 2;
                continue;
            }
        }
        i += 1;
    }

    let mut operator_session = if operator_mode {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        Some(codememory_prime::operator::OperatorSession::new(
            cwd,
            &cartridge_dirs,
            initial_mount,
        ))
    } else {
        None
    };

    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let reader = stdin.lock();

    for line in reader.lines() {
        if let Ok(line_str) = line {
            if line_str.trim().is_empty() { continue; }
            if let Ok(req) = serde_json::from_str::<RpcRequest>(&line_str) {
                // If the request has no 'id', it is a Notification per JSON-RPC 2.0 spec. Do NOT reply.
                if req.id.is_none() || req.id == Some(Value::Null) {
                    if let Some(ref mut op_sess) = operator_session {
                        let _ = codememory_prime::operator::handle_operator_request(req, op_sess, &rt, wire_bnw1);
                    } else if code_mode {
                        let _ = handle_code_mode_request(req, &rt, wire_bnw1);
                    } else {
                        let _ = handle_request(req, &rt);
                    }
                    continue;
                }

                let id = req.id.clone().unwrap_or(Value::Null);
                let result = if let Some(ref mut op_sess) = operator_session {
                    codememory_prime::operator::handle_operator_request(req, op_sess, &rt, wire_bnw1)
                } else if code_mode {
                    handle_code_mode_request(req, &rt, wire_bnw1)
                } else {
                    handle_request(req, &rt)
                };
                
                let is_error = result.get("error").is_some();
                let res = if is_error {
                    let err_obj = result.get("error").cloned().unwrap_or_else(|| json!({"code": -32601, "message": "Method not found"}));
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": if err_obj.is_object() { err_obj } else { json!({"code": -32603, "message": err_obj.to_string()}) }
                    })
                } else {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": result
                    })
                };

                if let Ok(out) = serde_json::to_string(&res) {
                    let _ = writeln!(stdout, "{}", out);
                    let _ = stdout.flush();
                }
            }
        }
    }
}
