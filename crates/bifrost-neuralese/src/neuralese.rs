use crate::error::ProtocolError;
use crate::ir::{
    CartridgeEntry, CartridgeLoadout, Envelope, Frame, FrameBody, FrameKind, LatentAttachment,
    LatentFormat, MemoryEntry, MemoryKind, ParamSig, Priority, Provenance, RuleEntry, RuleKind,
    Severity, SignedTaskPayload, TablePayload, ToolMode, ToolSig, TrustTier, VerifierEntry,
    VerifierKind, SCHEMA_VERSION,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

const MAX_MACROS: usize = 36;

fn slot_char(idx: usize) -> Option<char> {
    if idx < 10 {
        Some((b'0' + idx as u8) as char)
    } else if idx < MAX_MACROS {
        Some((b'a' + (idx - 10) as u8) as char)
    } else {
        None
    }
}

fn slot_index(ch: char) -> Option<usize> {
    match ch {
        '0'..='9' => Some((ch as u8 - b'0') as usize),
        'a'..='z' => Some((ch as u8 - b'a') as usize + 10),
        _ => None,
    }
}

/// Encodes a validated `Envelope` into `BNW1` v1.1 KV-cache-prefix-stable Symbolic Neuralese.
///
/// Static header `N1 v1.1`, immutable per-cartridge `@c` / per-frame `@d` BPE-scored dictionaries,
/// and deferred volatile `@a` (frame attributes) + `@m` (epoch/session/signature) footers ensure
/// incremental mounts and repeated sessions preserve identical leading KV-cache prefixes.
pub fn encode_neuralese(env: &Envelope) -> Result<String, ProtocolError> {
    env.validate()?;

    let mut out = String::with_capacity(512);
    out.push_str("N1 v1.1\n");
    let mut deferred_attrs: Vec<(usize, &BTreeMap<String, String>)> = Vec::new();
    let empty_dict: Vec<String> = Vec::new();

    for (frame_idx, frame) in env.frames.iter().enumerate() {
        let _ = write!(
            out,
            "!{} {}",
            frame.kind.code(),
            encode_word(&frame.name, &empty_dict, &[])
        );
        if frame.id != 0 {
            let _ = write!(out, " #{}", frame.id);
        }
        if frame.timestamp_delta > 0 {
            let _ = write!(out, " +{}", frame.timestamp_delta);
        } else if frame.timestamp_delta < 0 {
            let _ = write!(out, " {}", frame.timestamp_delta);
        }
        if frame.priority != Priority::Normal {
            let _ = write!(out, " p{}", frame.priority.as_u8());
        }
        if frame.metrics.iter().any(|&m| m != 0.0) {
            let m: Vec<String> = frame
                .metrics
                .iter()
                .map(|&v| {
                    let norm = if v == 0.0 { 0.0 } else { v };
                    norm.to_string()
                })
                .collect();
            let _ = write!(out, " m:{}", m.join(","));
        }
        if !frame.attributes.is_empty() {
            deferred_attrs.push((frame_idx, &frame.attributes));
        }
        out.push('\n');

        match &frame.body {
            FrameBody::Empty => {}
            FrameBody::Text(txt) => {
                let f_dict = build_phrase_dict_from_strings_bpe(collect_non_cartridge_frame_strings(frame));
                write_dict_line(&mut out, "@d ", &f_dict);
                out.push_str("tx ");
                out.push_str(&encode_prose(txt, &f_dict, false));
                out.push('\n');
            }
            FrameBody::Table(tb) => {
                let f_dict = build_phrase_dict_from_strings_bpe(collect_non_cartridge_frame_strings(frame));
                write_dict_line(&mut out, "@d ", &f_dict);
                out.push_str("tb ");
                for (idx, f) in tb.fields.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    out.push_str(&encode_word(f, &f_dict, &[',']));
                }
                out.push('\n');
                for row in &tb.rows {
                    out.push('|');
                    for (idx, cell) in row.iter().enumerate() {
                        if idx > 0 {
                            out.push('\t');
                        }
                        out.push_str(&encode_cell(cell, &f_dict));
                    }
                    out.push('\n');
                }
            }
            FrameBody::SignedTask(st) => {
                let f_dict = build_phrase_dict_from_strings_bpe(collect_non_cartridge_frame_strings(frame));
                write_dict_line(&mut out, "@d ", &f_dict);
                let _ = write!(
                    out,
                    "st {} {} {} {} ttl:{}",
                    encode_word(&st.opcode, &f_dict, &[]),
                    encode_word(&st.ledger_id, &f_dict, &[]),
                    encode_word(&st.spec_id, &f_dict, &[]),
                    encode_word(&st.target, &f_dict, &[]),
                    st.ttl_epoch
                );
                if !st.invariants.is_empty() {
                    let invs: Vec<String> = st
                        .invariants
                        .iter()
                        .map(|s| encode_word(s, &f_dict, &[',']))
                        .collect();
                    let _ = write!(out, " inv:{}", invs.join(","));
                }
                if !st.avoids.is_empty() {
                    let avs: Vec<String> = st
                        .avoids
                        .iter()
                        .map(|s| encode_word(s, &f_dict, &[',']))
                        .collect();
                    let _ = write!(out, " av:{}", avs.join(","));
                }
                if let Some(ref gate) = st.gate {
                    let _ = write!(out, " g:{}", encode_word(gate, &f_dict, &[]));
                }
                out.push('\n');
            }
            FrameBody::LatentRef(lat) => {
                let f_dict = build_phrase_dict_from_strings_bpe(collect_non_cartridge_frame_strings(frame));
                write_dict_line(&mut out, "@d ", &f_dict);
                let _ = write!(
                    out,
                    "lv {} {} b:{} h:{} laz:{} fb:{}",
                    lat.format.code(),
                    encode_word(&lat.target_model, &f_dict, &[]),
                    lat.tensor_bytes_len,
                    lat.tensor_blake3,
                    u8::from(lat.lazarus_audited),
                    lat.fallback_rules_count
                );
                if let Some(ref blob) = lat.inline_blob {
                    let _ = write!(out, " blob:{}", hex::encode(blob));
                }
                out.push('\n');
            }
            FrameBody::CartridgeLoadout(cl) => {
                if cl.mounted.is_empty() {
                    out.push_str("c-\n");
                }
                for c in &cl.mounted {
                    encode_cartridge_header_line(&mut out, c, &empty_dict);
                    let c_dict = build_phrase_dict_from_strings_bpe(collect_cartridge_strings(c));
                    write_dict_line(&mut out, "@c ", &c_dict);
                    encode_cartridge_body(&mut out, c, &c_dict);
                }
            }
        }
    }

    for (frame_idx, attrs) in deferred_attrs {
        let _ = write!(out, "@a {}", frame_idx);
        for (k, v) in attrs {
            let k_tok = encode_word(k, &empty_dict, &['=']);
            let v_tok = encode_word(v, &empty_dict, &[]);
            let _ = write!(out, " {}={}", k_tok, v_tok);
        }
        out.push('\n');
    }

    let _ = write!(out, "@m e={}", env.epoch_base);
    if !env.session_id.is_empty() {
        out.push_str(" s=");
        out.push_str(&encode_word(&env.session_id, &empty_dict, &[]));
    }
    if let Some(ref prov) = env.provenance {
        let signer_tok = encode_raw_word(&prov.signer_id, &[':']);
        let _ = write!(
            out,
            " sig={}:{}:{}:{}:{}:{}",
            signer_tok,
            prov.created_epoch,
            prov.ttl_secs,
            prov.ir_blake3_hex,
            prov.audit_en_blake3_hex,
            prov.mac_hex
        );
    }
    out.push('\n');

    Ok(out)
}

