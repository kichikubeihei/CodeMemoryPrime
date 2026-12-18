//! Glass-Box Neuralese & Bifrost v3 (`BF30` / `BNW1` / `RAE1`) adapter for `CodeMemoryPrime`.
//!
//! Provides:
//! - Structured JSON -> `BNW1` token compaction (only emitted when strictly fewer `cl100k_base` tokens)
//! - Deterministic `RAE1` Plain-English wire auditing for `BF30`, `BNW1`, and `RAE1` artifacts
//! - Lossless, deflate-compressed, BLAKE3-verified `BF30` transport for `MemoryDeltaPackage`

use bifrost_neuralese::audit_en::{
    audit_en_blake3, audit_envelope, decode_audit_english, render_audit_english, AuditReport,
};
use bifrost_neuralese::binary::{decode_bf30, encode_bf30, Bf30Options, BF30_MAGIC};
use bifrost_neuralese::ir::{
    Envelope, Frame, FrameBody, FrameKind, Priority, TablePayload,
};
use bifrost_neuralese::neuralese::{decode_neuralese, encode_neuralese};
use bifrost_neuralese::tokenizer::count_cl100k_tokens;
use chrono::Utc;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use crate::mesh_sync::MemoryDeltaPackage;

/// Counts exact `cl100k_base` tokens using `bifrost-neuralese`'s shared tokenizer cache,
/// falling back cleanly to a byte-proportional estimate only if tokenizer init fails.
pub fn count_cl100k_safe(text: &str) -> usize {
    count_cl100k_tokens(text).unwrap_or_else(|_| text.len().div_ceil(4))
}

/// Converts structured JSON responses (arrays of objects, or objects wrapping an array of objects)
/// into a dense `BNW1` `Table` frame when doing so strictly reduces `cl100k_base` tokens.
/// Returns `(output_text, raw_tokens, compacted_tokens)`.
pub fn compact_json_to_bnw1(tool_name: &str, raw: &str) -> (String, usize, usize) {
    let trimmed = raw.trim();
    let raw_tokens = count_cl100k_safe(trimmed);
    if trimmed.len() < 96 || (!trimmed.starts_with('{') && !trimmed.starts_with('[')) {
        return (trimmed.to_string(), raw_tokens, raw_tokens);
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return (trimmed.to_string(), raw_tokens, raw_tokens);
    };
    let Some((items, meta)) = extract_row_array_and_meta(&val) else {
        return (trimmed.to_string(), raw_tokens, raw_tokens);
    };
    if items.is_empty() {
        return (trimmed.to_string(), raw_tokens, raw_tokens);
    }

    let mut key_set = BTreeSet::new();
    for obj in &items {
        for k in obj.keys() {
            if key_set.len() < 16 {
                key_set.insert(k.clone());
            }
        }
    }
    if key_set.is_empty() {
        return (trimmed.to_string(), raw_tokens, raw_tokens);
    }

    let fields: Vec<String> = key_set.into_iter().collect();
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|obj| {
            fields
                .iter()
                .map(|f| scalar_cell(obj.get(f)))
                .collect()
        })
        .collect();

    let mut frame = Frame::new(FrameKind::ToolResult, tool_name)
        .with_id(1)
        .with_body(FrameBody::Table(TablePayload { fields, rows }));
    frame.attributes = meta;

    let mut env = Envelope::new(Utc::now().timestamp(), "cmp");
    env.frames.push(frame);
    let Ok(bnw1) = encode_neuralese(&env) else {
        return (trimmed.to_string(), raw_tokens, raw_tokens);
    };
    let bnw1_tokens = count_cl100k_safe(&bnw1);
    if bnw1_tokens < raw_tokens {
        (bnw1, raw_tokens, bnw1_tokens)
    } else {
        (trimmed.to_string(), raw_tokens, raw_tokens)
    }
}

