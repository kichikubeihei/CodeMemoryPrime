use crate::binary::{decode_bf30, encode_bf30, Bf30Options};
use crate::error::ProtocolError;
use crate::ir::{
    CartridgeEntry, CartridgeLoadout, Envelope, Frame, FrameBody, FrameKind, LatentAttachment,
    LatentFormat, MemoryEntry, MemoryKind, ParamSig, Priority, Provenance, ProvenanceStatus,
    RuleEntry, RuleKind, Severity, SignedTaskPayload, TablePayload, ToolMode, ToolSig, TrustTier,
    VerifierEntry, VerifierKind, SCHEMA_VERSION,
};
use crate::neuralese::{decode_neuralese, encode_neuralese};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Complete deterministic audit & round-trip verification report for an `Envelope`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub english: String,
    pub ir_blake3: String,
    pub audit_en_blake3: String,
    pub roundtrip_bf30_ok: bool,
    pub roundtrip_bnw1_ok: bool,
    pub roundtrip_rae1_ok: bool,
    pub opaque_attachments: usize,
    pub provenance_status: ProvenanceStatus,
}

/// Renders the canonical English audit body excluding the `Provenance:` header line.
pub fn render_audit_body_english(env: &Envelope) -> Result<String, ProtocolError> {
    render_english_inner(env, false)
}

/// Renders an `Envelope` into strictly reversible `RAE1` Plain English.
pub fn render_audit_english(env: &Envelope) -> Result<String, ProtocolError> {
    render_english_inner(env, true)
}

/// Computes the BLAKE3 digest over the canonical English audit body (`render_audit_body_english`).
pub fn audit_en_blake3(env: &Envelope) -> Result<[u8; 32], ProtocolError> {
    let body = render_audit_body_english(env)?;
    Ok(*blake3::hash(body.as_bytes()).as_bytes())
}

/// Audits an `Envelope`, rendering `RAE1` English and proving 3-way lossless round-trip parity.
pub fn audit_envelope(
    env: &Envelope,
    sign_key: Option<&[u8]>,
    now_epoch: Option<i64>,
) -> Result<AuditReport, ProtocolError> {
    let mut normalized = env.clone();
    normalized.normalize_and_validate()?;

    let english = render_audit_english(&normalized)?;
    let en_digest = audit_en_blake3(&normalized)?;
    let ir_blake3 = normalized.canonical_blake3_hex();
    let audit_en_blake3_hex = hex::encode(en_digest);

    let roundtrip_bf30_ok = match encode_bf30(&normalized, Bf30Options::default()) {
        Ok(bytes) => match decode_bf30(&bytes) {
            Ok(decoded) => decoded == normalized,
            Err(_) => false,
        },
        Err(_) => false,
    };

    let roundtrip_bnw1_ok = match encode_neuralese(&normalized) {
        Ok(wire) => match decode_neuralese(&wire) {
            Ok(decoded) => decoded == normalized,
            Err(_) => false,
        },
        Err(_) => false,
    };

    let roundtrip_rae1_ok = match decode_audit_english(&english) {
        Ok(decoded) => decoded == normalized,
        Err(_) => false,
    };

    let opaque_attachments = normalized
        .frames
        .iter()
        .filter(|f| matches!(f.body, FrameBody::LatentRef(_)))
        .count();

    let provenance_status = normalized.verify_provenance(sign_key, now_epoch, en_digest);

    Ok(AuditReport {
        english,
        ir_blake3,
        audit_en_blake3: audit_en_blake3_hex,
        roundtrip_bf30_ok,
        roundtrip_bnw1_ok,
        roundtrip_rae1_ok,
        opaque_attachments,
        provenance_status,
    })
}