/// Encodes an `Envelope` using the legacy `BNW1` v1.0 layout (leading `N1 e=...` header +
/// envelope-global `@d` dictionary) for Before/After regression benchmarks and compatibility tests.
pub fn encode_neuralese_v1_legacy(env: &Envelope) -> Result<String, ProtocolError> {
    env.validate()?;
    let dict = build_phrase_dict(env);

    let mut out = String::with_capacity(512);
    let _ = write!(out, "N1 e={}", env.epoch_base);
    if !env.session_id.is_empty() {
        out.push_str(" s=");
        out.push_str(&encode_word(&env.session_id, &dict, &[]));
    }
    if let Some(ref prov) = env.provenance {
        let signer_tok = encode_raw_word(&prov.signer_id, &[':']);
        let _ = write!(
            out,
            " sig={}:{}:{}:{}:{}:{}",
            signer_tok,
            prov.created_epoch,
            prov.ttl_secs,
            prov.ir_blake3_hex,
            prov.audit_en_blake3_hex,
            prov.mac_hex
        );
    }
    out.push('\n');

    write_dict_line(&mut out, "@d ", &dict);

    for frame in &env.frames {
        let _ = write!(
            out,
            "!{} {}",
            frame.kind.code(),
            encode_word(&frame.name, &dict, &[])
        );
        if frame.id != 0 {
            let _ = write!(out, " #{}", frame.id);
        }
        if frame.timestamp_delta > 0 {
            let _ = write!(out, " +{}", frame.timestamp_delta);
        } else if frame.timestamp_delta < 0 {
            let _ = write!(out, " {}", frame.timestamp_delta);
        }
        if frame.priority != Priority::Normal {
            let _ = write!(out, " p{}", frame.priority.as_u8());
        }
        if frame.metrics.iter().any(|&m| m != 0.0) {
            let m: Vec<String> = frame
                .metrics
                .iter()
                .map(|&v| {
                    let norm = if v == 0.0 { 0.0 } else { v };
                    norm.to_string()
                })
                .collect();
            let _ = write!(out, " m:{}", m.join(","));
        }
        for (k, v) in &frame.attributes {
            let k_tok = encode_word(k, &dict, &['=']);
            let v_tok = encode_word(v, &dict, &[]);
            let _ = write!(out, " {}={}", k_tok, v_tok);
        }
        out.push('\n');

        match &frame.body {
            FrameBody::Empty => {}
            FrameBody::Text(txt) => {
                out.push_str("tx ");
                out.push_str(&encode_prose(txt, &dict, false));
                out.push('\n');
            }
            FrameBody::Table(tb) => {
                out.push_str("tb ");
                for (idx, f) in tb.fields.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    out.push_str(&encode_word(f, &dict, &[',']));
                }
                out.push('\n');
                for row in &tb.rows {
                    out.push('|');
                    for (idx, cell) in row.iter().enumerate() {
                        if idx > 0 {
                            out.push('\t');
                        }
                        out.push_str(&encode_cell(cell, &dict));
                    }
                    out.push('\n');
                }
            }
            FrameBody::SignedTask(st) => {
                let _ = write!(
                    out,
                    "st {} {} {} {} ttl:{}",
                    encode_word(&st.opcode, &dict, &[]),
                    encode_word(&st.ledger_id, &dict, &[]),
                    encode_word(&st.spec_id, &dict, &[]),
                    encode_word(&st.target, &dict, &[]),
                    st.ttl_epoch
                );
                if !st.invariants.is_empty() {
                    let invs: Vec<String> = st
                        .invariants
                        .iter()
                        .map(|s| encode_word(s, &dict, &[',']))
                        .collect();
                    let _ = write!(out, " inv:{}", invs.join(","));
                }
                if !st.avoids.is_empty() {
                    let avs: Vec<String> = st
                        .avoids
                        .iter()
                        .map(|s| encode_word(s, &dict, &[',']))
                        .collect();
                    let _ = write!(out, " av:{}", avs.join(","));
                }
                if let Some(ref gate) = st.gate {
                    let _ = write!(out, " g:{}", encode_word(gate, &dict, &[]));
                }
                out.push('\n');
            }
            FrameBody::LatentRef(lat) => {
                let _ = write!(
                    out,
                    "lv {} {} b:{} h:{} laz:{} fb:{}",
                    lat.format.code(),
                    encode_word(&lat.target_model, &dict, &[]),
                    lat.tensor_bytes_len,
                    lat.tensor_blake3,
                    u8::from(lat.lazarus_audited),
                    lat.fallback_rules_count
                );
                if let Some(ref blob) = lat.inline_blob {
                    let _ = write!(out, " blob:{}", hex::encode(blob));
                }
                out.push('\n');
            }
            FrameBody::CartridgeLoadout(cl) => {
                if cl.mounted.is_empty() {
                    out.push_str("c-\n");
                }
                for c in &cl.mounted {
                    encode_cartridge_header_line(&mut out, c, &dict);
                    encode_cartridge_body(&mut out, c, &dict);
                }
            }
        }
    }

    Ok(out)
}

fn write_dict_line(out: &mut String, prefix: &str, dict: &[String]) {
    if dict.is_empty() {
        return;
    }
    out.push_str(prefix);
    for (idx, val) in dict.iter().enumerate() {
        if idx > 0 {
            out.push('\t');
        }
        if let Some(sc) = slot_char(idx) {
            let _ = write!(out, "{}={}", sc, val);
        }
    }
    out.push('\n');
}

fn encode_cartridge_header_line(out: &mut String, c: &CartridgeEntry, dict: &[String]) {
    let _ = write!(
        out,
        "c {} {} {}",
        encode_word(&c.id, dict, &[]),
        encode_word(&c.version, dict, &[]),
        c.trust.code()
    );
    if !c.inherits.is_empty() {
        let inh: Vec<String> = c
            .inherits
            .iter()
            .map(|s| encode_word(s, dict, &[',']))
            .collect();
        let _ = write!(out, " ^{}", inh.join(","));
    }
    if !c.dep_triggers.is_empty() {
        let deps: Vec<String> = c
            .dep_triggers
            .iter()
            .map(|(k, v)| {
                format!(
                    "{}:{}",
                    encode_word(k, dict, &[',', ':']),
                    encode_word(v, dict, &[',', ':'])
                )
            })
            .collect();
        let _ = write!(out, " dep:{}", deps.join(","));
    }
    out.push('\n');
}