/// Renders structured JSON (or plain text) directly into deterministic `RAE1` Plain English.
pub fn render_json_or_text_english(tool_name: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let mut env = Envelope::new(Utc::now().timestamp(), "cmp-audit");
    let frame = if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        if let Some((items, meta)) = extract_row_array_and_meta(&val) {
            let mut key_set = BTreeSet::new();
            for obj in &items {
                for k in obj.keys() {
                    if key_set.len() < 16 {
                        key_set.insert(k.clone());
                    }
                }
            }
            if !items.is_empty() && !key_set.is_empty() {
                let fields: Vec<String> = key_set.into_iter().collect();
                let rows = items
                    .iter()
                    .map(|obj| fields.iter().map(|f| scalar_cell(obj.get(f))).collect())
                    .collect();
                let mut f = Frame::new(FrameKind::ToolResult, tool_name)
                    .with_id(1)
                    .with_body(FrameBody::Table(TablePayload { fields, rows }));
                f.attributes = meta;
                f
            } else {
                Frame::new(FrameKind::ToolResult, tool_name)
                    .with_id(1)
                    .with_body(FrameBody::Text(trimmed.to_string()))
            }
        } else {
            Frame::new(FrameKind::ToolResult, tool_name)
                .with_id(1)
                .with_body(FrameBody::Text(trimmed.to_string()))
        }
    } else {
        Frame::new(FrameKind::ToolResult, tool_name)
            .with_id(1)
            .with_body(FrameBody::Text(trimmed.to_string()))
    };
    env.frames.push(frame);
    render_audit_english(&env).map_err(|e| format!("RAE1 render failed: {}", e))
}

/// Decodes an unknown wire payload (`BF30` binary, `BNW1` symbolic text, or `RAE1` English)
/// and produces a full deterministic `AuditReport` with 3-way round-trip parity verification.
pub fn audit_wire_bytes_or_text(
    input: &[u8],
    sign_key: Option<&[u8]>,
) -> Result<AuditReport, String> {
    let env = decode_auto_envelope(input)?;
    audit_envelope(&env, sign_key, None).map_err(|e| format!("Audit verification failed: {}", e))
}

/// Auto-detects `BF30`, `BNW1`, or `RAE1` and decodes to the canonical IR `Envelope`.
pub fn decode_auto_envelope(input: &[u8]) -> Result<Envelope, String> {
    if input.len() >= 4 && input[0..4] == BF30_MAGIC {
        return decode_bf30(input).map_err(|e| format!("BF30 decode failed: {}", e));
    }
    let text = std::str::from_utf8(input)
        .map_err(|e| format!("Payload is neither BF30 binary nor valid UTF-8 wire text: {}", e))?;
    let trimmed = text.trim_start();
    if trimmed.starts_with("N1 ") {
        decode_neuralese(trimmed).map_err(|e| format!("BNW1 decode failed: {}", e))
    } else if trimmed.starts_with("Audit Record (Bifrost v3") {
        decode_audit_english(trimmed).map_err(|e| format!("RAE1 parse failed: {}", e))
    } else {
        Err("Unrecognized wire payload (expected BF30 magic, 'N1 ' BNW1 header, or 'Audit Record (Bifrost v3' RAE1 header)".to_string())
    }
}

