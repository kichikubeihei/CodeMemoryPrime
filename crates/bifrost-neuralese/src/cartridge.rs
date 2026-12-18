use crate::error::ProtocolError;
use crate::ir::{
    CartridgeEntry, CartridgeLoadout, Envelope, Frame, FrameBody, FrameKind, MemoryEntry,
    MemoryKind, ParamSig, RuleEntry, RuleKind, Severity, ToolMode, ToolSig, TrustTier,
    VerifierEntry, VerifierKind,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

#[derive(Debug, Deserialize)]
struct RawTomlManifest {
    cartridge: RawCartridgeMeta,
    #[serde(default)]
    triggers: RawTriggers,
    #[serde(default)]
    instructions: RawInstructions,
    #[serde(default)]
    cli_tools: Vec<RawCliTool>,
    #[serde(default)]
    builtin_tools: Vec<RawBuiltinTool>,
    #[serde(default)]
    verifiers: Vec<RawVerifier>,
    #[serde(default)]
    memory: Vec<RawMemory>,
}

#[derive(Debug, Deserialize)]
struct RawCartridgeMeta {
    id: String,
    #[serde(default = "default_version")]
    version: String,
    #[serde(default)]
    inherits: Vec<String>,
    #[serde(default)]
    trust: Option<String>,
}

fn default_version() -> String {
    "0.1.0".to_string()
}

#[derive(Debug, Default, Deserialize)]
struct RawTriggers {
    #[serde(default)]
    dep_versions: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawInstructions {
    #[serde(default)]
    rules: Vec<String>,
    #[serde(default)]
    prefer: Vec<String>,
    #[serde(default)]
    forbid: Vec<String>,
    #[serde(default)]
    require: Vec<String>,
    #[serde(default)]
    steps: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawCliTool {
    name: String,
    #[serde(default = "default_read")]
    mode: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    args: BTreeMap<String, RawToolArg>,
}

#[derive(Debug, Deserialize)]
struct RawToolArg {
    #[serde(rename = "type", default = "default_str_type")]
    arg_type: String,
    #[serde(default)]
    opt: bool,
    #[serde(default)]
    default: Option<toml::Value>,
}

#[derive(Debug, Deserialize)]
struct RawBuiltinTool {
    name: String,
    #[serde(default = "default_read")]
    mode: String,
    #[serde(default)]
    desc: String,
}

#[derive(Debug, Deserialize)]
struct RawVerifier {
    name: String,
    kind: String,
    #[serde(default)]
    glob: String,
    #[serde(default)]
    pattern: String,
    #[serde(default = "default_error_sev")]
    severity: String,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize)]
struct RawMemory {
    kind: String,
    key: String,
    summary: String,
}

fn default_read() -> String {
    "read".to_string()
}

fn default_str_type() -> String {
    "str".to_string()
}

fn default_error_sev() -> String {
    "error".to_string()
}

/// Parses a `cartridge-lab` or `CodeMemoryPrime-Pro` `.toml` cartridge into a canonical `CartridgeEntry`.
pub fn load_cartridge_toml(path: &Path) -> Result<CartridgeEntry, ProtocolError> {
    let raw_text = fs::read_to_string(path)?;
    let parsed: RawTomlManifest = toml::from_str(&raw_text)?;

    let trust = match parsed.cartridge.trust.as_deref() {
        Some("verified") | Some("Verified") => TrustTier::Verified,
        Some("community_ro") | Some("CommunityRo") => TrustTier::CommunityRo,
        _ => TrustTier::Local,
    };

    let mut rules = Vec::new();
    let mut r_idx = 0usize;
    for (kind, list) in [
        (RuleKind::Rule, &parsed.instructions.rules),
        (RuleKind::Prefer, &parsed.instructions.prefer),
        (RuleKind::Forbid, &parsed.instructions.forbid),
        (RuleKind::Require, &parsed.instructions.require),
        (RuleKind::Step, &parsed.instructions.steps),
    ] {
        for text in list {
            rules.push(RuleEntry {
                id: format!("r{}", r_idx),
                kind,
                text: text.clone(),
                prefer: None,
                avoid: None,
                alpha: 1,
                beta: 1,
            });
            r_idx += 1;
        }
    }

    let mut tools = Vec::new();
    for bt in parsed.builtin_tools {
        tools.push(ToolSig {
            name: bt.name,
            mode: parse_tool_mode(&bt.mode),
            params: Vec::new(),
            summary: bt.desc,
        });
    }
    for ct in parsed.cli_tools {
        let params = ct
            .args
            .into_iter()
            .map(|(name, a)| {
                let default_val = a.default.map(|v| match v {
                    toml::Value::String(s) => s,
                    other => other.to_string(),
                });
                ParamSig {
                    name,
                    param_type: a.arg_type,
                    required: !a.opt && default_val.is_none(),
                    default_val,
                }
            })
            .collect();
        tools.push(ToolSig {
            name: ct.name,
            mode: parse_tool_mode(&ct.mode),
            params,
            summary: ct.desc,
        });
    }

    let verifiers = parsed
        .verifiers
        .into_iter()
        .map(|v| {
            let kind = match v.kind.as_str() {
                "regex_require" => VerifierKind::RegexRequire,
                "cmd_gate" => VerifierKind::CmdGate,
                _ => VerifierKind::RegexForbid,
            };
            let severity = match v.severity.as_str() {
                "warn" | "warning" => Severity::Warn,
                _ => Severity::Error,
            };
            VerifierEntry {
                name: v.name,
                kind,
                glob: v.glob,
                pattern: v.pattern,
                severity,
                message: v.message,
            }
        })
        .collect();

    let memory = parsed
        .memory
        .into_iter()
        .map(|m| {
            let kind = match m.kind.as_str() {
                "micro_skill" => MemoryKind::MicroSkill,
                "node" => MemoryKind::Node,
                _ => MemoryKind::Fact,
            };
            MemoryEntry {
                kind,
                key: m.key,
                summary: m.summary,
            }
        })
        .collect();

    Ok(CartridgeEntry {
        id: parsed.cartridge.id,
        version: parsed.cartridge.version,
        trust,
        inherits: parsed.cartridge.inherits,
        dep_triggers: parsed.triggers.dep_versions,
        rules,
        tools,
        verifiers,
        memory,
    })
}

fn parse_tool_mode(mode: &str) -> ToolMode {
    if mode.eq_ignore_ascii_case("exec") {
        ToolMode::Exec
    } else {
        ToolMode::Read
    }
}

/// Loads either a single `.toml` cartridge file or all `.toml` files in a directory into a canonical `Envelope`.
pub fn load_cartridge_path(path: &Path) -> Result<Envelope, ProtocolError> {
    let mut entries = Vec::new();
    if path.is_file() {
        entries.push(load_cartridge_toml(path)?);
    } else if path.is_dir() {
        let mut files = Vec::new();
        for item in fs::read_dir(path)? {
            let entry = item?;
            let p = entry.path();
            if p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("toml") {
                files.push(p);
            }
        }
        files.sort();
        for p in files {
            entries.push(load_cartridge_toml(&p)?);
        }
        entries.sort_by(|a, b| a.id.cmp(&b.id));
    } else {
        return Err(ProtocolError::ValidationError(format!(
            "cartridge path does not exist: {}",
            path.display()
        )));
    }

    if entries.is_empty() {
        return Err(ProtocolError::ValidationError(format!(
            "no .toml cartridges found in {}",
            path.display()
        )));
    }

    let mut env = Envelope::new(1796860000, "op_loadout");
    env.frames.push(
        Frame::new(FrameKind::CartridgeLoadout, "cartridge_loadout")
            .with_id(1)
            .with_body(FrameBody::CartridgeLoadout(CartridgeLoadout {
                mounted: entries,
            })),
    );
    env.normalize_and_validate()?;
    Ok(env)
}

/// Renders a faithful `CodeMemoryPrime-Pro` `CMP1` multi-section loadout baseline for benchmarking.
pub fn render_baseline_cmp1(env: &Envelope) -> String {
    let mut mounted: Vec<&CartridgeEntry> = Vec::new();
    for frame in &env.frames {
        if let FrameBody::CartridgeLoadout(ref cl) = frame.body {
            for c in &cl.mounted {
                mounted.push(c);
            }
        }
    }
    if mounted.is_empty() {
        return "CMP1 tool=op_loadout_cartridges fields=id,ver,trust,tools,rules,docs mounted=\n"
            .to_string();
    }

    let ids: Vec<&str> = mounted.iter().map(|c| c.id.as_str()).collect();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "CMP1 tool=op_loadout_cartridges fields=id,ver,trust,tools,rules,verifiers mounted={}",
        ids.join(",")
    );
    for c in &mounted {
        let _ = writeln!(
            out,
            "{}\t{}\t{}\t{}\t{}\t{}",
            c.id,
            c.version,
            c.trust.english_label().to_lowercase(),
            c.tools.len(),
            c.rules.len(),
            c.verifiers.len()
        );
    }

    let mut tool_rows = Vec::new();
    let mut rule_rows = Vec::new();
    let mut verifier_rows = Vec::new();
    let mut memory_rows = Vec::new();

    for c in &mounted {
        for t in &c.tools {
            let params: Vec<String> = t
                .params
                .iter()
                .map(|p| {
                    let marker = if p.required { "!" } else { "?" };
                    match &p.default_val {
                        Some(dv) => format!("{}{}:{}={}", p.name, marker, p.param_type, dv),
                        None => format!("{}{}:{}", p.name, marker, p.param_type),
                    }
                })
                .collect();
            let sig = if t.summary.is_empty() {
                format!("{}({})", t.name, params.join(", "))
            } else {
                format!("{}({}) | {}", t.name, params.join(", "), t.summary)
            };
            tool_rows.push(format!("{}.{}\t{}\t{}", c.id, t.name, t.mode.english_label().to_lowercase(), escape_tsv(&sig)));
        }
        for r in &c.rules {
            rule_rows.push(format!("{}\t{}", c.id, escape_tsv(&r.text)));
        }
        for v in &c.verifiers {
            verifier_rows.push(format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                c.id,
                v.name,
                v.kind.english_label(),
                v.severity.english_label().to_lowercase(),
                escape_tsv(&v.glob),
                escape_tsv(&v.pattern),
                escape_tsv(&v.message)
            ));
        }
        for m in &c.memory {
            memory_rows.push(format!(
                "{}\t{}\t{}\t{}",
                c.id,
                m.kind.english_label().to_lowercase(),
                escape_tsv(&m.key),
                escape_tsv(&m.summary)
            ));
        }
    }

    if !tool_rows.is_empty() {
        out.push_str("\nCMP1 tool=op_loadout_tools fields=tool_id,mode,sig\n");
        for row in tool_rows {
            out.push_str(&row);
            out.push('\n');
        }
    }
    if !rule_rows.is_empty() {
        out.push_str("\nCMP1 tool=op_loadout_rules fields=cartridge,rule\n");
        for row in rule_rows {
            out.push_str(&row);
            out.push('\n');
        }
    }
    if !verifier_rows.is_empty() {
        out.push_str(
            "\nCMP1 tool=op_loadout_verifiers fields=cartridge,name,kind,severity,glob,pattern,message\n",
        );
        for row in verifier_rows {
            out.push_str(&row);
            out.push('\n');
        }
    }
    if !memory_rows.is_empty() {
        out.push_str("\nCMP1 tool=op_loadout_memory fields=cartridge,kind,key,summary\n");
        for row in memory_rows {
            out.push_str(&row);
            out.push('\n');
        }
    }
    out
}