fn encode_cartridge_body(out: &mut String, c: &CartridgeEntry, dict: &[String]) {
    for (r_idx, r) in c.rules.iter().enumerate() {
        let default_id = format!("r{}", r_idx);
        if r.id == default_id
            && r.kind == RuleKind::Rule
            && r.alpha == 1
            && r.beta == 1
            && r.prefer.is_none()
            && r.avoid.is_none()
        {
            if r.text.is_empty() {
                out.push_str("-\n");
            } else {
                out.push_str("- ");
                out.push_str(&encode_prose(&r.text, dict, false));
                out.push('\n');
            }
        } else {
            let _ = write!(
                out,
                "r {} {}",
                encode_word(&r.id, dict, &[':']),
                r.kind.code()
            );
            if r.alpha != 1 || r.beta != 1 {
                let _ = write!(out, "/{},{}", r.alpha, r.beta);
            }
            if let Some(ref p) = r.prefer {
                let _ = write!(out, " +{}", encode_word(p, dict, &[':']));
            }
            if let Some(ref a) = r.avoid {
                let _ = write!(out, " -{}", encode_word(a, dict, &[':']));
            }
            out.push(':');
            if !r.text.is_empty() {
                out.push(' ');
                out.push_str(&encode_prose(&r.text, dict, false));
            }
            out.push('\n');
        }
    }

    for t in &c.tools {
        let prefix = format!("{}.", c.id);
        let encoded_name = if let Some(suffix) = t.name.strip_prefix(&prefix) {
            if !suffix.is_empty() && !suffix.starts_with('.') {
                format!(".{}", encode_word(suffix, dict, &['(', ':']))
            } else {
                encode_word(&t.name, dict, &['(', ':'])
            }
        } else if let Some(rest) = t.name.strip_prefix('.') {
            format!("\\.{}", encode_word(rest, dict, &['(', ':']))
        } else {
            encode_word(&t.name, dict, &['(', ':'])
        };
        let _ = write!(out, "t {} {}", encoded_name, t.mode.code());
        if !t.params.is_empty() {
            let params: Vec<String> = t
                .params
                .iter()
                .map(|p| {
                    let marker = if p.required { '!' } else { '?' };
                    let pname = encode_word(&p.name, dict, &['!', '?', ':', '=', ',', ')']);
                    let type_suffix = if p.param_type == "str" {
                        String::new()
                    } else {
                        format!(":{}", encode_word(&p.param_type, dict, &['=', ',', ')', ':']))
                    };
                    match &p.default_val {
                        Some(dv) => format!(
                            "{}{}{}={}",
                            pname,
                            marker,
                            type_suffix,
                            encode_word(dv, dict, &[',', ')', ':'])
                        ),
                        None => format!("{}{}{}", pname, marker, type_suffix),
                    }
                })
                .collect();
            let _ = write!(out, " ({})", params.join(","));
        }
        out.push(':');
        if !t.summary.is_empty() {
            out.push(' ');
            out.push_str(&encode_prose(&t.summary, dict, false));
        }
        out.push('\n');
    }

    for v in &c.verifiers {
        if v.kind == VerifierKind::RegexForbid && v.severity == Severity::Error {
            out.push_str("v ");
        } else {
            let _ = write!(out, "v!{}{} ", v.kind.code(), v.severity.code());
        }
        let _ = write!(
            out,
            "{} {}|{}|{}",
            encode_word(&v.name, dict, &['|']),
            encode_word(&v.glob, dict, &['|']),
            encode_prose(&v.pattern, dict, true),
            encode_prose(&v.message, dict, false)
        );
        out.push('\n');
    }

    for m in &c.memory {
        let _ = write!(
            out,
            "y {} {}|{}",
            m.kind.code(),
            encode_word(&m.key, dict, &['|']),
            encode_prose(&m.summary, dict, false)
        );
        out.push('\n');
    }
}