fn render_english_inner(env: &Envelope, include_provenance: bool) -> Result<String, ProtocolError> {
    env.validate()?;
    let mut out = String::with_capacity(1024);
    let _ = writeln!(
        out,
        "Audit Record (Bifrost v3, base timestamp {}, session {}):",
        env.epoch_base,
        q(&env.session_id)?
    );

    if include_provenance {
        if let Some(ref p) = env.provenance {
            let _ = writeln!(
                out,
                "Provenance: signed by {} at {} (valid for {}s), IR digest {}, audit digest {}, MAC {}.",
                q(&p.signer_id)?,
                p.created_epoch,
                p.ttl_secs,
                q(&p.ir_blake3_hex)?,
                q(&p.audit_en_blake3_hex)?,
                q(&p.mac_hex)?
            );
        }
    }

    for frame in &env.frames {
        let offset_str = if frame.timestamp_delta >= 0 {
            format!("+{}s", frame.timestamp_delta)
        } else {
            format!("{}s", frame.timestamp_delta)
        };
        let _ = writeln!(
            out,
            "Frame #{} [{} {}, priority {}, offset {}]:",
            frame.id,
            frame.kind.english_label(),
            q(&frame.name)?,
            frame.priority.english_label(),
            offset_str
        );

        if frame.metrics.iter().any(|&m| m != 0.0) {
            let m: Vec<String> = frame
                .metrics
                .iter()
                .map(|&v| {
                    let norm = if v == 0.0 { 0.0 } else { v };
                    norm.to_string()
                })
                .collect();
            let _ = writeln!(out, "  Metrics: [{}].", m.join(", "));
        }

        if !frame.attributes.is_empty() {
            let mut pairs = Vec::with_capacity(frame.attributes.len());
            for (k, v) in &frame.attributes {
                pairs.push(format!("{} = {}", q(k)?, q(v)?));
            }
            let _ = writeln!(out, "  Attributes: {}.", pairs.join("; "));
        }

        match &frame.body {
            FrameBody::Empty => {
                out.push_str("  Body: none.\n");
            }
            FrameBody::Text(txt) => {
                let _ = writeln!(out, "  Text: {}.", q(txt)?);
            }
            FrameBody::Table(tb) => {
                let mut cols = Vec::with_capacity(tb.fields.len());
                for f in &tb.fields {
                    cols.push(q(f)?);
                }
                let _ = writeln!(out, "  Table columns ({}):", cols.join(", "));
                for (idx, row) in tb.rows.iter().enumerate() {
                    let mut cells = Vec::with_capacity(row.len());
                    for c in row {
                        cells.push(q(c)?);
                    }
                    let _ = writeln!(out, "    - Row {}: {}.", idx + 1, cells.join(", "));
                }
            }
            FrameBody::SignedTask(st) => {
                let mut inv_q = Vec::with_capacity(st.invariants.len());
                for i in &st.invariants {
                    inv_q.push(q(i)?);
                }
                let mut av_q = Vec::with_capacity(st.avoids.len());
                for a in &st.avoids {
                    av_q.push(q(a)?);
                }
                let gate_str = match &st.gate {
                    Some(g) => q(g)?,
                    None => "none".to_string(),
                };
                let _ = writeln!(
                    out,
                    "  Signed Task: opcode {}, ledger {}, spec {}, target {}, expires at {}, invariants [{}], avoids [{}], gate {}.",
                    q(&st.opcode)?,
                    q(&st.ledger_id)?,
                    q(&st.spec_id)?,
                    q(&st.target)?,
                    st.ttl_epoch,
                    inv_q.join(", "),
                    av_q.join(", "),
                    gate_str
                );
            }
            FrameBody::LatentRef(lat) => {
                let laz_str = if lat.lazarus_audited {
                    "PASSED"
                } else {
                    "UNAUDITED"
                };
                let blob_str = match &lat.inline_blob {
                    Some(b) => format!("hex {}", q(&hex::encode(b))?),
                    None => "none".to_string(),
                };
                let _ = writeln!(
                    out,
                    "  OPAQUE NEURAL ATTACHMENT [{} for model {}]: {} bytes, BLAKE3 digest {}, Lazarus audit {}, symbolic fallback rules: {}, inline payload: {}.",
                    lat.format.english_label(),
                    q(&lat.target_model)?,
                    lat.tensor_bytes_len,
                    q(&lat.tensor_blake3)?,
                    laz_str,
                    lat.fallback_rules_count,
                    blob_str
                );
            }
            FrameBody::CartridgeLoadout(cl) => {
                if cl.mounted.is_empty() {
                    out.push_str("  Mounted Cartridges: none.\n");
                }
                for c in &cl.mounted {
                    let _ = writeln!(
                        out,
                        "  Mounted Cartridge {} (version {}, trust {}):",
                        q(&c.id)?,
                        q(&c.version)?,
                        c.trust.english_label()
                    );
                    if !c.inherits.is_empty() {
                        let mut inh_q = Vec::with_capacity(c.inherits.len());
                        for inh in &c.inherits {
                            inh_q.push(q(inh)?);
                        }
                        let _ = writeln!(out, "    Inherits: {}.", inh_q.join(", "));
                    }
                    if !c.dep_triggers.is_empty() {
                        let mut deps = Vec::with_capacity(c.dep_triggers.len());
                        for (k, v) in &c.dep_triggers {
                            deps.push(format!("{} requires {}", q(k)?, q(v)?));
                        }
                        let _ = writeln!(out, "    Dependency Triggers: {}.", deps.join("; "));
                    }
                    if !c.rules.is_empty() {
                        out.push_str("    Rules:\n");
                        for r in &c.rules {
                            let extra = match (&r.prefer, &r.avoid) {
                                (Some(p), Some(a)) => {
                                    format!(" [prefer {}, avoid {}]", q(p)?, q(a)?)
                                }
                                (Some(p), None) => format!(" [prefer {}]", q(p)?),
                                (None, Some(a)) => format!(" [avoid {}]", q(a)?),
                                (None, None) => String::new(),
                            };
                            let _ = writeln!(
                                out,
                                "      - Rule {} ({}, weight {}:{}): {}{}.",
                                q(&r.id)?,
                                r.kind.english_label(),
                                r.alpha,
                                r.beta,
                                q(&r.text)?,
                                extra
                            );
                        }
                    }
                    if !c.tools.is_empty() {
                        out.push_str("    Tools:\n");
                        for t in &c.tools {
                            let mut params = Vec::with_capacity(t.params.len());
                            for p in &t.params {
                                let marker = if p.required { '!' } else { '?' };
                                match &p.default_val {
                                    Some(dv) => params.push(format!(
                                        "{}{}:{}={}",
                                        q(&p.name)?,
                                        marker,
                                        q(&p.param_type)?,
                                        q(dv)?
                                    )),
                                    None => params.push(format!(
                                        "{}{}:{}",
                                        q(&p.name)?,
                                        marker,
                                        q(&p.param_type)?
                                    )),
                                }
                            }
                            let _ = writeln!(
                                out,
                                "      - Tool {} ({}): params ({}); summary {}.",
                                q(&t.name)?,
                                t.mode.english_label(),
                                params.join(", "),
                                q(&t.summary)?
                            );
                        }
                    }
                    if !c.verifiers.is_empty() {
                        out.push_str("    Verifiers:\n");
                        for v in &c.verifiers {
                            let _ = writeln!(
                                out,
                                "      - Verifier {} ({}, severity {}, glob {}): pattern {}; message {}.",
                                q(&v.name)?,
                                v.kind.english_label(),
                                v.severity.english_label(),
                                q(&v.glob)?,
                                q(&v.pattern)?,
                                q(&v.message)?
                            );
                        }
                    }
                    if !c.memory.is_empty() {
                        out.push_str("    Memory:\n");
                        for m in &c.memory {
                            let _ = writeln!(
                                out,
                                "      - Memory [{}] {}: {}.",
                                m.kind.english_label(),
                                q(&m.key)?,
                                q(&m.summary)?
                            );
                        }
                    }
                }
            }
        }
    }

    Ok(out)
}