/// Packs a `MemoryDeltaPackage` into a canonical `Envelope` with:
/// - Frame 0 (`Status`): human-auditable summary table rendered cleanly in `RAE1` English
/// - Frame 1 (`MemoryDelta`): canonical JSON payload for 100% lossless machine reconstruction
///   and encodes it to deflate-compressed, BLAKE3-verified `BF30` bytes.
pub fn encode_memory_delta_bf30(
    pkg: &MemoryDeltaPackage,
    sign_key: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let now_epoch = Utc::now().timestamp();
    let canonical_json = serde_json::to_string(pkg)
        .map_err(|e| format!("Failed serializing MemoryDeltaPackage: {}", e))?;

    let mut summary_rows = Vec::new();
    for h in &pkg.session_handoffs {
        summary_rows.push(vec![
            "handoff".to_string(),
            h.project_name.clone(),
            single_line_preview(&h.task_goal, 120),
        ]);
    }
    for s in &pkg.solution_vault {
        summary_rows.push(vec![
            "solution".to_string(),
            s.id.clone(),
            single_line_preview(&s.problem_signature, 120),
        ]);
    }
    for f in &pkg.failure_vault {
        summary_rows.push(vec![
            "failure".to_string(),
            f.id.clone(),
            single_line_preview(&f.failure_signature, 120),
        ]);
    }
    for n in &pkg.knowledge_nodes {
        summary_rows.push(vec![
            "node".to_string(),
            n.id.clone(),
            single_line_preview(&format!("[{}] {}", n.entity_type, n.name), 120),
        ]);
    }
    for e in &pkg.knowledge_edges {
        summary_rows.push(vec![
            "edge".to_string(),
            e.id.clone(),
            single_line_preview(
                &format!("{} -{}-> {}", e.source_id, e.relation_type, e.target_id),
                120,
            ),
        ]);
    }
    for r in &pkg.research_vault {
        summary_rows.push(vec![
            "research".to_string(),
            r.id.clone(),
            single_line_preview(&r.title, 120),
        ]);
    }
    if summary_rows.is_empty() {
        summary_rows.push(vec![
            "empty".to_string(),
            pkg.device_source.clone(),
            "no records in delta snapshot".to_string(),
        ]);
    }

    let mut summary_frame = Frame::new(FrameKind::Status, "memory_delta_summary")
        .with_id(1)
        .with_priority(Priority::High)
        .with_attr("device", &pkg.device_source)
        .with_attr("exported_at", &pkg.exported_at)
        .with_attr("handoffs", pkg.session_handoffs.len().to_string())
        .with_attr("solutions", pkg.solution_vault.len().to_string())
        .with_attr("failures", pkg.failure_vault.len().to_string())
        .with_attr("nodes", pkg.knowledge_nodes.len().to_string())
        .with_attr("edges", pkg.knowledge_edges.len().to_string())
        .with_attr("research", pkg.research_vault.len().to_string())
        .with_body(FrameBody::Table(TablePayload {
            fields: vec!["kind".into(), "id".into(), "summary".into()],
            rows: summary_rows,
        }));
    summary_frame.metrics = [
        pkg.session_handoffs.len() as f32,
        pkg.solution_vault.len() as f32,
        pkg.failure_vault.len() as f32,
        pkg.knowledge_nodes.len() as f32,
    ];

    let payload_frame = Frame::new(FrameKind::MemoryDelta, "memory_delta_canonical")
        .with_id(2)
        .with_body(FrameBody::Text(canonical_json));

    let mut env = Envelope::new(now_epoch, &pkg.device_source);
    env.frames.push(summary_frame);
    env.frames.push(payload_frame);

    if let Some(key) = sign_key {
        let en_digest = audit_en_blake3(&env)
            .map_err(|e| format!("Failed hashing English audit body: {}", e))?;
        env.sign(&pkg.device_source, key, now_epoch, 0, en_digest);
    }

    encode_bf30(&env, Bf30Options::default()).map_err(|e| format!("BF30 encode failed: {}", e))
}

/// Decodes a `BF30` memory delta packet back into a lossless `MemoryDeltaPackage`.
pub fn decode_memory_delta_bf30(bytes: &[u8]) -> Result<MemoryDeltaPackage, String> {
    let env = decode_bf30(bytes).map_err(|e| format!("BF30 decode failed: {}", e))?;
    for frame in &env.frames {
        if frame.kind == FrameKind::MemoryDelta && frame.name == "memory_delta_canonical" {
            if let FrameBody::Text(ref json_str) = frame.body {
                return serde_json::from_str::<MemoryDeltaPackage>(json_str).map_err(|e| {
                    format!("Failed deserializing MemoryDeltaPackage from BF30 frame: {}", e)
                });
            }
        }
    }
    Err("BF30 packet does not contain a 'memory_delta_canonical' frame".to_string())
}

fn scalar_cell(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => "-".to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
    }
}

fn single_line_preview(s: &str, max_chars: usize) -> String {
    let flat = s.replace(['\r', '\n', '\t'], " ");
    let trimmed = flat.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

type ExtractedRows<'a> = (Vec<&'a serde_json::Map<String, Value>>, BTreeMap<String, String>);