/// Decodes `BNW1` Symbolic Neuralese Wire text (both `v1.1` KV-stable and `v1.0` legacy)
/// back into a validated `Envelope`.
pub fn decode_neuralese(input: &str) -> Result<Envelope, ProtocolError> {
    let lines: Vec<&str> = input.lines().collect();
    if lines.is_empty() {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: 1,
            detail: "empty BNW1 payload".to_string(),
        });
    }

    let first = lines[0].strip_suffix('\r').unwrap_or(lines[0]);
    let is_v11 = first == "N1 v1.1";

    let (mut epoch_base, mut session_tok_raw, mut prov_raw) = if is_v11 {
        (0i64, None, None)
    } else {
        parse_header_line(first, 1)?
    };
    let mut line_idx = 1usize;

    let mut global_dict: Vec<String> = Vec::new();
    let mut frame_dict: Vec<String> = Vec::new();
    let mut cart_dict: Vec<String> = Vec::new();

    if !is_v11 {
        while line_idx < lines.len() {
            let raw = lines[line_idx].strip_suffix('\r').unwrap_or(lines[line_idx]);
            if let Some(rest) = raw.strip_prefix("@d ") {
                parse_dict_entries(rest, &mut global_dict, line_idx + 1, "@d")?;
                line_idx += 1;
            } else if raw == "@d" {
                line_idx += 1;
            } else {
                break;
            }
        }
    }

    let mut session_id = match session_tok_raw.take() {
        Some(tok) => decode_word(&tok, &global_dict)?,
        None => String::new(),
    };
    let mut provenance = match prov_raw.take() {
        Some(raw) => Some(parse_provenance_field(&raw, line_idx)?),
        None => None,
    };

    let mut frames: Vec<Frame> = Vec::new();
    let mut current: Option<Frame> = None;
    let empty_dict: Vec<String> = Vec::new();

    while line_idx < lines.len() {
        let raw = lines[line_idx].strip_suffix('\r').unwrap_or(lines[line_idx]);
        let lineno = line_idx + 1;
        line_idx += 1;

        if raw.is_empty() {
            continue;
        }

        if raw.starts_with('!') {
            if let Some(prev) = current.take() {
                frames.push(prev);
            }
            if is_v11 {
                frame_dict.clear();
                cart_dict.clear();
            }
            let hdr_dict = if is_v11 { &empty_dict } else { &global_dict };
            current = Some(parse_frame_header(raw, hdr_dict, lineno)?);
            continue;
        }

        if is_v11 {
            if let Some(rest) = raw.strip_prefix("@a ") {
                if let Some(prev) = current.take() {
                    frames.push(prev);
                }
                frame_dict.clear();
                cart_dict.clear();
                parse_deferred_attrs_line(rest, &mut frames, lineno)?;
                continue;
            }
            if let Some(rest) = raw.strip_prefix("@m ") {
                if let Some(prev) = current.take() {
                    frames.push(prev);
                }
                frame_dict.clear();
                cart_dict.clear();
                let (ep, sess_opt, p_opt) = parse_meta_fields(rest, lineno, false)?;
                epoch_base = ep;
                session_id = match sess_opt {
                    Some(tok) => decode_word(&tok, &empty_dict)?,
                    None => String::new(),
                };
                provenance = match p_opt {
                    Some(raw_p) => Some(parse_provenance_field(&raw_p, lineno)?),
                    None => None,
                };
                continue;
            }
        }

        let Some(ref mut frame) = current else {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("body line appeared before frame header: '{}'", raw),
            });
        };

        if is_v11 {
            if let Some(rest) = raw.strip_prefix("@d ") {
                parse_dict_entries(rest, &mut frame_dict, lineno, "@d")?;
                continue;
            } else if raw == "@d" {
                continue;
            } else if let Some(rest) = raw.strip_prefix("@c ") {
                parse_dict_entries(rest, &mut cart_dict, lineno, "@c")?;
                continue;
            } else if raw == "@c" {
                continue;
            }
        }

        let f_dict = if is_v11 { &frame_dict } else { &global_dict };
        let c_dict = if is_v11 { &cart_dict } else { &global_dict };

        if let Some(rest) = raw.strip_prefix("tx ") {
            if !matches!(frame.body, FrameBody::Empty) {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: "unexpected tx line for frame with existing body".to_string(),
                });
            }
            frame.body = FrameBody::Text(decode_prose(rest, f_dict, false)?);
        } else if let Some(rest) = raw.strip_prefix("tb ") {
            if !matches!(frame.body, FrameBody::Empty) {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: "unexpected tb line for frame with existing body".to_string(),
                });
            }
            let fields: Result<Vec<String>, ProtocolError> = split_unescaped_char(rest, ',')
                .into_iter()
                .map(|p| decode_word(p, f_dict))
                .collect();
            frame.body = FrameBody::Table(TablePayload {
                fields: fields?,
                rows: Vec::new(),
            });
        } else if let Some(rest) = raw.strip_prefix('|') {
            let FrameBody::Table(ref mut tb) = frame.body else {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: "table row '|' appeared without 'tb' header".to_string(),
                });
            };
            let row: Result<Vec<String>, ProtocolError> = rest
                .split('\t')
                .map(|cell| decode_cell(cell, f_dict))
                .collect();
            tb.rows.push(row?);
        } else if let Some(rest) = raw.strip_prefix("st ") {
            if !matches!(frame.body, FrameBody::Empty) {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: "unexpected st line for frame with existing body".to_string(),
                });
            }
            frame.body = FrameBody::SignedTask(parse_signed_task(rest, f_dict, lineno)?);
        } else if let Some(rest) = raw.strip_prefix("lv ") {
            if !matches!(frame.body, FrameBody::Empty) {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: "unexpected lv line for frame with existing body".to_string(),
                });
            }
            frame.body = FrameBody::LatentRef(parse_latent_ref(rest, f_dict, lineno)?);
        } else if raw == "c-" {
            if !matches!(frame.body, FrameBody::Empty) {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: "unexpected c- line for frame with existing body".to_string(),
                });
            }
            frame.body = FrameBody::CartridgeLoadout(CartridgeLoadout {
                mounted: Vec::new(),
            });
        } else if let Some(rest) = raw.strip_prefix("c ") {
            if is_v11 {
                cart_dict.clear();
            }
            let hdr_d = if is_v11 { &empty_dict } else { &global_dict };
            let entry = parse_cartridge_header(rest, hdr_d, lineno)?;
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
                        format: "BNW1",
                        line: lineno,
                        detail: "cartridge 'c' line appeared inside incompatible body".to_string(),
                    });
                }
            }
        } else if raw == "-" {
            let last_c = last_cartridge_mut(frame, lineno)?;
            let r_id = format!("r{}", last_c.rules.len());
            last_c.rules.push(RuleEntry {
                id: r_id,
                kind: RuleKind::Rule,
                text: String::new(),
                prefer: None,
                avoid: None,
                alpha: 1,
                beta: 1,
            });
        } else if let Some(rest) = raw.strip_prefix("- ") {
            let text = decode_prose(rest, c_dict, false)?;
            let last_c = last_cartridge_mut(frame, lineno)?;
            let r_id = format!("r{}", last_c.rules.len());
            last_c.rules.push(RuleEntry {
                id: r_id,
                kind: RuleKind::Rule,
                text,
                prefer: None,
                avoid: None,
                alpha: 1,
                beta: 1,
            });
        } else if let Some(rest) = raw.strip_prefix("r ") {
            let rule = parse_rule_line(rest, c_dict, lineno)?;
            last_cartridge_mut(frame, lineno)?.rules.push(rule);
        } else if let Some(rest) = raw.strip_prefix("t ") {
            let active_cid = last_cartridge_mut(frame, lineno)?.id.clone();
            let tool = parse_tool_line(rest, c_dict, lineno, &active_cid)?;
            last_cartridge_mut(frame, lineno)?.tools.push(tool);
        } else if let Some(rest) = raw.strip_prefix("v ") {
            let verifier =
                parse_verifier_line(rest, VerifierKind::RegexForbid, Severity::Error, c_dict, lineno)?;
            last_cartridge_mut(frame, lineno)?.verifiers.push(verifier);
        } else if let Some(rest) = raw.strip_prefix("v!") {
            let (code, body) = rest.split_once(' ').ok_or_else(|| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: "malformed v! verifier header".to_string(),
            })?;
            if code.len() != 3 {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: format!("invalid v! code '{}'", code),
                });
            }
            let kind = VerifierKind::from_code(&code[0..2])?;
            let sev_ch = code[2..3].chars().next().ok_or_else(|| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: "missing v! severity code".to_string(),
            })?;
            let sev = Severity::from_code(sev_ch)?;
            let verifier = parse_verifier_line(body, kind, sev, c_dict, lineno)?;
            last_cartridge_mut(frame, lineno)?.verifiers.push(verifier);
        } else if let Some(rest) = raw.strip_prefix("y ") {
            let mem = parse_memory_line(rest, c_dict, lineno)?;
            last_cartridge_mut(frame, lineno)?.memory.push(mem);
        } else {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("unrecognized BNW1 line: '{}'", raw),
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

fn parse_dict_entries(
    rest: &str,
    dict: &mut Vec<String>,
    lineno: usize,
    tag: &str,
) -> Result<(), ProtocolError> {
    for part in rest.split('\t') {
        let Some((slot_str, val)) = part.split_once('=') else {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("malformed {} entry '{}'", tag, part),
            });
        };
        let mut chs = slot_str.chars();
        let sc = chs.next().ok_or_else(|| ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("empty {} slot", tag),
        })?;
        if chs.next().is_some() {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid multi-char {} slot '{}'", tag, slot_str),
            });
        }
        let expected_idx = slot_index(sc).ok_or_else(|| ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("invalid {} slot char '{}'", tag, sc),
        })?;
        if expected_idx != dict.len() {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!(
                    "out-of-order {} index {}: expected {}",
                    tag,
                    expected_idx,
                    dict.len()
                ),
            });
        }
        dict.push(val.to_string());
    }
    Ok(())
}

fn parse_deferred_attrs_line(
    rest: &str,
    frames: &mut [Frame],
    lineno: usize,
) -> Result<(), ProtocolError> {
    let parts = split_unescaped_char(rest, ' ');
    let idx_str = parts.first().copied().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing frame index on @a line".to_string(),
    })?;
    let frame_idx = idx_str.parse::<usize>().map_err(|_| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: format!("invalid @a frame index '{}'", idx_str),
    })?;
    let num_frames = frames.len();
    let target_frame = frames.get_mut(frame_idx).ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: format!("@a frame index {} out of range ({} frames)", frame_idx, num_frames),
    })?;
    let empty_dict: Vec<String> = Vec::new();
    for &tok in parts.iter().skip(1) {
        if tok.is_empty() {
            continue;
        }
        let Some(eq_idx) = find_unescaped_char(tok, '=') else {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("malformed @a attribute '{}'", tok),
            });
        };
        let k = decode_word(&tok[..eq_idx], &empty_dict)?;
        let v_raw = &tok[eq_idx + 1..];
        let v = if v_raw.is_empty() {
            String::new()
        } else {
            decode_word(v_raw, &empty_dict)?
        };
        target_frame.attributes.insert(k, v);
    }
    Ok(())
}

fn parse_meta_fields(
    rest: &str,
    lineno: usize,
    require_n1: bool,
) -> Result<(i64, Option<String>, Option<String>), ProtocolError> {
    let parts = split_unescaped_char(rest, ' ');
    let start_idx = if require_n1 {
        if parts.first().copied() != Some("N1") {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: "first line must start with 'N1'".to_string(),
            });
        }
        1
    } else {
        0
    };
    let mut epoch_base: Option<i64> = None;
    let mut session_tok: Option<String> = None;
    let mut sig_raw: Option<String> = None;

    for tok in parts.iter().skip(start_idx) {
        if tok.is_empty() {
            continue;
        }
        if let Some(val) = tok.strip_prefix("e=") {
            epoch_base = Some(val.parse::<i64>().map_err(|_| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid epoch_base '{}'", val),
            })?);
        } else if let Some(val) = tok.strip_prefix("s=") {
            session_tok = Some(val.to_string());
        } else if let Some(val) = tok.strip_prefix("sig=") {
            sig_raw = Some(val.to_string());
        } else {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("unexpected header/meta token '{}'", tok),
            });
        }
    }

    let epoch = epoch_base.ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing 'e=' in N1/@m header".to_string(),
    })?;
    Ok((epoch, session_tok, sig_raw))
}