/// Parses `RAE1` Plain English deterministically back into a validated `Envelope`.
pub fn decode_audit_english(input: &str) -> Result<Envelope, ProtocolError> {
    let lines: Vec<&str> = input.lines().collect();
    if lines.is_empty() {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: 1,
            detail: "empty RAE1 document".to_string(),
        });
    }

    let mut idx = 0usize;
    let header_line = lines[0].strip_suffix('\r').unwrap_or(lines[0]);
    let (epoch_base, session_id) = parse_audit_header(header_line, 1)?;
    idx += 1;

    let mut provenance = None;
    if idx < lines.len() {
        let maybe_prov = lines[idx].strip_suffix('\r').unwrap_or(lines[idx]);
        if maybe_prov.starts_with("Provenance: ") {
            provenance = Some(parse_provenance_line(maybe_prov, idx + 1)?);
            idx += 1;
        }
    }

    let mut frames: Vec<Frame> = Vec::new();
    let mut current: Option<Frame> = None;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum CartSection {
        None,
        Rules,
        Tools,
        Verifiers,
        Memory,
    }
    let mut cart_section = CartSection::None;

    while idx < lines.len() {
        let raw = lines[idx].strip_suffix('\r').unwrap_or(lines[idx]);
        let lineno = idx + 1;
        idx += 1;

        if raw.is_empty() {
            continue;
        }

        if raw.starts_with("Frame #") {
            if let Some(prev) = current.take() {
                frames.push(prev);
            }
            current = Some(parse_frame_line(raw, lineno)?);
            cart_section = CartSection::None;
            continue;
        }

        let Some(ref mut frame) = current else {
            return Err(ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("unexpected line before Frame header: '{}'", raw),
            });
        };

        if let Some(rest) = raw.strip_prefix("  Metrics: ") {
            frame.metrics = parse_metrics_line(rest, lineno)?;
        } else if let Some(rest) = raw.strip_prefix("  Attributes: ") {
            frame.attributes = parse_attributes_line(rest, lineno)?;
        } else if raw == "  Body: none." {
            ensure_empty_body(frame, lineno)?;
            frame.body = FrameBody::Empty;
        } else if let Some(rest) = raw.strip_prefix("  Text: ") {
            ensure_empty_body(frame, lineno)?;
            let inner = rest.strip_suffix('.').ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing trailing '.' on Text line".to_string(),
            })?;
            let (txt, rem) = take_json_str(inner, lineno)?;
            if !rem.is_empty() {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: format!("unexpected trailing characters on Text line: '{}'", rem),
                });
            }
            frame.body = FrameBody::Text(txt);
        } else if let Some(rest) = raw.strip_prefix("  Table columns (") {
            ensure_empty_body(frame, lineno)?;
            let inner = rest.strip_suffix("):").ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing '):' on Table columns line".to_string(),
            })?;
            let fields = parse_quoted_csv(inner, lineno)?;
            frame.body = FrameBody::Table(TablePayload {
                fields,
                rows: Vec::new(),
            });
        } else if let Some(rest) = raw.strip_prefix("    - Row ") {
            let FrameBody::Table(ref mut tb) = frame.body else {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: "Row appeared without Table columns header".to_string(),
                });
            };
            let (num_str, cells_part) = rest.split_once(": ").ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing ': ' on Table row line".to_string(),
            })?;
            let row_num = num_str.parse::<usize>().map_err(|_| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "invalid row index".to_string(),
            })?;
            if row_num != tb.rows.len() + 1 {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: format!(
                        "expected Row {}, got Row {}",
                        tb.rows.len() + 1,
                        row_num
                    ),
                });
            }
            let inner = cells_part.strip_suffix('.').ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing '.' at end of Row".to_string(),
            })?;
            tb.rows.push(parse_quoted_csv(inner, lineno)?);
        } else if let Some(rest) = raw.strip_prefix("  Signed Task: ") {
            ensure_empty_body(frame, lineno)?;
            frame.body = FrameBody::SignedTask(parse_signed_task_line(rest, lineno)?);
        } else if let Some(rest) = raw.strip_prefix("  OPAQUE NEURAL ATTACHMENT [") {
            ensure_empty_body(frame, lineno)?;
            frame.body = FrameBody::LatentRef(parse_latent_line(rest, lineno)?);
        } else if raw == "  Mounted Cartridges: none." {
            ensure_empty_body(frame, lineno)?;
            frame.body = FrameBody::CartridgeLoadout(CartridgeLoadout {
                mounted: Vec::new(),
            });
            cart_section = CartSection::None;
        } else if let Some(rest) = raw.strip_prefix("  Mounted Cartridge ") {
            let entry = parse_mounted_cartridge_line(rest, lineno)?;
            match &mut frame.body {
                FrameBody::Empty => {
                    frame.body = FrameBody::CartridgeLoadout(CartridgeLoadout {
                        mounted: vec![entry],
                    });
                }
                FrameBody::CartridgeLoadout(ref mut cl) => {
                    cl.mounted.push(entry);
                }
                _ => {
                    return Err(ProtocolError::ParseError {
                        format: "RAE1",
                        line: lineno,
                        detail: "Mounted Cartridge appeared inside incompatible frame body".to_string(),
                    });
                }
            }
            cart_section = CartSection::None;
        } else if let Some(rest) = raw.strip_prefix("    Inherits: ") {
            let inner = rest.strip_suffix('.').ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing '.' on Inherits line".to_string(),
            })?;
            let list = parse_quoted_csv(inner, lineno)?;
            let last_c = last_cart_mut(frame, lineno)?;
            last_c.inherits = list;
        } else if let Some(rest) = raw.strip_prefix("    Dependency Triggers: ") {
            let deps = parse_dep_triggers_line(rest, lineno)?;
            let last_c = last_cart_mut(frame, lineno)?;
            last_c.dep_triggers = deps;
        } else if raw == "    Rules:" {
            let _ = last_cart_mut(frame, lineno)?;
            cart_section = CartSection::Rules;
        } else if raw == "    Tools:" {
            let _ = last_cart_mut(frame, lineno)?;
            cart_section = CartSection::Tools;
        } else if raw == "    Verifiers:" {
            let _ = last_cart_mut(frame, lineno)?;
            cart_section = CartSection::Verifiers;
        } else if raw == "    Memory:" {
            let _ = last_cart_mut(frame, lineno)?;
            cart_section = CartSection::Memory;
        } else if let Some(rest) = raw.strip_prefix("      - Rule ") {
            if cart_section != CartSection::Rules {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: "Rule item appeared outside Rules section".to_string(),
                });
            }
            let r = parse_rule_item(rest, lineno)?;
            last_cart_mut(frame, lineno)?.rules.push(r);
        } else if let Some(rest) = raw.strip_prefix("      - Tool ") {
            if cart_section != CartSection::Tools {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: "Tool item appeared outside Tools section".to_string(),
                });
            }
            let t = parse_tool_item(rest, lineno)?;
            last_cart_mut(frame, lineno)?.tools.push(t);
        } else if let Some(rest) = raw.strip_prefix("      - Verifier ") {
            if cart_section != CartSection::Verifiers {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: "Verifier item appeared outside Verifiers section".to_string(),
                });
            }
            let v = parse_verifier_item(rest, lineno)?;
            last_cart_mut(frame, lineno)?.verifiers.push(v);
        } else if let Some(rest) = raw.strip_prefix("      - Memory [") {
            if cart_section != CartSection::Memory {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: "Memory item appeared outside Memory section".to_string(),
                });
            }
            let m = parse_memory_item(rest, lineno)?;
            last_cart_mut(frame, lineno)?.memory.push(m);
        } else {
            return Err(ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("unrecognized RAE1 line: '{}'", raw),
            });
        }
    }

    if let Some(last) = current.take() {
        frames.push(last);
    }

    let env = Envelope {
        schema_version: SCHEMA_VERSION,
        epoch_base,
        session_id,
        provenance,
        frames,
    };
    env.validate()?;
    Ok(env)
}