/// Renders a standard prose/Markdown Cartridge prompt baseline for benchmarking.
pub fn render_baseline_markdown(env: &Envelope) -> String {
    let mut out = String::new();
    for frame in &env.frames {
        if let FrameBody::CartridgeLoadout(ref cl) = frame.body {
            for c in &cl.mounted {
                let _ = writeln!(
                    out,
                    "## Cartridge `{}` (v{}, trust: {})\n",
                    c.id,
                    c.version,
                    c.trust.english_label()
                );
                if !c.inherits.is_empty() {
                    let _ = writeln!(out, "- **Inherits:** {}", c.inherits.join(", "));
                }
                if !c.dep_triggers.is_empty() {
                    let deps: Vec<String> = c
                        .dep_triggers
                        .iter()
                        .map(|(k, v)| format!("`{}` (`{}`)", k, v))
                        .collect();
                    let _ = writeln!(out, "- **Dependencies:** {}", deps.join(", "));
                }
                if !c.rules.is_empty() {
                    out.push_str("\n### Rules\n");
                    for r in &c.rules {
                        let _ = writeln!(out, "- [{}] {}", r.id, r.text);
                    }
                }
                if !c.tools.is_empty() {
                    out.push_str("\n### Tools\n");
                    for t in &c.tools {
                        let params: Vec<String> = t
                            .params
                            .iter()
                            .map(|p| {
                                let req = if p.required { "required" } else { "optional" };
                                match &p.default_val {
                                    Some(dv) => format!("`{}` ({}, {}, default `{}`)", p.name, p.param_type, req, dv),
                                    None => format!("`{}` ({}, {})", p.name, p.param_type, req),
                                }
                            })
                            .collect();
                        let _ = writeln!(
                            out,
                            "- **`{}`** (`{}`): {} Params: {}",
                            t.name,
                            t.mode.english_label(),
                            t.summary,
                            params.join("; ")
                        );
                    }
                }
                if !c.verifiers.is_empty() {
                    out.push_str("\n### Verifiers\n");
                    for v in &c.verifiers {
                        let _ = writeln!(
                            out,
                            "- **`{}`** ({}, {}, glob `{}`): pattern `{}` — {}",
                            v.name,
                            v.kind.english_label(),
                            v.severity.english_label(),
                            v.glob,
                            v.pattern,
                            v.message
                        );
                    }
                }
                if !c.memory.is_empty() {
                    out.push_str("\n### Memory\n");
                    for m in &c.memory {
                        let _ = writeln!(out, "- **{}** `{}`: {}", m.kind.english_label(), m.key, m.summary);
                    }
                }
                out.push('\n');
            }
        }
    }
    out
}

fn escape_tsv(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "")
}