fn last_cartridge_mut(
    frame: &mut Frame,
    lineno: usize,
) -> Result<&mut CartridgeEntry, ProtocolError> {
    let FrameBody::CartridgeLoadout(ref mut cl) = frame.body else {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "cartridge sub-entry appeared before 'c' declaration".to_string(),
        });
    };
    cl.mounted.last_mut().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "cartridge sub-entry appeared with no active cartridge".to_string(),
    })
}

fn parse_header_line(
    line: &str,
    lineno: usize,
) -> Result<(i64, Option<String>, Option<String>), ProtocolError> {
    parse_meta_fields(line, lineno, true)
}

fn parse_provenance_field(raw: &str, lineno: usize) -> Result<Provenance, ProtocolError> {
    let parts = split_unescaped_char(raw, ':');
    if parts.len() != 6 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("expected 6 sig components, got {}", parts.len()),
        });
    }
    let signer_id = unescape_raw_word(parts[0])?;
    let created_epoch = parts[1].parse::<i64>().map_err(|_| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "invalid provenance created_epoch".to_string(),
    })?;
    let ttl_secs = parts[2].parse::<u64>().map_err(|_| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "invalid provenance ttl_secs".to_string(),
    })?;
    Ok(Provenance {
        signer_id,
        created_epoch,
        ttl_secs,
        ir_blake3_hex: parts[3].to_string(),
        audit_en_blake3_hex: parts[4].to_string(),
        mac_hex: parts[5].to_string(),
    })
}

fn parse_frame_header(
    line: &str,
    dict: &[String],
    lineno: usize,
) -> Result<Frame, ProtocolError> {
    let parts = split_unescaped_char(line, ' ');
    let tag = parts.first().copied().unwrap_or("");
    let mut tag_chars = tag.chars();
    let _bang = tag_chars.next();
    let kind_ch = tag_chars.next().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing frame kind code after '!'".to_string(),
    })?;
    if tag_chars.next().is_some() {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("invalid frame tag '{}'", tag),
        });
    }
    let kind = FrameKind::from_code(kind_ch)?;
    let name_tok = parts.get(1).copied().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing frame name token".to_string(),
    })?;
    let name = decode_word(name_tok, dict)?;

    let mut id = 0u64;
    let mut timestamp_delta = 0i32;
    let mut priority = Priority::Normal;
    let mut metrics = [0.0f32; 4];
    let mut attributes = BTreeMap::new();

    for &tok in parts.iter().skip(2) {
        if tok.is_empty() {
            continue;
        }
        if let Some(eq_idx) = find_unescaped_char(tok, '=') {
            let k = decode_word(&tok[..eq_idx], dict)?;
            let v_raw = &tok[eq_idx + 1..];
            let v = if v_raw.is_empty() {
                String::new()
            } else {
                decode_word(v_raw, dict)?
            };
            attributes.insert(k, v);
        } else if let Some(id_str) = tok.strip_prefix('#') {
            id = id_str.parse::<u64>().map_err(|_| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid frame id '{}'", id_str),
            })?;
        } else if let Some(dt_str) = tok.strip_prefix('+') {
            timestamp_delta = dt_str.parse::<i32>().map_err(|_| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid positive delta '{}'", dt_str),
            })?;
        } else if tok.starts_with('-') {
            timestamp_delta = tok.parse::<i32>().map_err(|_| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid negative delta '{}'", tok),
            })?;
        } else if let Some(p_str) = tok.strip_prefix('p') {
            let p_u8 = p_str.parse::<u8>().map_err(|_| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid priority '{}'", p_str),
            })?;
            priority = Priority::from_u8(p_u8)?;
        } else if let Some(m_str) = tok.strip_prefix("m:") {
            let floats: Vec<&str> = m_str.split(',').collect();
            if floats.len() != 4 {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: format!("metrics must have 4 floats, got {}", floats.len()),
                });
            }
            for (i, fs) in floats.iter().enumerate() {
                metrics[i] = fs.parse::<f32>().map_err(|_| ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: format!("invalid metric float '{}'", fs),
                })?;
            }
        } else {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("unrecognized frame header token '{}'", tok),
            });
        }
    }

    Ok(Frame {
        id,
        timestamp_delta,
        kind,
        priority,
        name,
        attributes,
        metrics,
        body: FrameBody::Empty,
    })
}

fn parse_signed_task(
    rest: &str,
    dict: &[String],
    lineno: usize,
) -> Result<SignedTaskPayload, ProtocolError> {
    let parts = split_unescaped_char(rest, ' ');
    if parts.len() < 5 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "st line requires opcode, ledger, spec, target, ttl".to_string(),
        });
    }
    let opcode = decode_word(parts[0], dict)?;
    let ledger_id = decode_word(parts[1], dict)?;
    let spec_id = decode_word(parts[2], dict)?;
    let target = decode_word(parts[3], dict)?;
    let ttl_str = parts[4].strip_prefix("ttl:").ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing ttl: on st line".to_string(),
    })?;
    let ttl_epoch = ttl_str.parse::<u64>().map_err(|_| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "invalid ttl integer on st line".to_string(),
    })?;

    let mut invariants = Vec::new();
    let mut avoids = Vec::new();
    let mut gate = None;

    for &tok in parts.iter().skip(5) {
        if let Some(val) = tok.strip_prefix("inv:") {
            for item in split_unescaped_char(val, ',') {
                invariants.push(decode_word(item, dict)?);
            }
        } else if let Some(val) = tok.strip_prefix("av:") {
            for item in split_unescaped_char(val, ',') {
                avoids.push(decode_word(item, dict)?);
            }
        } else if let Some(val) = tok.strip_prefix("g:") {
            gate = Some(decode_word(val, dict)?);
        } else if !tok.is_empty() {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("unexpected st token '{}'", tok),
            });
        }
    }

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

fn parse_latent_ref(
    rest: &str,
    dict: &[String],
    lineno: usize,
) -> Result<LatentAttachment, ProtocolError> {
    let parts = split_unescaped_char(rest, ' ');
    if parts.len() < 6 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "lv line requires format, model, b, h, laz, fb".to_string(),
        });
    }
    let format = LatentFormat::from_code(parts[0])?;
    let target_model = decode_word(parts[1], dict)?;
    let bytes_str = parts[2].strip_prefix("b:").ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing b: on lv line".to_string(),
    })?;
    let tensor_bytes_len = bytes_str.parse::<u64>().map_err(|_| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "invalid tensor_bytes_len".to_string(),
    })?;
    let tensor_blake3 = parts[3]
        .strip_prefix("h:")
        .ok_or_else(|| ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "missing h: on lv line".to_string(),
        })?
        .to_string();
    let laz_str = parts[4].strip_prefix("laz:").ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing laz: on lv line".to_string(),
    })?;
    let lazarus_audited = match laz_str {
        "0" => false,
        "1" => true,
        _ => {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid laz value '{}'", laz_str),
            })
        }
    };
    let fb_str = parts[5].strip_prefix("fb:").ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing fb: on lv line".to_string(),
    })?;
    let fallback_rules_count = fb_str.parse::<u32>().map_err(|_| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "invalid fb integer".to_string(),
    })?;

    let mut inline_blob = None;
    for &tok in parts.iter().skip(6) {
        if let Some(hex_str) = tok.strip_prefix("blob:") {
            let decoded = hex::decode(hex_str).map_err(|e| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("invalid blob hex: {}", e),
            })?;
            inline_blob = Some(decoded);
        } else if !tok.is_empty() {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("unexpected lv token '{}'", tok),
            });
        }
    }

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