fn ensure_empty_body(frame: &Frame, lineno: usize) -> Result<(), ProtocolError> {
    if !matches!(frame.body, FrameBody::Empty) {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "frame already has a body section".to_string(),
        });
    }
    Ok(())
}

fn last_cart_mut(frame: &mut Frame, lineno: usize) -> Result<&mut CartridgeEntry, ProtocolError> {
    let FrameBody::CartridgeLoadout(ref mut cl) = frame.body else {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "cartridge detail appeared outside Cartridge Loadout".to_string(),
        });
    };
    cl.mounted.last_mut().ok_or_else(|| ProtocolError::ParseError {
        format: "RAE1",
        line: lineno,
        detail: "no active Mounted Cartridge".to_string(),
    })
}

fn parse_audit_header(line: &str, lineno: usize) -> Result<(i64, String), ProtocolError> {
    let rest = line
        .strip_prefix("Audit Record (Bifrost v3, base timestamp ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid RAE1 header prefix".to_string(),
        })?;
    let (epoch_str, after_epoch) =
        rest.split_once(", session ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing ', session ' in RAE1 header".to_string(),
            })?;
    let epoch_base = epoch_str
        .parse::<i64>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("invalid base timestamp '{}'", epoch_str),
        })?;
    let (session_id, rem) = take_json_str(after_epoch, lineno)?;
    if rem != "):" {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("expected '):' at end of RAE1 header, got '{}'", rem),
        });
    }
    Ok((epoch_base, session_id))
}