fn extract_row_array_and_meta(val: &Value) -> Option<ExtractedRows<'_>> {
    let mut meta = BTreeMap::new();
    if let Some(arr) = val.as_array() {
        let objs: Vec<&serde_json::Map<String, Value>> =
            arr.iter().filter_map(|v| v.as_object()).collect();
        if !objs.is_empty() && objs.len() == arr.len() {
            return Some((objs, meta));
        }
        return None;
    }

    let obj = val.as_object()?;
    let mut best_arr: Option<(&str, Vec<&serde_json::Map<String, Value>>)> = None;
    for (k, v) in obj {
        if let Some(arr) = v.as_array() {
            let objs: Vec<&serde_json::Map<String, Value>> =
                arr.iter().filter_map(|item| item.as_object()).collect();
            if !objs.is_empty() && objs.len() == arr.len() {
                let replace = best_arr
                    .as_ref()
                    .map(|(_, cur)| objs.len() > cur.len())
                    .unwrap_or(true);
                if replace {
                    best_arr = Some((k.as_str(), objs));
                }
            }
        }
    }

    let (arr_key, rows) = best_arr?;
    for (k, v) in obj {
        if k == arr_key {
            continue;
        }
        match v {
            Value::String(s) if s.len() <= 80 => {
                meta.insert(k.clone(), s.clone());
            }
            Value::Number(n) => {
                meta.insert(k.clone(), n.to_string());
            }
            Value::Bool(b) => {
                meta.insert(k.clone(), b.to_string());
            }
            // Refuse lossy compaction if rich nested objects, arrays, or long strings would be dropped.
            Value::String(_) => return None,
            Value::Object(m) if !m.is_empty() => return None,
            Value::Array(a) if !a.is_empty() => return None,
            Value::Object(_) | Value::Array(_) | Value::Null => {}
        }
    }
    Some((rows, meta))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_sync::{
        audit_memory_delta_bf30_english, export_memory_delta_bf30, import_memory_delta_bf30,
    };
    use bifrost_neuralese::ir::ProvenanceStatus;
    use serde_json::json;

    #[test]
    fn compact_json_to_bnw1_reduces_tokens_and_audits_losslessly() {
        let raw = json!({
            "status": "ok",
            "project": "neuralese-translation",
            "results": [
                {"id": "t1", "mode": "read", "score": 0.99, "summary": "Resolve workspace symbols and call hierarchy"},
                {"id": "t2", "mode": "exec", "score": 0.94, "summary": "Execute workspace verification gate safely"},
                {"id": "t3", "mode": "read", "score": 0.91, "summary": "Search workspace documentation index via FTS5"},
                {"id": "t4", "mode": "read", "score": 0.87, "summary": "Query workspace solution vault records"}
            ]
        })
        .to_string();

        let (bnw1, raw_toks, comp_toks) = compact_json_to_bnw1("cmp_search", &raw);
        assert!(
            bnw1.starts_with("N1 "),
            "expected BNW1 output starting with N1, got:\n{}",
            bnw1
        );
        assert!(
            comp_toks < raw_toks,
            "expected strict token win: comp={} raw={}",
            comp_toks,
            raw_toks
        );

        let report = match audit_wire_bytes_or_text(bnw1.as_bytes(), None) {
            Ok(r) => r,
            Err(e) => panic!("audit_wire_bytes_or_text failed: {}", e),
        };
        assert!(report.roundtrip_bf30_ok);
        assert!(report.roundtrip_bnw1_ok);
        assert!(report.roundtrip_rae1_ok);
        assert!(report.english.starts_with("Audit Record (Bifrost v3"));
        assert!(report.english.contains("neuralese-translation"));

        // Verify RAE1 English text itself auto-audits cleanly back to identical IR
        let re_audited = match audit_wire_bytes_or_text(report.english.as_bytes(), None) {
            Ok(r) => r,
            Err(e) => panic!("RAE1 auto-audit failed: {}", e),
        };
        assert_eq!(re_audited.ir_blake3, report.ir_blake3);
    }

    #[test]
    fn memory_delta_bf30_roundtrip_and_tamper_detection() {
        let base_dir = std::env::temp_dir().join(format!(
            "cmp_bf30_delta_test_{}",
            uuid::Uuid::new_v4()
        ));
        if let Err(e) = std::fs::create_dir_all(&base_dir) {
            panic!("create_dir_all failed: {}", e);
        }
        let src_path = base_dir.join("src.db");
        let dst_path = base_dir.join("dst.db");
        let src_str = src_path.to_string_lossy().to_string();
        let dst_str = dst_path.to_string_lossy().to_string();

        if let Err(e) = crate::db::init_database(&src_str) {
            panic!("init_database src failed: {}", e);
        }
        let conn = match crate::db::open_db(&src_str) {
            Ok(c) => c,
            Err(e) => panic!("open_db src failed: {}", e),
        };
        let handoff = crate::handoff::SessionHandoff {
            project_name: "neuralese-translation".to_string(),
            task_goal: "Wire BF30 + BNW1 + RAE1 into CMP and CMP-Pro".to_string(),
            completed_steps: vec!["Vendored crate".to_string()],
            open_questions: vec![],
            active_files: vec!["src/neuralese_wire.rs".to_string()],
            timestamp: "2026-12-09T19:15:00Z".to_string(),
            prohibited_repetition: vec![],
        };
        let completed_json = serde_json::to_string(&handoff.completed_steps).unwrap_or_default();
        let questions_json = serde_json::to_string(&handoff.open_questions).unwrap_or_default();
        let files_json = serde_json::to_string(&handoff.active_files).unwrap_or_default();
        let prohib_json = serde_json::to_string(&handoff.prohibited_repetition).unwrap_or_default();
        let _ = conn.execute(
            "ALTER TABLE session_handoffs ADD COLUMN prohibited_repetition TEXT",
            [],
        );
        if let Err(e) = conn.execute(
            "INSERT INTO session_handoffs (project_name, task_goal, completed_steps, open_questions, active_files, timestamp, prohibited_repetition)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                handoff.project_name,
                handoff.task_goal,
                completed_json,
                questions_json,
                files_json,
                handoff.timestamp,
                prohib_json
            ],
        ) {
            panic!("insert handoff failed: {}", e);
        }

        let key = b"mesh-test-key-32-bytes-minimum!!";
        let bf30 = match export_memory_delta_bf30(&conn, "workstation-1", Some(key)) {
            Ok(b) => b,
            Err(e) => panic!("export_memory_delta_bf30 failed: {}", e),
        };
        assert!(bf30.starts_with(b"BF30"));

        let audit_txt = match audit_memory_delta_bf30_english(&bf30, Some(key)) {
            Ok(t) => t,
            Err(e) => panic!("audit_memory_delta_bf30_english failed: {}", e),
        };
        assert!(audit_txt.contains("neuralese-translation"));

        let report = match audit_wire_bytes_or_text(&bf30, Some(key)) {
            Ok(r) => r,
            Err(e) => panic!("audit failed: {}", e),
        };
        assert_eq!(report.provenance_status, ProvenanceStatus::Valid);

        // Import into a clean DB
        if let Err(e) = crate::db::init_database(&dst_str) {
            panic!("init_database dst failed: {}", e);
        }
        let dst = match crate::db::open_db(&dst_str) {
            Ok(c) => c,
            Err(e) => panic!("open_db dst failed: {}", e),
        };
        let merged = match import_memory_delta_bf30(&dst, &bf30) {
            Ok(m) => m,
            Err(e) => panic!("import_memory_delta_bf30 failed: {}", e),
        };
        assert_eq!(merged.handoffs_merged, 1);

        // Tamper one byte inside the payload and ensure BLAKE3 rejects it
        let mut tampered = bf30;
        let idx = tampered.len().saturating_sub(10);
        tampered[idx] ^= 0xFF;
        assert!(audit_memory_delta_bf30_english(&tampered, Some(key)).is_err());

        drop(conn);
        drop(dst);
        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn bnw1_short_tool_prefix_folding_and_dot_escape_roundtrip() {
        use bifrost_neuralese::ir::{
            CartridgeEntry, CartridgeLoadout, ParamSig, ToolMode, ToolSig, TrustTier,
        };

        let mut env = Envelope::new(1_765_000_000, "prefix-fold");
        env.frames.push(
            Frame::new(FrameKind::CartridgeLoadout, "coding.rust")
                .with_id(1)
                .with_body(FrameBody::CartridgeLoadout(CartridgeLoadout {
                    mounted: vec![CartridgeEntry {
                        id: "coding.rust".to_string(),
                        version: "0.1.0".to_string(),
                        trust: TrustTier::Local,
                        inherits: vec!["coding".to_string()],
                        dep_triggers: BTreeMap::new(),
                        rules: vec![],
                        tools: vec![
                            ToolSig {
                                name: "coding.rust.cargo_check".to_string(),
                                mode: ToolMode::Read,
                                params: vec![ParamSig {
                                    name: "repo".to_string(),
                                    param_type: "str".to_string(),
                                    required: false,
                                    default_val: None,
                                }],
                                summary: "Run cargo check".to_string(),
                            },
                            ToolSig {
                                name: ".hidden".to_string(),
                                mode: ToolMode::Read,
                                params: vec![],
                                summary: "Literal leading dot tool".to_string(),
                            },
                        ],
                        verifiers: vec![],
                        memory: vec![],
                    }],
                })),
        );

        let bnw1 = encode_neuralese(&env).unwrap();
        assert!(
            bnw1.contains("\nt .cargo_check r "),
            "expected short .cargo_check folding, got:\n{}",
            bnw1
        );
        assert!(
            bnw1.contains("\nt \\.hidden r:"),
            "expected escaped \\.hidden tool, got:\n{}",
            bnw1
        );

        let decoded = decode_neuralese(&bnw1).unwrap();
        assert_eq!(decoded, env);
        assert_eq!(decoded.canonical_blake3_hex(), env.canonical_blake3_hex());

        let audit = audit_wire_bytes_or_text(bnw1.as_bytes(), None).unwrap();
        assert!(audit.roundtrip_bf30_ok && audit.roundtrip_bnw1_ok && audit.roundtrip_rae1_ok);
    }

    #[test]
    fn bnw1_v11_legacy_compat_bpe_scoring_kv_prefix_and_telegraphic_rules() {
        use bifrost_neuralese::ir::{
            CartridgeEntry, CartridgeLoadout, MemoryEntry, MemoryKind, ParamSig, RuleEntry,
            RuleKind, ToolMode, ToolSig, TrustTier,
        };
        use bifrost_neuralese::neuralese::{decode_neuralese, encode_neuralese_v1_legacy};
        use bifrost_neuralese::tokenizer::{count_cl100k_tokens, measure_cl100k_prefix_overlap};

        let make_cart = |id: &str, inh: Vec<&str>| CartridgeEntry {
            id: id.to_string(),
            version: "0.2.0".to_string(),
            trust: TrustTier::Verified,
            inherits: inh.into_iter().map(String::from).collect(),
            dep_triggers: BTreeMap::new(),
            rules: vec![RuleEntry {
                id: "guard".to_string(),
                kind: RuleKind::Prefer,
                text: "Prefer deterministic verification != prose reminders".to_string(),
                prefer: Some("deterministic-gates".to_string()),
                avoid: Some("ad-hoc-prose".to_string()),
                alpha: 3,
                beta: 1,
            }],
            tools: vec![
                ToolSig {
                    name: format!("{}.memory_audit", id),
                    mode: ToolMode::Read,
                    params: vec![ParamSig {
                        name: "repo".to_string(),
                        param_type: "str".to_string(),
                        required: false,
                        default_val: Some(".".to_string()),
                    }],
                    summary: format!("{}.memory_audit verification gate", id),
                },
                ToolSig {
                    name: format!("{}.memory_prove", id),
                    mode: ToolMode::Exec,
                    params: vec![ParamSig {
                        name: "repo".to_string(),
                        param_type: "str".to_string(),
                        required: true,
                        default_val: None,
                    }],
                    summary: format!("{}.memory_prove sandbox gate", id),
                },
            ],
            verifiers: vec![],
            memory: vec![MemoryEntry {
                kind: MemoryKind::Fact,
                key: "memory/quarantine".to_string(),
                summary: "Isolate memory sandbox proposals before memory promotion".to_string(),
            }],
        };

        let mut env_a = Envelope::new(1_000, "sess-alpha");
        let mut frame_a = Frame::new(FrameKind::CartridgeLoadout, "op_loadout")
            .with_id(1)
            .with_priority(Priority::High)
            .with_attr("mounted", "core,coding")
            .with_body(FrameBody::CartridgeLoadout(CartridgeLoadout {
                mounted: vec![make_cart("core", vec![]), make_cart("coding", vec!["core"])],
            }));
        frame_a.metrics = [1.0, 2.0, 0.0, 0.0];
        env_a.frames.push(frame_a);

        let mut env_b = Envelope::new(2_000, "sess-beta");
        let frame_b = Frame::new(FrameKind::CartridgeLoadout, "op_loadout")
            .with_id(1)
            .with_priority(Priority::High)
            .with_attr("mounted", "core,coding,coding.rust")
            .with_body(FrameBody::CartridgeLoadout(CartridgeLoadout {
                mounted: vec![
                    make_cart("core", vec![]),
                    make_cart("coding", vec!["core"]),
                    make_cart("coding.rust", vec!["coding"]),
                ],
            }))
            .with_metrics([1.0, 2.0, 0.0, 0.0]);
        env_b.frames.push(frame_b);

        // 1. Legacy v1.0 still decodes cleanly + 3-way v1.1 parity holds (including telegraphic RuleEntry)
        let legacy_a = encode_neuralese_v1_legacy(&env_a).unwrap();
        let legacy_b = encode_neuralese_v1_legacy(&env_b).unwrap();
        assert_eq!(decode_neuralese(&legacy_a).unwrap(), env_a);

        let v11_a = encode_neuralese(&env_a).unwrap();
        let v11_b = encode_neuralese(&env_b).unwrap();
        assert!(v11_a.starts_with("N1 v1.1\n"), "got:\n{}", v11_a);
        assert_eq!(decode_neuralese(&v11_a).unwrap(), env_a);
        let audit_b = audit_wire_bytes_or_text(v11_b.as_bytes(), None).unwrap();
        assert!(audit_b.roundtrip_bf30_ok && audit_b.roundtrip_bnw1_ok && audit_b.roundtrip_rae1_ok);
        assert!(audit_b.english.contains("prefer \"deterministic-gates\""));
        assert!(audit_b.english.contains("avoid \"ad-hoc-prose\""));

        // 2. BPE-exact @c never emits <=2-token words such as "memory" or "sandbox"
        for line in v11_a.lines().chain(v11_b.lines()) {
            if let Some(rest) = line.strip_prefix("@c ").or_else(|| line.strip_prefix("@d ")) {
                for entry in rest.split('\t') {
                    let (_, val) = entry.split_once('=').unwrap();
                    let toks = count_cl100k_tokens(val).unwrap();
                    assert!(
                        toks >= 3,
                        "BPE macro '{}' has only {} cl100k tokens (<3) in '{}'",
                        val,
                        toks,
                        line
                    );
                }
            }
        }

        // 3. KV-cache prefix overlap across incremental mount + session/epoch change jumps dramatically
        let (_, _, legacy_pct) = measure_cl100k_prefix_overlap(&legacy_a, &legacy_b).unwrap();
        let (v11_shared, v11_total_a, v11_pct) = measure_cl100k_prefix_overlap(&v11_a, &v11_b).unwrap();
        assert!(
            legacy_pct < 10.0,
            "expected near-zero legacy KV overlap, got {:.2}%",
            legacy_pct
        );
        assert!(
            v11_pct > 85.0,
            "expected >85% v1.1 KV overlap, got {:.2}% ({}/{} toks)",
            v11_pct,
            v11_shared,
            v11_total_a
        );
    }
}