fn parse_cartridge_header(
    rest: &str,
    dict: &[String],
    lineno: usize,
) -> Result<CartridgeEntry, ProtocolError> {
    let parts = split_unescaped_char(rest, ' ');
    if parts.len() < 3 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "c line requires id, version, trust".to_string(),
        });
    }
    let id = decode_word(parts[0], dict)?;
    let version = decode_word(parts[1], dict)?;
    let trust_ch = parts[2].chars().next().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing trust code".to_string(),
    })?;
    if parts[2].len() != 1 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("invalid trust code '{}'", parts[2]),
        });
    }
    let trust = TrustTier::from_code(trust_ch)?;

    let mut inherits = Vec::new();
    let mut dep_triggers = BTreeMap::new();
    for &tok in parts.iter().skip(3) {
        if let Some(inh_raw) = tok.strip_prefix('^') {
            for item in split_unescaped_char(inh_raw, ',') {
                inherits.push(decode_word(item, dict)?);
            }
        } else if let Some(dep_raw) = tok.strip_prefix("dep:") {
            for pair in split_unescaped_char(dep_raw, ',') {
                let Some(colon) = find_unescaped_char(pair, ':') else {
                    return Err(ProtocolError::ParseError {
                        format: "BNW1",
                        line: lineno,
                        detail: format!("malformed dep trigger '{}'", pair),
                    });
                };
                let k = decode_word(&pair[..colon], dict)?;
                let v = decode_word(&pair[colon + 1..], dict)?;
                dep_triggers.insert(k, v);
            }
        } else if !tok.is_empty() {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("unexpected token on c line '{}'", tok),
            });
        }
    }

    Ok(CartridgeEntry {
        id,
        version,
        trust,
        inherits,
        dep_triggers,
        rules: Vec::new(),
        tools: Vec::new(),
        verifiers: Vec::new(),
        memory: Vec::new(),
    })
}

fn parse_rule_line(
    rest: &str,
    dict: &[String],
    lineno: usize,
) -> Result<RuleEntry, ProtocolError> {
    let Some(colon_pos) = find_unescaped_char(rest, ':') else {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "missing ':' delimiter on rule line".to_string(),
        });
    };
    let meta = &rest[..colon_pos];
    let prose_raw = &rest[colon_pos + 1..];
    let text = if let Some(after_space) = prose_raw.strip_prefix(' ') {
        decode_prose(after_space, dict, false)?
    } else if prose_raw.is_empty() {
        String::new()
    } else {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "expected space or EOL after ':' on rule line".to_string(),
        });
    };

    let parts = split_unescaped_char(meta, ' ');
    if parts.len() < 2 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "rule line requires id and kind".to_string(),
        });
    }
    let id = decode_word(parts[0], dict)?;
    let kind_part = parts[1];
    let (kind_str, weights_opt) = match kind_part.split_once('/') {
        Some((k, w)) => (k, Some(w)),
        None => (kind_part, None),
    };
    let kind_ch = kind_str.chars().next().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing rule kind".to_string(),
    })?;
    if kind_str.len() != 1 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("invalid rule kind '{}'", kind_str),
        });
    }
    let kind = RuleKind::from_code(kind_ch)?;
    let (alpha, beta) = match weights_opt {
        Some(w) => {
            let (a_s, b_s) = w.split_once(',').ok_or_else(|| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: "invalid rule weights format".to_string(),
            })?;
            let a = a_s.parse::<u16>().map_err(|_| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: "invalid rule alpha".to_string(),
            })?;
            let b = b_s.parse::<u16>().map_err(|_| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: "invalid rule beta".to_string(),
            })?;
            (a, b)
        }
        None => (1, 1),
    };

    let mut prefer = None;
    let mut avoid = None;
    for &tok in parts.iter().skip(2) {
        if let Some(p) = tok.strip_prefix('+') {
            prefer = Some(decode_word(p, dict)?);
        } else if let Some(a) = tok.strip_prefix('-') {
            avoid = Some(decode_word(a, dict)?);
        } else if !tok.is_empty() {
            return Err(ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: format!("unexpected rule metadata token '{}'", tok),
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

fn parse_tool_line(
    rest: &str,
    dict: &[String],
    lineno: usize,
    active_cid: &str,
) -> Result<ToolSig, ProtocolError> {
    // Parse `<name> <mode> (<params>):[ <summary>]` OR `<name> <mode>:[ <summary>]`
    let first_sp = find_unescaped_char(rest, ' ').ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing space after tool name".to_string(),
    })?;
    let raw_name = &rest[..first_sp];
    let name = if let Some(short_raw) = raw_name.strip_prefix('.') {
        let suffix = decode_word(short_raw, dict)?;
        format!("{}.{}", active_cid, suffix)
    } else {
        decode_word(raw_name, dict)?
    };
    let after_name = &rest[first_sp + 1..];
    let mode_ch = after_name.chars().next().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing tool mode".to_string(),
    })?;
    let mode = ToolMode::from_code(mode_ch)?;
    let after_mode = &after_name[mode_ch.len_utf8()..];

    let (params_raw, prose_raw) = if let Some(after_colon) = after_mode.strip_prefix(':') {
        ("", after_colon)
    } else if let Some(after_paren_open) = after_mode.strip_prefix(" (") {
        let close_rel =
            find_unescaped_char(after_paren_open, ')').ok_or_else(|| ProtocolError::ParseError {
                format: "BNW1",
                line: lineno,
                detail: "missing ')' on tool params".to_string(),
            })?;
        let params_part = &after_paren_open[..close_rel];
        let after_close = &after_paren_open[close_rel + 1..];
        let after_colon = after_close.strip_prefix(':').ok_or_else(|| ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "missing ':' after tool ')'".to_string(),
        })?;
        (params_part, after_colon)
    } else {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "expected ':' or ' (' after tool mode".to_string(),
        });
    };

    let summary = if let Some(after_space) = prose_raw.strip_prefix(' ') {
        decode_prose(after_space, dict, false)?
    } else if prose_raw.is_empty() {
        String::new()
    } else {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "expected space or EOL after ':' on tool line".to_string(),
        });
    };

    let mut params = Vec::new();
    if !params_raw.is_empty() {
        for p_tok in split_unescaped_char(params_raw, ',') {
            let req_pos = find_unescaped_char(p_tok, '!');
            let opt_pos = find_unescaped_char(p_tok, '?');
            let (marker_pos, required) = match (req_pos, opt_pos) {
                (Some(r), Some(o)) => {
                    if r < o {
                        (r, true)
                    } else {
                        (o, false)
                    }
                }
                (Some(r), None) => (r, true),
                (None, Some(o)) => (o, false),
                (None, None) => {
                    return Err(ProtocolError::ParseError {
                        format: "BNW1",
                        line: lineno,
                        detail: format!("missing !/? marker in param '{}'", p_tok),
                    })
                }
            };
            let pname = decode_word(&p_tok[..marker_pos], dict)?;
            let tail = &p_tok[marker_pos + 1..];
            let (param_type, default_val) = if let Some(after_colon) = tail.strip_prefix(':') {
                match find_unescaped_char(after_colon, '=') {
                    Some(eq) => (
                        decode_word(&after_colon[..eq], dict)?,
                        Some(decode_word(&after_colon[eq + 1..], dict)?),
                    ),
                    None => (decode_word(after_colon, dict)?, None),
                }
            } else if let Some(after_eq) = tail.strip_prefix('=') {
                ("str".to_string(), Some(decode_word(after_eq, dict)?))
            } else if tail.is_empty() {
                ("str".to_string(), None)
            } else {
                return Err(ProtocolError::ParseError {
                    format: "BNW1",
                    line: lineno,
                    detail: format!("malformed suffix '{}' in tool param", tail),
                });
            };
            params.push(ParamSig {
                name: pname,
                param_type,
                required,
                default_val,
            });
        }
    }

    Ok(ToolSig {
        name,
        mode,
        params,
        summary,
    })
}