fn parse_provenance_line(line: &str, lineno: usize) -> Result<Provenance, ProtocolError> {
    let rest = line
        .strip_prefix("Provenance: signed by ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid Provenance prefix".to_string(),
        })?;
    let (signer_id, rem) = take_json_str(rest, lineno)?;
    let rem = rem
        .strip_prefix(" at ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' at ' in Provenance".to_string(),
        })?;
    let (created_str, rem) =
        rem.split_once(" (valid for ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing ' (valid for ' in Provenance".to_string(),
            })?;
    let created_epoch = created_str
        .parse::<i64>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid created_epoch in Provenance".to_string(),
        })?;
    let (ttl_str, rem) = rem
        .split_once("s), IR digest ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing 's), IR digest ' in Provenance".to_string(),
        })?;
    let ttl_secs = ttl_str
        .parse::<u64>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid ttl_secs in Provenance".to_string(),
        })?;
    let (ir_blake3_hex, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", audit digest ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', audit digest ' in Provenance".to_string(),
        })?;
    let (audit_en_blake3_hex, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", MAC ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', MAC ' in Provenance".to_string(),
        })?;
    let (mac_hex, rem) = take_json_str(rem, lineno)?;
    if rem != "." {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("expected '.' at end of Provenance, got '{}'", rem),
        });
    }
    Ok(Provenance {
        signer_id,
        created_epoch,
        ttl_secs,
        ir_blake3_hex,
        audit_en_blake3_hex,
        mac_hex,
    })
}

fn parse_frame_line(line: &str, lineno: usize) -> Result<Frame, ProtocolError> {
    let rest = line
        .strip_prefix("Frame #")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid Frame prefix".to_string(),
        })?;
    let (id_str, rem) = rest
        .split_once(" [")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' [' after Frame ID".to_string(),
        })?;
    let id = id_str
        .parse::<u64>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("invalid Frame id '{}'", id_str),
        })?;

    let quote_pos = rem.find('"').ok_or_else(|| ProtocolError::ParseError {
        format: "RAE1",
        line: lineno,
        detail: "missing quoted Frame name".to_string(),
    })?;
    let kind_str = rem[..quote_pos].trim_end();
    let kind = FrameKind::from_english_label(kind_str)?;
    let (name, rem) = take_json_str(&rem[quote_pos..], lineno)?;
    let rem = rem
        .strip_prefix(", priority ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', priority ' in Frame line".to_string(),
        })?;
    let (prio_str, rem) = rem
        .split_once(", offset ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', offset ' in Frame line".to_string(),
        })?;
    let priority = Priority::from_english_label(prio_str)?;
    let dt_str = rem
        .strip_suffix("s]:")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing 's]:' at end of Frame header".to_string(),
        })?;
    let timestamp_delta = dt_str
        .parse::<i32>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("invalid Frame offset '{}'", dt_str),
        })?;

    Ok(Frame {
        id,
        timestamp_delta,
        kind,
        priority,
        name,
        attributes: BTreeMap::new(),
        metrics: [0.0; 4],
        body: FrameBody::Empty,
    })
}

fn parse_metrics_line(rest: &str, lineno: usize) -> Result<[f32; 4], ProtocolError> {
    let inner = rest
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix("]."))
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid Metrics brackets".to_string(),
        })?;
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() != 4 {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("Metrics expected 4 values, got {}", parts.len()),
        });
    }
    let mut out = [0.0f32; 4];
    for (i, p) in parts.iter().enumerate() {
        out[i] = p
            .trim()
            .parse::<f32>()
            .map_err(|_| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("invalid metric float '{}'", p.trim()),
            })?;
    }
    Ok(out)
}

fn parse_attributes_line(
    rest: &str,
    lineno: usize,
) -> Result<BTreeMap<String, String>, ProtocolError> {
    let mut cur = rest
        .strip_suffix('.')
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '.' at end of Attributes".to_string(),
        })?;
    let mut map = BTreeMap::new();
    while !cur.is_empty() {
        let (k, rem) = take_json_str(cur, lineno)?;
        let rem = rem
            .strip_prefix(" = ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing ' = ' in Attributes".to_string(),
            })?;
        let (v, rem) = take_json_str(rem, lineno)?;
        map.insert(k, v);
        if rem.is_empty() {
            break;
        }
        cur = rem
            .strip_prefix("; ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("expected '; ' between Attributes, got '{}'", rem),
            })?;
    }
    Ok(map)
}

fn parse_signed_task_line(
    rest: &str,
    lineno: usize,
) -> Result<SignedTaskPayload, ProtocolError> {
    let rem = rest
        .strip_prefix("opcode ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing 'opcode ' in Signed Task".to_string(),
        })?;
    let (opcode, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", ledger ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', ledger '".to_string(),
        })?;
    let (ledger_id, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", spec ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', spec '".to_string(),
        })?;
    let (spec_id, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", target ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', target '".to_string(),
        })?;
    let (target, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", expires at ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', expires at '".to_string(),
        })?;
    let (ttl_str, rem) = rem
        .split_once(", invariants [")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', invariants ['".to_string(),
        })?;
    let ttl_epoch = ttl_str
        .parse::<u64>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid expires at ttl".to_string(),
        })?;
    let (invariants, rem) = take_quoted_list_until(rem, ']', lineno)?;
    let rem = rem
        .strip_prefix(", avoids [")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', avoids ['".to_string(),
        })?;
    let (avoids, rem) = take_quoted_list_until(rem, ']', lineno)?;
    let rem = rem
        .strip_prefix(", gate ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', gate '".to_string(),
        })?;
    let rem = rem
        .strip_suffix('.')
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '.' at end of Signed Task".to_string(),
        })?;
    let gate = if rem == "none" {
        None
    } else {
        let (g, tail) = take_json_str(rem, lineno)?;
        if !tail.is_empty() {
            return Err(ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "unexpected trailing text after Signed Task gate".to_string(),
            });
        }
        Some(g)
    };

    Ok(SignedTaskPayload {
        opcode,
        ledger_id,
        spec_id,
        target,
        invariants,
        avoids,
        gate,
        ttl_epoch,
    })
}

fn parse_latent_line(rest: &str, lineno: usize) -> Result<LatentAttachment, ProtocolError> {
    let (fmt_label, rem) = rest
        .split_once(" for model ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' for model ' in OPAQUE NEURAL ATTACHMENT".to_string(),
        })?;
    let format = LatentFormat::from_english_label(fmt_label)?;
    let (target_model, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix("]: ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ']: ' after model name".to_string(),
        })?;
    let (bytes_str, rem) = rem
        .split_once(" bytes, BLAKE3 digest ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' bytes, BLAKE3 digest '".to_string(),
        })?;
    let tensor_bytes_len = bytes_str
        .parse::<u64>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid latent bytes count".to_string(),
        })?;
    let (tensor_blake3, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", Lazarus audit ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', Lazarus audit '".to_string(),
        })?;
    let (laz_str, rem) = rem
        .split_once(", symbolic fallback rules: ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', symbolic fallback rules: '".to_string(),
        })?;
    let lazarus_audited = match laz_str {
        "PASSED" => true,
        "UNAUDITED" => false,
        other => {
            return Err(ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("invalid Lazarus audit status '{}'", other),
            })
        }
    };
    let (fb_str, rem) = rem
        .split_once(", inline payload: ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', inline payload: '".to_string(),
        })?;
    let fallback_rules_count = fb_str
        .parse::<u32>()
        .map_err(|_| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid symbolic fallback rules count".to_string(),
        })?;
    let payload_str = rem
        .strip_suffix('.')
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '.' at end of OPAQUE NEURAL ATTACHMENT".to_string(),
        })?;
    let inline_blob = if payload_str == "none" {
        None
    } else if let Some(hex_quoted) = payload_str.strip_prefix("hex ") {
        let (hex_str, tail) = take_json_str(hex_quoted, lineno)?;
        if !tail.is_empty() {
            return Err(ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "unexpected trailing text after inline payload hex".to_string(),
            });
        }
        let decoded = hex::decode(&hex_str).map_err(|e| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("invalid hex inline payload: {}", e),
        })?;
        Some(decoded)
    } else {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("invalid inline payload spec '{}'", payload_str),
        });
    };

    Ok(LatentAttachment {
        format,
        target_model,
        tensor_bytes_len,
        tensor_blake3,
        lazarus_audited,
        fallback_rules_count,
        inline_blob,
    })
}