fn parse_verifier_line(
    rest: &str,
    kind: VerifierKind,
    severity: Severity,
    dict: &[String],
    lineno: usize,
) -> Result<VerifierEntry, ProtocolError> {
    let p1 = find_unescaped_char(rest, '|').ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing first '|' on verifier line".to_string(),
    })?;
    let head = &rest[..p1];
    let after_p1 = &rest[p1 + 1..];
    let p2 = find_unescaped_char(after_p1, '|').ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing second '|' on verifier line".to_string(),
    })?;
    let pat_raw = &after_p1[..p2];
    let msg_raw = &after_p1[p2 + 1..];

    let parts = split_unescaped_char(head, ' ');
    if parts.len() != 2 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("verifier header expected 2 tokens, got {}", parts.len()),
        });
    }
    let name = decode_word(parts[0], dict)?;
    let glob = decode_word(parts[1], dict)?;
    let pattern = decode_prose(pat_raw, dict, true)?;
    let message = decode_prose(msg_raw, dict, false)?;

    Ok(VerifierEntry {
        name,
        kind,
        glob,
        pattern,
        severity,
        message,
    })
}

fn parse_memory_line(
    rest: &str,
    dict: &[String],
    lineno: usize,
) -> Result<MemoryEntry, ProtocolError> {
    let pipe = find_unescaped_char(rest, '|').ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing '|' on memory line".to_string(),
    })?;
    let head = &rest[..pipe];
    let summary_raw = &rest[pipe + 1..];
    let parts = split_unescaped_char(head, ' ');
    if parts.len() != 2 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: "memory line requires kind and key".to_string(),
        });
    }
    let kind_ch = parts[0].chars().next().ok_or_else(|| ProtocolError::ParseError {
        format: "BNW1",
        line: lineno,
        detail: "missing memory kind".to_string(),
    })?;
    if parts[0].len() != 1 {
        return Err(ProtocolError::ParseError {
            format: "BNW1",
            line: lineno,
            detail: format!("invalid memory kind '{}'", parts[0]),
        });
    }
    let kind = MemoryKind::from_code(kind_ch)?;
    let key = decode_word(parts[1], dict)?;
    let summary = decode_prose(summary_raw, dict, false)?;

    Ok(MemoryEntry { kind, key, summary })
}

// =========================================================================
// Greedy Lossless Phrase Macro Dictionary (@d 0..9, a..z)
// =========================================================================

fn collect_non_cartridge_frame_strings(frame: &Frame) -> Vec<String> {
    let mut out = Vec::new();
    match &frame.body {
        FrameBody::Empty | FrameBody::CartridgeLoadout(_) => {}
        FrameBody::Text(s) => out.push(s.clone()),
        FrameBody::Table(tb) => {
            out.extend(tb.fields.iter().cloned());
            for row in &tb.rows {
                out.extend(row.iter().cloned());
            }
        }
        FrameBody::SignedTask(st) => {
            out.push(st.opcode.clone());
            out.push(st.ledger_id.clone());
            out.push(st.spec_id.clone());
            out.push(st.target.clone());
            out.extend(st.invariants.iter().cloned());
            out.extend(st.avoids.iter().cloned());
            if let Some(ref g) = st.gate {
                out.push(g.clone());
            }
        }
        FrameBody::LatentRef(lat) => {
            out.push(lat.target_model.clone());
        }
    }
    out
}

fn collect_cartridge_strings(c: &CartridgeEntry) -> Vec<String> {
    let mut out = Vec::new();
    for r in &c.rules {
        out.push(r.id.clone());
        out.push(r.text.clone());
        if let Some(ref p) = r.prefer {
            out.push(p.clone());
        }
        if let Some(ref a) = r.avoid {
            out.push(a.clone());
        }
    }
    for t in &c.tools {
        let prefix = format!("{}.", c.id);
        if let Some(suffix) = t.name.strip_prefix(&prefix) {
            if !suffix.is_empty() && !suffix.starts_with('.') {
                out.push(suffix.to_string());
            } else {
                out.push(t.name.clone());
            }
        } else {
            out.push(t.name.clone());
        }
        out.push(t.summary.clone());
        for p in &t.params {
            out.push(p.name.clone());
            out.push(p.param_type.clone());
            if let Some(ref dv) = p.default_val {
                out.push(dv.clone());
            }
        }
    }
    for v in &c.verifiers {
        out.push(v.name.clone());
        out.push(v.glob.clone());
        out.push(v.pattern.clone());
        out.push(v.message.clone());
    }
    for m in &c.memory {
        out.push(m.key.clone());
        out.push(m.summary.clone());
    }
    out
}

fn collect_corpus_strings(env: &Envelope) -> Vec<String> {
    let mut out = Vec::new();
    if !env.session_id.is_empty() {
        out.push(env.session_id.clone());
    }
    for frame in &env.frames {
        out.push(frame.name.clone());
        for (k, v) in &frame.attributes {
            out.push(k.clone());
            out.push(v.clone());
        }
        match &frame.body {
            FrameBody::CartridgeLoadout(cl) => {
                for c in &cl.mounted {
                    out.push(c.id.clone());
                    out.push(c.version.clone());
                    out.extend(c.inherits.iter().cloned());
                    for (k, v) in &c.dep_triggers {
                        out.push(k.clone());
                        out.push(v.clone());
                    }
                    out.extend(collect_cartridge_strings(c));
                }
            }
            _ => out.extend(collect_non_cartridge_frame_strings(frame)),
        }
    }
    out
}

fn is_macro_safe(s: &str) -> bool {
    !s.is_empty()
        && !s.contains('\n')
        && !s.contains('\r')
        && !s.contains('\t')
        && !s.contains('\\')
        && !s.contains('~')
        && !s.contains('\0')
}

fn boundary_slices(seg: &str) -> Vec<&str> {
    let mut bounds: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    let mut in_word = false;
    for (idx, ch) in seg.char_indices() {
        let is_w = ch.is_ascii_alphanumeric() || ch == '_';
        if let Some(s) = start {
            if is_w != in_word || (!is_w && ch == ' ') {
                bounds.push((s, idx));
                start = Some(idx);
                in_word = is_w;
            }
        } else {
            start = Some(idx);
            in_word = is_w;
        }
    }
    if let Some(s) = start {
        bounds.push((s, seg.len()));
    }

    let mut slices = Vec::new();
    let max_span = 8usize;
    for i in 0..bounds.len() {
        let s0 = bounds[i].0;
        let limit = (i + max_span).min(bounds.len());
        for &(_, e) in bounds.iter().take(limit).skip(i) {
            let cand = &seg[s0..e];
            let trimmed = cand.trim();
            if trimmed.len() >= 6 && is_macro_safe(trimmed) {
                slices.push(trimmed);
            }
            if cand.len() >= 6 && cand.len() != trimmed.len() && is_macro_safe(cand) {
                slices.push(cand);
            }
        }
    }
    slices
}