fn parse_mounted_cartridge_line(
    rest: &str,
    lineno: usize,
) -> Result<CartridgeEntry, ProtocolError> {
    let (id, rem) = take_json_str(rest, lineno)?;
    let rem = rem
        .strip_prefix(" (version ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' (version ' on Mounted Cartridge".to_string(),
        })?;
    let (version, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(", trust ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', trust ' on Mounted Cartridge".to_string(),
        })?;
    let trust_str = rem
        .strip_suffix("):")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '):' at end of Mounted Cartridge".to_string(),
        })?;
    let trust = TrustTier::from_english_label(trust_str)?;

    Ok(CartridgeEntry {
        id,
        version,
        trust,
        inherits: Vec::new(),
        dep_triggers: BTreeMap::new(),
        rules: Vec::new(),
        tools: Vec::new(),
        verifiers: Vec::new(),
        memory: Vec::new(),
    })
}

fn parse_dep_triggers_line(
    rest: &str,
    lineno: usize,
) -> Result<BTreeMap<String, String>, ProtocolError> {
    let mut cur = rest
        .strip_suffix('.')
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '.' at end of Dependency Triggers".to_string(),
        })?;
    let mut map = BTreeMap::new();
    while !cur.is_empty() {
        let (pkg, rem) = take_json_str(cur, lineno)?;
        let rem = rem
            .strip_prefix(" requires ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "missing ' requires ' in Dependency Triggers".to_string(),
            })?;
        let (req, rem) = take_json_str(rem, lineno)?;
        map.insert(pkg, req);
        if rem.is_empty() {
            break;
        }
        cur = rem
            .strip_prefix("; ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: "expected '; ' between Dependency Triggers".to_string(),
            })?;
    }
    Ok(map)
}

fn parse_rule_item(rest: &str, lineno: usize) -> Result<RuleEntry, ProtocolError> {
    let (id, rem) = take_json_str(rest, lineno)?;
    let rem = rem
        .strip_prefix(" (")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' (' in Rule".to_string(),
        })?;
    let (kind_str, rem) = rem
        .split_once(", weight ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', weight ' in Rule".to_string(),
        })?;
    let kind = RuleKind::from_english_label(kind_str)?;
    let (weights_str, rem) = rem
        .split_once("): ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '): ' in Rule".to_string(),
        })?;
    let (a_s, b_s) = weights_str
        .split_once(':')
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "invalid Rule weight ratio".to_string(),
        })?;
    let alpha = a_s.parse::<u16>().map_err(|_| ProtocolError::ParseError {
        format: "RAE1",
        line: lineno,
        detail: "invalid Rule alpha weight".to_string(),
    })?;
    let beta = b_s.parse::<u16>().map_err(|_| ProtocolError::ParseError {
        format: "RAE1",
        line: lineno,
        detail: "invalid Rule beta weight".to_string(),
    })?;
    let (text, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_suffix('.')
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '.' at end of Rule".to_string(),
        })?;

    let mut prefer = None;
    let mut avoid = None;
    if !rem.is_empty() {
        let inner = rem
            .strip_prefix(" [")
            .and_then(|s| s.strip_suffix(']'))
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("invalid Rule prefer/avoid suffix '{}'", rem),
            })?;
        let mut cursor = inner;
        if let Some(after_p) = cursor.strip_prefix("prefer ") {
            let (p, after) = take_json_str(after_p, lineno)?;
            prefer = Some(p);
            cursor = after.strip_prefix(", ").unwrap_or(after);
        }
        if let Some(after_a) = cursor.strip_prefix("avoid ") {
            let (a, after) = take_json_str(after_a, lineno)?;
            avoid = Some(a);
            cursor = after;
        }
        if !cursor.is_empty() {
            return Err(ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("unexpected trailing Rule suffix '{}'", cursor),
            });
        }
    }

    Ok(RuleEntry {
        id,
        kind,
        text,
        prefer,
        avoid,
        alpha,
        beta,
    })
}