fn cand_token_len(s: &str, cache: &mut HashMap<String, usize>) -> usize {
    if let Some(&cached) = cache.get(s) {
        return cached;
    }
    let toks = crate::tokenizer::count_cl100k_tokens(s).unwrap_or_else(|_| s.len().div_ceil(4));
    cache.insert(s.to_string(), toks);
    toks
}

fn build_phrase_dict(env: &Envelope) -> Vec<String> {
    build_phrase_dict_inner(collect_corpus_strings(env), false)
}

fn build_phrase_dict_from_strings_bpe(corpus: Vec<String>) -> Vec<String> {
    build_phrase_dict_inner(corpus, true)
}

fn build_phrase_dict_inner(corpus: Vec<String>, bpe_exact: bool) -> Vec<String> {
    let mut work: Vec<String> = corpus
        .into_iter()
        .map(|s| s.replace('~', "~~"))
        .collect();
    let mut dict = Vec::new();
    let mut tok_cache: HashMap<String, usize> = HashMap::new();

    for _ in 0..MAX_MACROS {
        let mut candidates: HashSet<String> = HashSet::new();
        let mut seen_once: HashSet<String> = HashSet::new();

        for w in &work {
            for seg in w.split('\0') {
                if seg.len() < 6 {
                    continue;
                }
                let mut local_seen: HashSet<&str> = HashSet::new();
                if is_macro_safe(seg)
                    && local_seen.insert(seg)
                    && !seen_once.insert(seg.to_string())
                {
                    candidates.insert(seg.to_string());
                }
                for slice in boundary_slices(seg) {
                    if local_seen.insert(slice) && !seen_once.insert(slice.to_string()) {
                        candidates.insert(slice.to_string());
                    }
                }
                // If repeated within a single string, count it too
                let mut span_counts: HashMap<&str, usize> = HashMap::new();
                for slice in boundary_slices(seg) {
                    let c = span_counts.entry(slice).or_insert(0);
                    *c += 1;
                    if *c >= 2 {
                        candidates.insert(slice.to_string());
                    }
                }
            }
        }

        let mut best_phrase: Option<String> = None;
        let mut best_score: isize = 0;

        for cand in candidates {
            let mut total_matches = 0usize;
            for w in &work {
                if w.len() >= cand.len() {
                    total_matches += w.matches(&cand).count();
                }
            }
            if total_matches < 2 {
                continue;
            }
            let cnt_i = total_matches as isize;
            let (net_saved, min_threshold) = if bpe_exact {
                let cand_toks = cand_token_len(&cand, &mut tok_cache);
                if cand_toks < 3 {
                    continue;
                }
                let tok_i = cand_toks as isize;
                ((tok_i - 2) * cnt_i - (tok_i + 3), 2isize)
            } else {
                let len_i = cand.len() as isize;
                ((len_i - 2) * cnt_i - (len_i + 3), 8isize)
            };
            if net_saved >= min_threshold {
                let better = match &best_phrase {
                    None => true,
                    Some(prev) => {
                        net_saved > best_score
                            || (net_saved == best_score
                                && (cand.len() > prev.len()
                                    || (cand.len() == prev.len() && cand < *prev)))
                    }
                };
                if better {
                    best_score = net_saved;
                    best_phrase = Some(cand);
                }
            }
        }

        let Some(chosen) = best_phrase else {
            break;
        };

        for w in &mut work {
            if w.contains(&chosen) {
                *w = w.replace(&chosen, "\0");
            }
        }
        dict.push(chosen);
    }

    dict
}

fn apply_macros_encode(s: &str, dict: &[String]) -> String {
    let mut cur = s.replace('~', "~~");
    for (idx, phrase) in dict.iter().enumerate() {
        if cur.contains(phrase) {
            if let Some(sc) = slot_char(idx) {
                let marker = format!("~{}", sc);
                cur = cur.replace(phrase, &marker);
            }
        }
    }
    cur
}

fn expand_macros_decode(s: &str, dict: &[String]) -> Result<String, ProtocolError> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '~' {
            let next = chars.next().ok_or_else(|| {
                ProtocolError::ValidationError("dangling trailing '~' in BNW1".to_string())
            })?;
            if next == '~' {
                out.push('~');
            } else if let Some(idx) = slot_index(next) {
                let phrase = dict.get(idx).ok_or_else(|| {
                    ProtocolError::ValidationError(format!("unknown @d macro ~{}", next))
                })?;
                out.push_str(phrase);
            } else {
                return Err(ProtocolError::ValidationError(format!(
                    "invalid macro marker ~{} in BNW1",
                    next
                )));
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn encode_raw_word(s: &str, stops: &[char]) -> String {
    if s.is_empty() {
        return "\\e".to_string();
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' ' => out.push_str("\\ "),
            c if stops.contains(&c) => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

fn encode_word(s: &str, dict: &[String], stops: &[char]) -> String {
    if s.is_empty() {
        return "\\e".to_string();
    }
    let macroed = apply_macros_encode(s, dict);
    encode_raw_word(&macroed, stops)
}

fn encode_cell(s: &str, dict: &[String]) -> String {
    if s.is_empty() {
        return String::new();
    }
    let macroed = apply_macros_encode(s, dict);
    let mut out = String::with_capacity(macroed.len());
    for ch in macroed.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn encode_prose(s: &str, dict: &[String], escape_pipe: bool) -> String {
    let macroed = apply_macros_encode(s, dict);
    escape_regex_safe(&macroed, escape_pipe)
}

fn escape_regex_safe(s: &str, escape_pipe: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '|' if escape_pipe => out.push_str("\\|"),
            '\\' => {
                let needs_escape = match chars.peek().copied() {
                    Some('n' | 'r' | 't' | '\\' | '\n' | '\r' | '\t') | None => true,
                    Some('|') if escape_pipe => true,
                    _ => false,
                };
                if needs_escape {
                    out.push_str("\\\\");
                } else {
                    out.push('\\');
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn unescape_raw_word(raw: &str) -> Result<String, ProtocolError> {
    if raw == "\\e" {
        return Ok(String::new());
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => {
                    return Err(ProtocolError::ValidationError(
                        "dangling trailing backslash in BNW1 word".to_string(),
                    ))
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn unescape_regex_safe(raw: &str, unescape_pipe: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek().copied() {
                Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('r') => {
                    chars.next();
                    out.push('\r');
                }
                Some('t') => {
                    chars.next();
                    out.push('\t');
                }
                Some('\\') => {
                    chars.next();
                    out.push('\\');
                }
                Some('|') if unescape_pipe => {
                    chars.next();
                    out.push('|');
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn decode_word(raw: &str, dict: &[String]) -> Result<String, ProtocolError> {
    if raw == "\\e" {
        return Ok(String::new());
    }
    let unescaped = unescape_raw_word(raw)?;
    expand_macros_decode(&unescaped, dict)
}

fn decode_cell(raw: &str, dict: &[String]) -> Result<String, ProtocolError> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    decode_word(raw, dict)
}

fn decode_prose(raw: &str, dict: &[String], unescape_pipe: bool) -> Result<String, ProtocolError> {
    let unescaped = unescape_regex_safe(raw, unescape_pipe);
    expand_macros_decode(&unescaped, dict)
}

fn split_unescaped_char(input: &str, delim: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut iter = input.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if ch == '\\' {
            let _ = iter.next();
            continue;
        }
        if ch == delim {
            out.push(&input[start..idx]);
            start = idx + delim.len_utf8();
        }
    }
    out.push(&input[start..]);
    out
}

fn find_unescaped_char(input: &str, target: char) -> Option<usize> {
    let mut iter = input.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if ch == '\\' {
            let _ = iter.next();
            continue;
        }
        if ch == target {
            return Some(idx);
        }
    }
    None
}