fn parse_tool_item(rest: &str, lineno: usize) -> Result<ToolSig, ProtocolError> {
    let (name, rem) = take_json_str(rest, lineno)?;
    let rem = rem
        .strip_prefix(" (")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' (' in Tool".to_string(),
        })?;
    let (mode_str, rem) = rem
        .split_once("): params (")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '): params (' in Tool".to_string(),
        })?;
    let mode = ToolMode::from_english_label(mode_str)?;

    let mut cur = rem;
    let mut params = Vec::new();
    if let Some(after_empty) = cur.strip_prefix("); summary ") {
        cur = after_empty;
    } else {
        loop {
            let (p_name, after_n) = take_json_str(cur, lineno)?;
            let (required, after_m) = if let Some(s) = after_n.strip_prefix("!:") {
                (true, s)
            } else if let Some(s) = after_n.strip_prefix("?:") {
                (false, s)
            } else {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: "missing '!:' or '?:' in Tool param".to_string(),
                });
            };
            let (param_type, after_t) = take_json_str(after_m, lineno)?;
            let (default_val, after_p) = if let Some(after_eq) = after_t.strip_prefix('=') {
                let (dv, tail) = take_json_str(after_eq, lineno)?;
                (Some(dv), tail)
            } else {
                (None, after_t)
            };
            params.push(ParamSig {
                name: p_name,
                param_type,
                required,
                default_val,
            });
            if let Some(next_p) = after_p.strip_prefix(", ") {
                cur = next_p;
            } else if let Some(after_close) = after_p.strip_prefix("); summary ") {
                cur = after_close;
                break;
            } else {
                return Err(ProtocolError::ParseError {
                    format: "RAE1",
                    line: lineno,
                    detail: format!("unexpected delimiter in Tool params '{}'", after_p),
                });
            }
        }
    }

    let (summary, tail) = take_json_str(cur, lineno)?;
    if tail != "." {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("expected '.' at end of Tool, got '{}'", tail),
        });
    }

    Ok(ToolSig {
        name,
        mode,
        params,
        summary,
    })
}

fn parse_verifier_item(rest: &str, lineno: usize) -> Result<VerifierEntry, ProtocolError> {
    let (name, rem) = take_json_str(rest, lineno)?;
    let rem = rem
        .strip_prefix(" (")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ' (' in Verifier".to_string(),
        })?;
    let (kind_str, rem) = rem
        .split_once(", severity ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', severity ' in Verifier".to_string(),
        })?;
    let kind = VerifierKind::from_english_label(kind_str)?;
    let (sev_str, rem) = rem
        .split_once(", glob ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ', glob ' in Verifier".to_string(),
        })?;
    let severity = Severity::from_english_label(sev_str)?;
    let (glob, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix("): pattern ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '): pattern ' in Verifier".to_string(),
        })?;
    let (pattern, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix("; message ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '; message ' in Verifier".to_string(),
        })?;
    let (message, tail) = take_json_str(rem, lineno)?;
    if tail != "." {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("expected '.' at end of Verifier, got '{}'", tail),
        });
    }

    Ok(VerifierEntry {
        name,
        kind,
        glob,
        pattern,
        severity,
        message,
    })
}

fn parse_memory_item(rest: &str, lineno: usize) -> Result<MemoryEntry, ProtocolError> {
    let (kind_str, rem) = rest
        .split_once("] ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing '] ' in Memory item".to_string(),
        })?;
    let kind = MemoryKind::from_english_label(kind_str)?;
    let (key, rem) = take_json_str(rem, lineno)?;
    let rem = rem
        .strip_prefix(": ")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: "missing ': ' in Memory item".to_string(),
        })?;
    let (summary, tail) = take_json_str(rem, lineno)?;
    if tail != "." {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("expected '.' at end of Memory item, got '{}'", tail),
        });
    }
    Ok(MemoryEntry { kind, key, summary })
}

fn q(s: &str) -> Result<String, ProtocolError> {
    Ok(serde_json::to_string(s)?)
}

fn take_json_str(input: &str, lineno: usize) -> Result<(String, &str), ProtocolError> {
    if !input.starts_with('"') {
        return Err(ProtocolError::ParseError {
            format: "RAE1",
            line: lineno,
            detail: format!("expected opening '\"' near '{}'", &input[..input.len().min(24)]),
        });
    }
    let bytes = input.as_bytes();
    let mut i = 1usize;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            let quoted_slice = &input[..=i];
            let parsed: String = serde_json::from_str(quoted_slice)?;
            return Ok((parsed, &input[i + 1..]));
        }
        i += 1;
    }
    Err(ProtocolError::ParseError {
        format: "RAE1",
        line: lineno,
        detail: "unterminated quoted string".to_string(),
    })
}

fn parse_quoted_csv(input: &str, lineno: usize) -> Result<Vec<String>, ProtocolError> {
    let mut out = Vec::new();
    let mut cur = input;
    if cur.is_empty() {
        return Ok(out);
    }
    loop {
        let (val, rem) = take_json_str(cur, lineno)?;
        out.push(val);
        if rem.is_empty() {
            return Ok(out);
        }
        cur = rem
            .strip_prefix(", ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("expected ', ' in list near '{}'", rem),
            })?;
    }
}

fn take_quoted_list_until(
    input: &str,
    closing: char,
    lineno: usize,
) -> Result<(Vec<String>, &str), ProtocolError> {
    let mut out = Vec::new();
    let mut cur = input;
    if let Some(after) = cur.strip_prefix(closing) {
        return Ok((out, after));
    }
    loop {
        let (val, rem) = take_json_str(cur, lineno)?;
        out.push(val);
        if let Some(after) = rem.strip_prefix(closing) {
            return Ok((out, after));
        }
        cur = rem
            .strip_prefix(", ")
            .ok_or_else(|| ProtocolError::ParseError {
                format: "RAE1",
                line: lineno,
                detail: format!("expected ', ' or '{}' in list near '{}'", closing, rem),
            })?;
    }
}
