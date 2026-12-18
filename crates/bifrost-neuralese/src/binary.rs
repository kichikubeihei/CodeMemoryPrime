use crate::error::ProtocolError;
use crate::ir::{
    CartridgeEntry, CartridgeLoadout, Envelope, Frame, FrameBody, FrameKind, LatentAttachment,
    LatentFormat, MemoryEntry, MemoryKind, ParamSig, Priority, Provenance, RuleEntry, RuleKind,
    Severity, SignedTaskPayload, TablePayload, ToolMode, ToolSig, TrustTier, VerifierEntry,
    VerifierKind, SCHEMA_VERSION,
};
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};

pub const BF30_MAGIC: [u8; 4] = *b"BF30";
pub const BF30_VERSION: u16 = SCHEMA_VERSION;
pub const HEADER_SIZE: usize = 40;
pub const SLOT_SIZE: usize = 32;
pub const CHUNK_DIR_ENTRY_SIZE: usize = 20;

pub const FLAG_COMPRESSED: u16 = 0x0001;
pub const FLAG_PROVENANCE: u16 = 0x0002;
pub const FLAG_LATENT: u16 = 0x0004;
pub const FLAG_INTERN_U16: u16 = 0x0008;
const ALLOWED_HEADER_FLAGS: u16 =
    FLAG_COMPRESSED | FLAG_PROVENANCE | FLAG_LATENT | FLAG_INTERN_U16;

const SLOT_FLAG_HAS_METRICS: u8 = 0x01;
const COMP_RAW: u8 = 0;
const COMP_DEFLATE: u8 = 1;

/// Configuration options for encoding `BF30` buffers.
#[derive(Debug, Clone, Copy)]
pub struct Bf30Options {
    pub chunk_size: usize,
    pub compress_chunks: bool,
}

impl Default for Bf30Options {
    fn default() -> Self {
        Self {
            chunk_size: 128,
            compress_chunks: true,
        }
    }
}

struct InternBuilder {
    list: Vec<String>,
    map: HashMap<String, u32>,
    total_utf8_bytes: usize,
}

impl InternBuilder {
    fn new() -> Self {
        Self {
            list: Vec::new(),
            map: HashMap::new(),
            total_utf8_bytes: 0,
        }
    }

    fn intern(&mut self, s: &str) -> Result<u32, ProtocolError> {
        if let Some(&idx) = self.map.get(s) {
            return Ok(idx);
        }
        let idx = u32::try_from(self.list.len()).map_err(|_| {
            ProtocolError::ValidationError("intern table exceeded u32::MAX entries".to_string())
        })?;
        self.total_utf8_bytes = self.total_utf8_bytes.saturating_add(s.len());
        let owned = s.to_string();
        self.list.push(owned.clone());
        self.map.insert(owned, idx);
        Ok(idx)
    }

    fn fits_u16(&self) -> bool {
        self.total_utf8_bytes <= u16::MAX as usize
    }

    fn serialize(&self, use_u16: bool) -> Result<Vec<u8>, ProtocolError> {
        let count = self.list.len() as u32;
        let entry_size = if use_u16 { 2 } else { 4 };
        let mut out =
            Vec::with_capacity(4 + (self.list.len() + 1) * entry_size + self.total_utf8_bytes);
        out.extend_from_slice(&count.to_le_bytes());

        let mut cursor = 0u32;
        if use_u16 {
            out.extend_from_slice(&(cursor as u16).to_le_bytes());
        } else {
            out.extend_from_slice(&cursor.to_le_bytes());
        }
        for s in &self.list {
            let add = u32::try_from(s.len()).map_err(|_| {
                ProtocolError::ValidationError("string pool exceeded u32::MAX bytes".to_string())
            })?;
            cursor = cursor.checked_add(add).ok_or_else(|| {
                ProtocolError::ValidationError("string pool offset overflow".to_string())
            })?;
            if use_u16 {
                let off16 = u16::try_from(cursor).map_err(|_| {
                    ProtocolError::ValidationError("intern_u16 offset overflow".to_string())
                })?;
                out.extend_from_slice(&off16.to_le_bytes());
            } else {
                out.extend_from_slice(&cursor.to_le_bytes());
            }
        }
        for s in &self.list {
            out.extend_from_slice(s.as_bytes());
        }
        Ok(out)
    }
}

struct ChunkDirEntry {
    data_offset: u32,
    stored_len: u32,
    raw_len: u32,
    chunk_crc32: u32,
    compression: u8,
}

struct RawSlotMeta {
    id: u64,
    ts_delta: i32,
    kind: u8,
    priority: u8,
    body_tag: u8,
    slot_flags: u8,
    name_intern_idx: u32,
    chunk_id: u16,
    metrics_idx: u16,
    in_chunk_offset: u32,
    in_chunk_len: u32,
}

struct EncodedChunk {
    data: Vec<u8>,
    raw_len: u32,
    crc32: u32,
    compression: u8,
}

/// Encodes a validated `Envelope` into alignment-safe little-endian `BF30` bytes.
pub fn encode_bf30(env: &Envelope, opts: Bf30Options) -> Result<Vec<u8>, ProtocolError> {
    env.validate()?;
    let chunk_size = opts.chunk_size.max(1);
    let mut intern = InternBuilder::new();
    let session_intern_idx = intern.intern(&env.session_id)?;

    let prov_signer_idx = match &env.provenance {
        Some(p) => Some(intern.intern(&p.signer_id)?),
        None => None,
    };

    let mut metrics_pool: Vec<[f32; 4]> = Vec::new();
    let mut raw_slots: Vec<RawSlotMeta> = Vec::with_capacity(env.frames.len());
    let mut has_latent = false;

    let frame_chunks = if env.frames.is_empty() {
        Vec::new()
    } else {
        env.frames.chunks(chunk_size).collect::<Vec<_>>()
    };
    if frame_chunks.len() > u16::MAX as usize {
        return Err(ProtocolError::ValidationError(
            "chunk count exceeded u16::MAX".to_string(),
        ));
    }

    let mut enc_chunks: Vec<EncodedChunk> = Vec::with_capacity(frame_chunks.len());
    let mut any_compressed = false;
    let mut chunk_buf = Vec::with_capacity(4096);

    for (chunk_idx_usize, chunk_frames) in frame_chunks.iter().enumerate() {
        let chunk_id = chunk_idx_usize as u16;
        chunk_buf.clear();

        for frame in *chunk_frames {
            let name_intern_idx = intern.intern(&frame.name)?;
            let mut slot_flags = 0u8;
            let is_zero_metrics = frame.metrics.iter().all(|&m| m == 0.0);
            let metrics_idx = if is_zero_metrics {
                u16::MAX
            } else {
                slot_flags |= SLOT_FLAG_HAS_METRICS;
                if metrics_pool.len() >= u16::MAX as usize {
                    return Err(ProtocolError::ValidationError(
                        "non-zero metrics pool exceeded 65534 entries".to_string(),
                    ));
                }
                let idx = metrics_pool.len() as u16;
                let norm = [
                    if frame.metrics[0] == 0.0 { 0.0 } else { frame.metrics[0] },
                    if frame.metrics[1] == 0.0 { 0.0 } else { frame.metrics[1] },
                    if frame.metrics[2] == 0.0 { 0.0 } else { frame.metrics[2] },
                    if frame.metrics[3] == 0.0 { 0.0 } else { frame.metrics[3] },
                ];
                metrics_pool.push(norm);
                idx
            };

            let in_chunk_offset = u32::try_from(chunk_buf.len()).map_err(|_| {
                ProtocolError::ValidationError("chunk buffer exceeded u32::MAX".to_string())
            })?;

            write_var_u32(&mut chunk_buf, frame.attributes.len() as u32);
            for (k, v) in &frame.attributes {
                write_var_u32(&mut chunk_buf, intern.intern(k)?);
                write_var_u32(&mut chunk_buf, intern.intern(v)?);
            }

            if matches!(frame.body, FrameBody::LatentRef(_)) {
                has_latent = true;
            }
            encode_frame_body(&mut chunk_buf, &frame.body, &mut intern)?;

            let in_chunk_end = u32::try_from(chunk_buf.len()).map_err(|_| {
                ProtocolError::ValidationError("chunk buffer exceeded u32::MAX".to_string())
            })?;
            let in_chunk_len = in_chunk_end - in_chunk_offset;

            raw_slots.push(RawSlotMeta {
                id: frame.id,
                ts_delta: frame.timestamp_delta,
                kind: frame.kind.as_u8(),
                priority: frame.priority.as_u8(),
                body_tag: frame.body.tag_u8(),
                slot_flags,
                name_intern_idx,
                chunk_id,
                metrics_idx,
                in_chunk_offset,
                in_chunk_len,
            });
        }

        let raw_len = u32::try_from(chunk_buf.len()).map_err(|_| {
            ProtocolError::ValidationError("chunk raw_len exceeded u32::MAX".to_string())
        })?;
        let crc = crc32fast::hash(&chunk_buf);

        if opts.compress_chunks && chunk_buf.len() >= 64 {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::new(3));
            enc.write_all(&chunk_buf)
                .map_err(|e| ProtocolError::CompressionError(e.to_string()))?;
            let deflated = enc
                .finish()
                .map_err(|e| ProtocolError::CompressionError(e.to_string()))?;
            if deflated.len() < chunk_buf.len() {
                any_compressed = true;
                enc_chunks.push(EncodedChunk {
                    data: deflated,
                    raw_len,
                    crc32: crc,
                    compression: COMP_DEFLATE,
                });
                continue;
            }
        }

        enc_chunks.push(EncodedChunk {
            data: chunk_buf.clone(),
            raw_len,
            crc32: crc,
            compression: COMP_RAW,
        });
    }

    finalize_bf30_buffer(
        env,
        session_intern_idx,
        prov_signer_idx,
        has_latent,
        any_compressed,
        &intern,
        &metrics_pool,
        &raw_slots,
        &enc_chunks,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_bf30_buffer(
    env: &Envelope,
    session_intern_idx: u32,
    prov_signer_idx: Option<u32>,
    has_latent: bool,
    any_compressed: bool,
    intern: &InternBuilder,
    metrics_pool: &[[f32; 4]],
    raw_slots: &[RawSlotMeta],
    enc_chunks: &[EncodedChunk],
) -> Result<Vec<u8>, ProtocolError> {
    let use_u16_intern = intern.fits_u16();
    let intern_bytes = intern.serialize(use_u16_intern)?;

    let slots_offset = HEADER_SIZE;
    let slots_bytes_len = raw_slots.len() * SLOT_SIZE;
    let metrics_offset = slots_offset + slots_bytes_len;
    let metrics_bytes_len = 4 + metrics_pool.len() * 16;
    let intern_offset = metrics_offset + metrics_bytes_len;
    let chunk_index_offset = intern_offset + intern_bytes.len();
    let chunk_dir_bytes_len = 4 + enc_chunks.len() * CHUNK_DIR_ENTRY_SIZE;
    let mut cursor = chunk_index_offset + chunk_dir_bytes_len;

    let mut dir_entries = Vec::with_capacity(enc_chunks.len());
    for ch in enc_chunks {
        let data_offset = u32::try_from(cursor).map_err(|_| {
            ProtocolError::ValidationError("buffer offset exceeded u32::MAX".to_string())
        })?;
        let stored_len = u32::try_from(ch.data.len()).map_err(|_| {
            ProtocolError::ValidationError("chunk stored_len exceeded u32::MAX".to_string())
        })?;
        dir_entries.push(ChunkDirEntry {
            data_offset,
            stored_len,
            raw_len: ch.raw_len,
            chunk_crc32: ch.crc32,
            compression: ch.compression,
        });
        cursor += ch.data.len();
    }

    let provenance_offset = cursor;
    let mut prov_block = Vec::with_capacity(4 + 1 + 100);
    prov_block.extend_from_slice(&session_intern_idx.to_le_bytes());
    match (&env.provenance, prov_signer_idx) {
        (Some(p), Some(s_idx)) => {
            prov_block.push(1);
            prov_block.extend_from_slice(&s_idx.to_le_bytes());
            prov_block.extend_from_slice(&p.created_epoch.to_le_bytes());
            prov_block.extend_from_slice(&p.ttl_secs.to_le_bytes());
            let ir_bytes = decode_fixed_hex::<32>(&p.ir_blake3_hex, "ir_blake3_hex")?;
            let en_bytes = decode_fixed_hex::<32>(&p.audit_en_blake3_hex, "audit_en_blake3_hex")?;
            let mac_bytes = decode_fixed_hex::<16>(&p.mac_hex, "mac_hex")?;
            prov_block.extend_from_slice(&ir_bytes);
            prov_block.extend_from_slice(&en_bytes);
            prov_block.extend_from_slice(&mac_bytes);
        }
        _ => {
            prov_block.push(0);
        }
    }

    let mut flags = 0u16;
    if any_compressed {
        flags |= FLAG_COMPRESSED;
    }
    if env.provenance.is_some() {
        flags |= FLAG_PROVENANCE;
    }
    if has_latent {
        flags |= FLAG_LATENT;
    }
    if use_u16_intern {
        flags |= FLAG_INTERN_U16;
    }

    let total_len = provenance_offset + prov_block.len() + 32;
    let mut out = Vec::with_capacity(total_len);

    // Header [0..40]
    out.extend_from_slice(&BF30_MAGIC);
    out.extend_from_slice(&BF30_VERSION.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(raw_slots.len() as u32).to_le_bytes());
    out.extend_from_slice(&env.epoch_base.to_le_bytes());
    out.extend_from_slice(&(intern_offset as u32).to_le_bytes());
    out.extend_from_slice(&(chunk_index_offset as u32).to_le_bytes());
    out.extend_from_slice(&(provenance_offset as u32).to_le_bytes());
    out.extend_from_slice(&(metrics_offset as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // 32-byte Hot Slot Array
    for s in raw_slots {
        out.extend_from_slice(&s.id.to_le_bytes());
        out.extend_from_slice(&s.ts_delta.to_le_bytes());
        out.push(s.kind);
        out.push(s.priority);
        out.push(s.body_tag);
        out.push(s.slot_flags);
        out.extend_from_slice(&s.name_intern_idx.to_le_bytes());
        out.extend_from_slice(&s.chunk_id.to_le_bytes());
        out.extend_from_slice(&s.metrics_idx.to_le_bytes());
        out.extend_from_slice(&s.in_chunk_offset.to_le_bytes());
        out.extend_from_slice(&s.in_chunk_len.to_le_bytes());
    }

    // Metrics pool
    out.extend_from_slice(&(metrics_pool.len() as u32).to_le_bytes());
    for m in metrics_pool {
        for f in m {
            out.extend_from_slice(&f.to_bits().to_le_bytes());
        }
    }

    // Intern table
    out.extend_from_slice(&intern_bytes);

    // Chunk directory + chunk data
    out.extend_from_slice(&(dir_entries.len() as u32).to_le_bytes());
    for d in &dir_entries {
        out.extend_from_slice(&d.data_offset.to_le_bytes());
        out.extend_from_slice(&d.stored_len.to_le_bytes());
        out.extend_from_slice(&d.raw_len.to_le_bytes());
        out.extend_from_slice(&d.chunk_crc32.to_le_bytes());
        out.push(d.compression);
        out.extend_from_slice(&[0u8; 3]);
    }
    for ch in enc_chunks {
        out.extend_from_slice(&ch.data);
    }

    // Session & provenance
    out.extend_from_slice(&prov_block);

    let mut crc_hasher = crc32fast::Hasher::new();
    crc_hasher.update(&out[0..36]);
    crc_hasher.update(&out[40..]);
    let crc = crc_hasher.finalize();
    out[36..40].copy_from_slice(&crc.to_le_bytes());

    let body_blake3 = blake3::hash(&out);
    out.extend_from_slice(body_blake3.as_bytes());
    Ok(out)
}

fn decode_fixed_hex<const N: usize>(s: &str, label: &str) -> Result<[u8; N], ProtocolError> {
    let bytes = hex::decode(s).map_err(|e| {
        ProtocolError::ValidationError(format!("invalid hex for {}: {}", label, e))
    })?;
    if bytes.len() != N {
        return Err(ProtocolError::ValidationError(format!(
            "expected {} bytes for {}, got {}",
            N,
            label,
            bytes.len()
        )));
    }
    let mut arr = [0u8; N];
    arr.copy_from_slice(&bytes);
    Ok(arr)
}

fn write_var_u32(buf: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        buf.push(((v as u8) & 0x7F) | 0x80);
        v >>= 7;
    }
    buf.push(v as u8);
}

fn encode_frame_body(
    buf: &mut Vec<u8>,
    body: &FrameBody,
    intern: &mut InternBuilder,
) -> Result<(), ProtocolError> {
    match body {
        FrameBody::Empty => Ok(()),
        FrameBody::Text(s) => write_len_str(buf, s),
        FrameBody::CartridgeLoadout(cl) => {
            write_var_u32(buf, cl.mounted.len() as u32);
            for c in &cl.mounted {
                write_var_u32(buf, intern.intern(&c.id)?);
                write_var_u32(buf, intern.intern(&c.version)?);
                buf.push(c.trust.as_u8());
                write_var_u32(buf, c.inherits.len() as u32);
                for inh in &c.inherits {
                    write_var_u32(buf, intern.intern(inh)?);
                }
                write_var_u32(buf, c.dep_triggers.len() as u32);
                for (k, v) in &c.dep_triggers {
                    write_var_u32(buf, intern.intern(k)?);
                    write_var_u32(buf, intern.intern(v)?);
                }
                write_var_u32(buf, c.rules.len() as u32);
                for r in &c.rules {
                    write_var_u32(buf, intern.intern(&r.id)?);
                    buf.push(r.kind.as_u8());
                    write_len_str(buf, &r.text)?;
                    write_opt_len_str(buf, r.prefer.as_deref())?;
                    write_opt_len_str(buf, r.avoid.as_deref())?;
                    buf.extend_from_slice(&r.alpha.to_le_bytes());
                    buf.extend_from_slice(&r.beta.to_le_bytes());
                }
                write_var_u32(buf, c.tools.len() as u32);
                for t in &c.tools {
                    write_var_u32(buf, intern.intern(&t.name)?);
                    buf.push(t.mode.as_u8());
                    write_var_u32(buf, t.params.len() as u32);
                    for p in &t.params {
                        write_var_u32(buf, intern.intern(&p.name)?);
                        write_var_u32(buf, intern.intern(&p.param_type)?);
                        buf.push(u8::from(p.required));
                        write_opt_len_str(buf, p.default_val.as_deref())?;
                    }
                    write_len_str(buf, &t.summary)?;
                }
                write_var_u32(buf, c.verifiers.len() as u32);
                for v in &c.verifiers {
                    write_var_u32(buf, intern.intern(&v.name)?);
                    buf.push(v.kind.as_u8());
                    write_var_u32(buf, intern.intern(&v.glob)?);
                    write_len_str(buf, &v.pattern)?;
                    buf.push(v.severity.as_u8());
                    write_len_str(buf, &v.message)?;
                }
                write_var_u32(buf, c.memory.len() as u32);
                for m in &c.memory {
                    buf.push(m.kind.as_u8());
                    write_var_u32(buf, intern.intern(&m.key)?);
                    write_len_str(buf, &m.summary)?;
                }
            }
            Ok(())
        }
        FrameBody::Table(tb) => {
            write_var_u32(buf, tb.fields.len() as u32);
            for f in &tb.fields {
                write_var_u32(buf, intern.intern(f)?);
            }
            write_var_u32(buf, tb.rows.len() as u32);
            for row in &tb.rows {
                for cell in row {
                    write_len_str(buf, cell)?;
                }
            }
            Ok(())
        }
        FrameBody::SignedTask(st) => {
            write_var_u32(buf, intern.intern(&st.opcode)?);
            write_var_u32(buf, intern.intern(&st.ledger_id)?);
            write_len_str(buf, &st.spec_id)?;
            write_var_u32(buf, intern.intern(&st.target)?);
            write_var_u32(buf, st.invariants.len() as u32);
            for inv in &st.invariants {
                write_var_u32(buf, intern.intern(inv)?);
            }
            write_var_u32(buf, st.avoids.len() as u32);
            for av in &st.avoids {
                write_var_u32(buf, intern.intern(av)?);
            }
            write_opt_len_str(buf, st.gate.as_deref())?;
            buf.extend_from_slice(&st.ttl_epoch.to_le_bytes());
            Ok(())
        }
        FrameBody::LatentRef(lat) => {
            buf.push(lat.format.as_u8());
            write_var_u32(buf, intern.intern(&lat.target_model)?);
            buf.extend_from_slice(&lat.tensor_bytes_len.to_le_bytes());
            let hash_bytes = decode_fixed_hex::<32>(&lat.tensor_blake3, "tensor_blake3")?;
            buf.extend_from_slice(&hash_bytes);
            buf.push(u8::from(lat.lazarus_audited));
            write_var_u32(buf, lat.fallback_rules_count);
            match &lat.inline_blob {
                Some(blob) => {
                    buf.push(1);
                    let len = u32::try_from(blob.len()).map_err(|_| {
                        ProtocolError::ValidationError("inline_blob exceeded u32::MAX".to_string())
                    })?;
                    write_var_u32(buf, len);
                    buf.extend_from_slice(blob);
                }
                None => buf.push(0),
            }
            Ok(())
        }
    }
}

fn write_len_str(buf: &mut Vec<u8>, s: &str) -> Result<(), ProtocolError> {
    let len = u32::try_from(s.len()).map_err(|_| {
        ProtocolError::ValidationError("string exceeded u32::MAX bytes".to_string())
    })?;
    write_var_u32(buf, len);
    buf.extend_from_slice(s.as_bytes());
    Ok(())
}

fn write_opt_len_str(buf: &mut Vec<u8>, opt: Option<&str>) -> Result<(), ProtocolError> {
    match opt {
        Some(s) => {
            buf.push(1);
            write_len_str(buf, s)
        }
        None => {
            buf.push(0);
            Ok(())
        }
    }
}

/// Zero-copy, alignment-safe read-only view over a `BF30` binary buffer.
pub struct Bf30View<'a> {
    buf: &'a [u8],
    flags: u16,
    frame_count: usize,
    epoch_base: i64,
    metrics_offset: usize,
    metrics_count: usize,
    intern_u16: bool,
    intern_count: usize,
    intern_offsets_start: usize,
    intern_pool_start: usize,
    chunk_index_offset: usize,
    chunk_count: usize,
    provenance_offset: usize,
}

impl<'a> Bf30View<'a> {
    /// Parses and validates a `BF30` buffer with zero heap allocations and strict covert-channel checks.
    pub fn parse(buf: &'a [u8]) -> Result<Self, ProtocolError> {
        if buf.len() < HEADER_SIZE + 32 {
            return Err(ProtocolError::TruncatedBuffer {
                needed: HEADER_SIZE + 32,
                actual: buf.len(),
            });
        }
        if buf[0..4] != BF30_MAGIC {
            return Err(ProtocolError::InvalidMagic);
        }
        let version = read_u16_le(buf, 4)?;
        if version != BF30_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let flags = read_u16_le(buf, 6)?;
        if (flags & !ALLOWED_HEADER_FLAGS) != 0 {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "unknown BF30 header flag bits set: 0x{:04x}",
                flags & !ALLOWED_HEADER_FLAGS
            )));
        }

        let frame_count = read_u32_le(buf, 8)? as usize;
        let epoch_base = read_i64_le(buf, 12)?;
        let intern_offset = read_u32_le(buf, 20)? as usize;
        let chunk_index_offset = read_u32_le(buf, 24)? as usize;
        let provenance_offset = read_u32_le(buf, 28)? as usize;
        let metrics_offset = read_u32_le(buf, 32)? as usize;
        let stored_crc = read_u32_le(buf, 36)?;

        let blake_start = buf.len() - 32;
        let expected_blake = blake3::hash(&buf[..blake_start]);
        if expected_blake.as_bytes() != &buf[blake_start..] {
            return Err(ProtocolError::ChecksumMismatch(
                "BF30 body BLAKE3 mismatch".to_string(),
            ));
        }

        let mut crc_hasher = crc32fast::Hasher::new();
        crc_hasher.update(&buf[0..36]);
        crc_hasher.update(&buf[40..blake_start]);
        let actual_crc = crc_hasher.finalize();
        if actual_crc != stored_crc {
            return Err(ProtocolError::ChecksumMismatch(format!(
                "BF30 CRC32 mismatch: expected 0x{:08x}, got 0x{:08x}",
                stored_crc, actual_crc
            )));
        }

        let slots_end = HEADER_SIZE
            .checked_add(frame_count.checked_mul(SLOT_SIZE).ok_or_else(|| {
                ProtocolError::CovertChannelViolation("frame_count overflow".to_string())
            })?)
            .ok_or_else(|| ProtocolError::CovertChannelViolation("slots_end overflow".to_string()))?;

        if metrics_offset != slots_end {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "gap or overlap before metrics_offset: expected {}, got {}",
                slots_end, metrics_offset
            )));
        }
        if metrics_offset + 4 > blake_start {
            return Err(ProtocolError::TruncatedBuffer {
                needed: metrics_offset + 4,
                actual: blake_start,
            });
        }
        let metrics_count = read_u32_le(buf, metrics_offset)? as usize;
        let metrics_end = metrics_offset
            .checked_add(4)
            .and_then(|v| v.checked_add(metrics_count.checked_mul(16)?))
            .ok_or_else(|| ProtocolError::CovertChannelViolation("metrics_end overflow".to_string()))?;

        if intern_offset != metrics_end {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "gap or overlap before intern_offset: expected {}, got {}",
                metrics_end, intern_offset
            )));
        }
        if intern_offset + 4 > blake_start {
            return Err(ProtocolError::TruncatedBuffer {
                needed: intern_offset + 4,
                actual: blake_start,
            });
        }

        let intern_u16 = (flags & FLAG_INTERN_U16) != 0;
        let entry_size = if intern_u16 { 2 } else { 4 };
        let intern_count = read_u32_le(buf, intern_offset)? as usize;
        let intern_offsets_start = intern_offset + 4;
        let offsets_bytes = (intern_count + 1).checked_mul(entry_size).ok_or_else(|| {
            ProtocolError::CovertChannelViolation("intern_count overflow".to_string())
        })?;
        let intern_pool_start = intern_offsets_start.checked_add(offsets_bytes).ok_or_else(|| {
            ProtocolError::CovertChannelViolation("intern_pool_start overflow".to_string())
        })?;
        if intern_pool_start > blake_start {
            return Err(ProtocolError::TruncatedBuffer {
                needed: intern_pool_start,
                actual: blake_start,
            });
        }
        let first_intern_off = if intern_u16 {
            read_u16_le(buf, intern_offsets_start)? as usize
        } else {
            read_u32_le(buf, intern_offsets_start)? as usize
        };
        if first_intern_off != 0 {
            return Err(ProtocolError::CovertChannelViolation(
                "intern table offsets[0] must be 0".to_string(),
            ));
        }
        let total_intern_pool_len = if intern_u16 {
            read_u16_le(buf, intern_offsets_start + intern_count * 2)? as usize
        } else {
            read_u32_le(buf, intern_offsets_start + intern_count * 4)? as usize
        };
        let expected_chunk_index_offset = intern_pool_start
            .checked_add(total_intern_pool_len)
            .ok_or_else(|| ProtocolError::CovertChannelViolation("intern_pool end overflow".to_string()))?;
        if chunk_index_offset != expected_chunk_index_offset {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "gap or overlap before chunk_index_offset: expected {}, got {}",
                expected_chunk_index_offset, chunk_index_offset
            )));
        }
        if chunk_index_offset + 4 > blake_start {
            return Err(ProtocolError::TruncatedBuffer {
                needed: chunk_index_offset + 4,
                actual: blake_start,
            });
        }
        let chunk_count = read_u32_le(buf, chunk_index_offset)? as usize;
        let chunk_dir_end = chunk_index_offset
            .checked_add(4)
            .and_then(|v| v.checked_add(chunk_count.checked_mul(CHUNK_DIR_ENTRY_SIZE)?))
            .ok_or_else(|| ProtocolError::CovertChannelViolation("chunk_dir_end overflow".to_string()))?;
        if chunk_dir_end > provenance_offset || provenance_offset > blake_start {
            return Err(ProtocolError::CovertChannelViolation(
                "invalid chunk directory / provenance offset layout".to_string(),
            ));
        }

        for i in 0..frame_count {
            let slot_off = HEADER_SIZE + i * SLOT_SIZE;
            let slot_flags = buf[slot_off + 15];
            if (slot_flags & !SLOT_FLAG_HAS_METRICS) != 0 {
                return Err(ProtocolError::CovertChannelViolation(format!(
                    "non-zero reserved slot_flags in slot {}: 0x{:02x}",
                    i, slot_flags
                )));
            }
        }

        let mut expected_chunk_data_off = chunk_dir_end;
        for c in 0..chunk_count {
            let dir_off = chunk_index_offset + 4 + c * CHUNK_DIR_ENTRY_SIZE;
            let data_offset = read_u32_le(buf, dir_off)? as usize;
            let stored_len = read_u32_le(buf, dir_off + 4)? as usize;
            let comp = buf[dir_off + 16];
            if comp != COMP_RAW && comp != COMP_DEFLATE {
                return Err(ProtocolError::CovertChannelViolation(format!(
                    "unknown chunk {} compression tag {}",
                    c, comp
                )));
            }
            if buf[dir_off + 17] != 0 || buf[dir_off + 18] != 0 || buf[dir_off + 19] != 0 {
                return Err(ProtocolError::CovertChannelViolation(format!(
                    "non-zero reserved bytes in chunk directory {}",
                    c
                )));
            }
            if data_offset != expected_chunk_data_off {
                return Err(ProtocolError::CovertChannelViolation(format!(
                    "gap or out-of-order chunk {} data_offset: expected {}, got {}",
                    c, expected_chunk_data_off, data_offset
                )));
            }
            expected_chunk_data_off = data_offset.checked_add(stored_len).ok_or_else(|| {
                ProtocolError::CovertChannelViolation("chunk data end overflow".to_string())
            })?;
        }
        if expected_chunk_data_off != provenance_offset {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "gap between chunk data ({}) and provenance_offset ({})",
                expected_chunk_data_off, provenance_offset
            )));
        }

        let prov_payload = &buf[provenance_offset..blake_start];
        if prov_payload.len() < 5 {
            return Err(ProtocolError::TruncatedBuffer {
                needed: provenance_offset + 5,
                actual: blake_start,
            });
        }
        let has_prov = prov_payload[4];
        let expected_prov_len = match has_prov {
            0 => 5,
            1 => 5 + 4 + 8 + 8 + 32 + 32 + 16,
            other => {
                return Err(ProtocolError::CovertChannelViolation(format!(
                    "invalid provenance presence byte: {}",
                    other
                )))
            }
        };
        if prov_payload.len() != expected_prov_len {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "trailing or malformed bytes in provenance trailer: expected {}, got {}",
                expected_prov_len,
                prov_payload.len()
            )));
        }

        let has_prov_flag = (flags & FLAG_PROVENANCE) != 0;
        if (has_prov == 1) != has_prov_flag {
            return Err(ProtocolError::CovertChannelViolation(
                "FLAG_PROVENANCE mismatches provenance trailer presence".to_string(),
            ));
        }

        Ok(Self {
            buf,
            flags,
            frame_count,
            epoch_base,
            metrics_offset,
            metrics_count,
            intern_u16,
            intern_count,
            intern_offsets_start,
            intern_pool_start,
            chunk_index_offset,
            chunk_count,
            provenance_offset,
        })
    }

    pub fn len(&self) -> usize {
        self.frame_count
    }

    pub fn is_empty(&self) -> bool {
        self.frame_count == 0
    }

    pub fn flags(&self) -> u16 {
        self.flags
    }

    pub fn epoch_base(&self) -> i64 {
        self.epoch_base
    }

    pub fn chunk_count(&self) -> usize {
        self.chunk_count
    }

    /// O(1) zero-copy lookup of interned string by index.
    pub fn intern_str(&self, idx: u32) -> Result<&'a str, ProtocolError> {
        let i = idx as usize;
        if i >= self.intern_count {
            return Err(ProtocolError::ValidationError(format!(
                "intern index {} out of bounds (count {})",
                i, self.intern_count
            )));
        }
        let (off0, off1) = if self.intern_u16 {
            (
                read_u16_le(self.buf, self.intern_offsets_start + i * 2)? as usize,
                read_u16_le(self.buf, self.intern_offsets_start + (i + 1) * 2)? as usize,
            )
        } else {
            (
                read_u32_le(self.buf, self.intern_offsets_start + i * 4)? as usize,
                read_u32_le(self.buf, self.intern_offsets_start + (i + 1) * 4)? as usize,
            )
        };
        if off0 > off1 {
            return Err(ProtocolError::CovertChannelViolation(
                "non-monotonic intern table offsets".to_string(),
            ));
        }
        let abs0 = self.intern_pool_start + off0;
        let abs1 = self.intern_pool_start + off1;
        if abs1 > self.chunk_index_offset {
            return Err(ProtocolError::TruncatedBuffer {
                needed: abs1,
                actual: self.chunk_index_offset,
            });
        }
        std::str::from_utf8(&self.buf[abs0..abs1]).map_err(|e| ProtocolError::InvalidUtf8 {
            context: "intern_table",
            detail: e.to_string(),
        })
    }

    pub fn session_id(&self) -> Result<&'a str, ProtocolError> {
        let idx = read_u32_le(self.buf, self.provenance_offset)?;
        self.intern_str(idx)
    }

    fn slot_offset(&self, index: usize) -> Result<usize, ProtocolError> {
        if index >= self.frame_count {
            return Err(ProtocolError::ValidationError(format!(
                "frame index {} out of bounds (count {})",
                index, self.frame_count
            )));
        }
        Ok(HEADER_SIZE + index * SLOT_SIZE)
    }

    /// O(1) zero-copy frame ID lookup.
    pub fn frame_id(&self, index: usize) -> Result<u64, ProtocolError> {
        let off = self.slot_offset(index)?;
        read_u64_le(self.buf, off)
    }

    /// O(1) zero-copy absolute Unix timestamp lookup (`epoch_base + ts_delta`).
    pub fn frame_timestamp(&self, index: usize) -> Result<i64, ProtocolError> {
        let off = self.slot_offset(index)?;
        let delta = read_i32_le(self.buf, off + 8)?;
        Ok(self.epoch_base + i64::from(delta))
    }

    /// O(1) zero-copy `FrameKind` lookup.
    pub fn frame_kind(&self, index: usize) -> Result<FrameKind, ProtocolError> {
        let off = self.slot_offset(index)?;
        FrameKind::from_u8(self.buf[off + 12])
    }

    /// O(1) zero-copy `Priority` lookup.
    pub fn frame_priority(&self, index: usize) -> Result<Priority, ProtocolError> {
        let off = self.slot_offset(index)?;
        Priority::from_u8(self.buf[off + 13])
    }

    /// O(1) zero-copy frame name `&str` lookup without heap allocation or chunk decompression.
    pub fn frame_name(&self, index: usize) -> Result<&'a str, ProtocolError> {
        let off = self.slot_offset(index)?;
        let name_idx = read_u32_le(self.buf, off + 16)?;
        self.intern_str(name_idx)
    }

    /// O(1) zero-copy `[f32; 4]` metrics lookup.
    pub fn frame_metrics(&self, index: usize) -> Result<[f32; 4], ProtocolError> {
        let off = self.slot_offset(index)?;
        let slot_flags = self.buf[off + 15];
        let metrics_idx = read_u16_le(self.buf, off + 22)?;
        if (slot_flags & SLOT_FLAG_HAS_METRICS) == 0 {
            if metrics_idx != u16::MAX {
                return Err(ProtocolError::CovertChannelViolation(
                    "slot missing HAS_METRICS flag has non-sentinel metrics_idx".to_string(),
                ));
            }
            return Ok([0.0; 4]);
        }
        let m_idx = metrics_idx as usize;
        if m_idx >= self.metrics_count {
            return Err(ProtocolError::ValidationError(format!(
                "metrics_idx {} out of bounds ({})",
                m_idx, self.metrics_count
            )));
        }
        let base = self.metrics_offset + 4 + m_idx * 16;
        let m0 = f32::from_bits(read_u32_le(self.buf, base)?);
        let m1 = f32::from_bits(read_u32_le(self.buf, base + 4)?);
        let m2 = f32::from_bits(read_u32_le(self.buf, base + 8)?);
        let m3 = f32::from_bits(read_u32_le(self.buf, base + 12)?);
        for v in [m0, m1, m2, m3] {
            if !v.is_finite() {
                return Err(ProtocolError::ValidationError(
                    "non-finite float stored in BF30 metrics pool".to_string(),
                ));
            }
        }
        Ok([m0, m1, m2, m3])
    }

    fn decompress_chunk(&self, chunk_id: usize) -> Result<Vec<u8>, ProtocolError> {
        if chunk_id >= self.chunk_count {
            return Err(ProtocolError::ValidationError(format!(
                "chunk_id {} out of bounds (count {})",
                chunk_id, self.chunk_count
            )));
        }
        let dir_off = self.chunk_index_offset + 4 + chunk_id * CHUNK_DIR_ENTRY_SIZE;
        let data_offset = read_u32_le(self.buf, dir_off)? as usize;
        let stored_len = read_u32_le(self.buf, dir_off + 4)? as usize;
        let raw_len = read_u32_le(self.buf, dir_off + 8)? as usize;
        let expected_crc = read_u32_le(self.buf, dir_off + 12)?;
        let compression = self.buf[dir_off + 16];

        let raw_slice = &self.buf[data_offset..data_offset + stored_len];
        let decompressed = if compression == COMP_RAW {
            if raw_slice.len() != raw_len {
                return Err(ProtocolError::CovertChannelViolation(
                    "raw chunk stored_len != raw_len".to_string(),
                ));
            }
            raw_slice.to_vec()
        } else {
            let mut dec = DeflateDecoder::new(raw_slice);
            let mut out = Vec::with_capacity(raw_len);
            dec.read_to_end(&mut out)
                .map_err(|e| ProtocolError::CompressionError(e.to_string()))?;
            if out.len() != raw_len {
                return Err(ProtocolError::ChecksumMismatch(format!(
                    "decompressed chunk {} len {} != declared {}",
                    chunk_id,
                    out.len(),
                    raw_len
                )));
            }
            out
        };

        let actual_crc = crc32fast::hash(&decompressed);
        if actual_crc != expected_crc {
            return Err(ProtocolError::ChecksumMismatch(format!(
                "chunk {} CRC32 mismatch",
                chunk_id
            )));
        }
        Ok(decompressed)
    }

    fn materialize_from_chunk_bytes(
        &self,
        index: usize,
        chunk_bytes: &[u8],
    ) -> Result<Frame, ProtocolError> {
        let off = self.slot_offset(index)?;
        let id = read_u64_le(self.buf, off)?;
        let timestamp_delta = read_i32_le(self.buf, off + 8)?;
        let kind = FrameKind::from_u8(self.buf[off + 12])?;
        let priority = Priority::from_u8(self.buf[off + 13])?;
        let body_tag = self.buf[off + 14];
        let name = self.frame_name(index)?.to_string();
        let in_off = read_u32_le(self.buf, off + 24)? as usize;
        let in_len = read_u32_le(self.buf, off + 28)? as usize;
        let metrics = self.frame_metrics(index)?;

        let end = in_off.checked_add(in_len).ok_or_else(|| {
            ProtocolError::CovertChannelViolation("in_chunk_offset overflow".to_string())
        })?;
        if end > chunk_bytes.len() {
            return Err(ProtocolError::TruncatedBuffer {
                needed: end,
                actual: chunk_bytes.len(),
            });
        }

        let slice = &chunk_bytes[in_off..end];
        let mut cur = 0usize;
        let attr_count = read_var_u32(slice, &mut cur)? as usize;
        let mut attributes = BTreeMap::new();
        for _ in 0..attr_count {
            let k_idx = read_var_u32(slice, &mut cur)?;
            let v_idx = read_var_u32(slice, &mut cur)?;
            let k = self.intern_str(k_idx)?.to_string();
            let v = self.intern_str(v_idx)?.to_string();
            attributes.insert(k, v);
        }

        let body = decode_frame_body(body_tag, slice, &mut cur, self)?;
        if cur != slice.len() {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "frame {} left {} unconsumed bytes in chunk slice",
                index,
                slice.len() - cur
            )));
        }

        Ok(Frame {
            id,
            timestamp_delta,
            kind,
            priority,
            name,
            attributes,
            metrics,
            body,
        })
    }

    /// Materializes a single frame, inflating only the chunk containing `index`.
    pub fn materialize_frame(&self, index: usize) -> Result<Frame, ProtocolError> {
        let off = self.slot_offset(index)?;
        let chunk_id = read_u16_le(self.buf, off + 20)? as usize;
        let chunk_bytes = self.decompress_chunk(chunk_id)?;
        self.materialize_from_chunk_bytes(index, &chunk_bytes)
    }

    /// Materializes provenance block if present.
    pub fn provenance(&self) -> Result<Option<Provenance>, ProtocolError> {
        let blake_start = self.buf.len() - 32;
        let p = &self.buf[self.provenance_offset..blake_start];
        if p[4] == 0 {
            return Ok(None);
        }
        let signer_idx = read_u32_le(p, 5)?;
        let signer_id = self.intern_str(signer_idx)?.to_string();
        let created_epoch = read_i64_le(p, 9)?;
        let ttl_secs = read_u64_le(p, 17)?;
        let ir_blake3_hex = hex::encode(&p[25..57]);
        let audit_en_blake3_hex = hex::encode(&p[57..89]);
        let mac_hex = hex::encode(&p[89..105]);
        Ok(Some(Provenance {
            signer_id,
            created_epoch,
            ttl_secs,
            ir_blake3_hex,
            audit_en_blake3_hex,
            mac_hex,
        }))
    }
}

/// Lazy-cached chunk reader over `Bf30View<'a>` so multi-probe workloads inflate each hit chunk once.
pub struct Bf30Reader<'a> {
    view: Bf30View<'a>,
    cached_chunks: Vec<Option<Vec<u8>>>,
}

impl<'a> Bf30Reader<'a> {
    pub fn new(view: Bf30View<'a>) -> Self {
        let cached_chunks = vec![None; view.chunk_count()];
        Self {
            view,
            cached_chunks,
        }
    }

    pub fn view(&self) -> &Bf30View<'a> {
        &self.view
    }

    pub fn materialize_frame(&mut self, index: usize) -> Result<Frame, ProtocolError> {
        let off = self.view.slot_offset(index)?;
        let chunk_id = read_u16_le(self.view.buf, off + 20)? as usize;
        if chunk_id >= self.cached_chunks.len() {
            return Err(ProtocolError::ValidationError(format!(
                "chunk_id {} out of bounds",
                chunk_id
            )));
        }
        if self.cached_chunks[chunk_id].is_none() {
            let data = self.view.decompress_chunk(chunk_id)?;
            self.cached_chunks[chunk_id] = Some(data);
        }
        let chunk_bytes = self.cached_chunks[chunk_id]
            .as_deref()
            .ok_or_else(|| ProtocolError::ValidationError("missing cached chunk".to_string()))?;
        self.view.materialize_from_chunk_bytes(index, chunk_bytes)
    }

    /// Zero-allocation random-access probe for frame name, one attribute value, and optional Text payload.
    pub fn probe_text_attr(
        &mut self,
        index: usize,
        attr_key: &str,
    ) -> Result<(&str, Option<&str>, Option<&str>), ProtocolError> {
        let off = self.view.slot_offset(index)?;
        let body_tag = self.view.buf[off + 14];
        let chunk_id = read_u16_le(self.view.buf, off + 20)? as usize;
        let in_off = read_u32_le(self.view.buf, off + 24)? as usize;
        let in_len = read_u32_le(self.view.buf, off + 28)? as usize;
        if chunk_id >= self.cached_chunks.len() {
            return Err(ProtocolError::ValidationError(format!(
                "chunk_id {} out of bounds",
                chunk_id
            )));
        }
        if self.cached_chunks[chunk_id].is_none() {
            let data = self.view.decompress_chunk(chunk_id)?;
            self.cached_chunks[chunk_id] = Some(data);
        }
        let chunk_bytes = self.cached_chunks[chunk_id]
            .as_deref()
            .ok_or_else(|| ProtocolError::ValidationError("missing cached chunk".to_string()))?;
        let end = in_off.checked_add(in_len).ok_or_else(|| {
            ProtocolError::CovertChannelViolation("in_chunk_offset overflow".to_string())
        })?;
        if end > chunk_bytes.len() {
            return Err(ProtocolError::TruncatedBuffer {
                needed: end,
                actual: chunk_bytes.len(),
            });
        }
        let slice = &chunk_bytes[in_off..end];
        let mut cur = 0usize;
        let attr_count = read_var_u32(slice, &mut cur)? as usize;
        let mut attr_val = None;
        for _ in 0..attr_count {
            let k_idx = read_var_u32(slice, &mut cur)?;
            let v_idx = read_var_u32(slice, &mut cur)?;
            if attr_val.is_none() && self.view.intern_str(k_idx)? == attr_key {
                attr_val = Some(self.view.intern_str(v_idx)?);
            }
        }
        let payload = if body_tag == 1 {
            let len = read_var_u32(slice, &mut cur)? as usize;
            if cur + len > slice.len() {
                return Err(ProtocolError::TruncatedBuffer {
                    needed: cur + len,
                    actual: slice.len(),
                });
            }
            Some(
                std::str::from_utf8(&slice[cur..cur + len]).map_err(|e| {
                    ProtocolError::InvalidUtf8 {
                        context: "probe_text",
                        detail: e.to_string(),
                    }
                })?,
            )
        } else {
            None
        };
        let name = self.view.frame_name(index)?;
        Ok((name, attr_val, payload))
    }
}

/// Decodes an entire `BF30` buffer back into a full `Envelope`, decompressing each chunk once.
pub fn decode_bf30(buf: &[u8]) -> Result<Envelope, ProtocolError> {
    let view = Bf30View::parse(buf)?;
    let session_id = view.session_id()?.to_string();
    let provenance = view.provenance()?;

    let mut frames = Vec::with_capacity(view.len());
    let mut cached_chunk_id: Option<usize> = None;
    let mut cached_chunk_bytes: Vec<u8> = Vec::new();
    let mut expected_chunk_bytes_consumed = 0usize;

    for idx in 0..view.len() {
        let off = view.slot_offset(idx)?;
        let chunk_id = read_u16_le(view.buf, off + 20)? as usize;
        if cached_chunk_id != Some(chunk_id) {
            if cached_chunk_id.is_some() && expected_chunk_bytes_consumed != cached_chunk_bytes.len()
            {
                return Err(ProtocolError::CovertChannelViolation(
                    "unreferenced padding bytes inside BF30 chunk".to_string(),
                ));
            }
            cached_chunk_bytes = view.decompress_chunk(chunk_id)?;
            cached_chunk_id = Some(chunk_id);
            expected_chunk_bytes_consumed = 0;
        }
        let in_off = read_u32_le(view.buf, off + 24)? as usize;
        let in_len = read_u32_le(view.buf, off + 28)? as usize;
        if in_off != expected_chunk_bytes_consumed {
            return Err(ProtocolError::CovertChannelViolation(format!(
                "non-contiguous frame {} offset inside chunk {}",
                idx, chunk_id
            )));
        }
        expected_chunk_bytes_consumed = in_off + in_len;
        frames.push(view.materialize_from_chunk_bytes(idx, &cached_chunk_bytes)?);
    }
    if cached_chunk_id.is_some() && expected_chunk_bytes_consumed != cached_chunk_bytes.len() {
        return Err(ProtocolError::CovertChannelViolation(
            "unreferenced trailing bytes inside BF30 chunk".to_string(),
        ));
    }

    let env = Envelope {
        schema_version: BF30_VERSION,
        epoch_base: view.epoch_base(),
        session_id,
        provenance,
        frames,
    };
    env.validate()?;
    Ok(env)
}

fn decode_frame_body(
    body_tag: u8,
    slice: &[u8],
    cur: &mut usize,
    view: &Bf30View<'_>,
) -> Result<FrameBody, ProtocolError> {
    match body_tag {
        0 => Ok(FrameBody::Empty),
        1 => Ok(FrameBody::Text(read_len_str(slice, cur, "body_text")?)),
        2 => {
            let count = read_var_u32(slice, cur)? as usize;
            let mut mounted = Vec::with_capacity(count.min(256));
            for _ in 0..count {
                let id = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                let version = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                let trust = TrustTier::from_u8(read_u8_rel(slice, cur)?)?;

                let inh_count = read_var_u32(slice, cur)? as usize;
                let mut inherits = Vec::with_capacity(inh_count.min(64));
                for _ in 0..inh_count {
                    inherits.push(view.intern_str(read_var_u32(slice, cur)?)?.to_string());
                }

                let dep_count = read_var_u32(slice, cur)? as usize;
                let mut dep_triggers = BTreeMap::new();
                for _ in 0..dep_count {
                    let k = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                    let v = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                    dep_triggers.insert(k, v);
                }

                let rule_count = read_var_u32(slice, cur)? as usize;
                let mut rules = Vec::with_capacity(rule_count.min(256));
                for _ in 0..rule_count {
                    let r_id = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                    let r_kind = RuleKind::from_u8(read_u8_rel(slice, cur)?)?;
                    let text = read_len_str(slice, cur, "rule_text")?;
                    let prefer = read_opt_len_str(slice, cur, "rule_prefer")?;
                    let avoid = read_opt_len_str(slice, cur, "rule_avoid")?;
                    let alpha = read_u16_le_rel(slice, cur)?;
                    let beta = read_u16_le_rel(slice, cur)?;
                    rules.push(RuleEntry {
                        id: r_id,
                        kind: r_kind,
                        text,
                        prefer,
                        avoid,
                        alpha,
                        beta,
                    });
                }

                let tool_count = read_var_u32(slice, cur)? as usize;
                let mut tools = Vec::with_capacity(tool_count.min(256));
                for _ in 0..tool_count {
                    let name = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                    let mode = ToolMode::from_u8(read_u8_rel(slice, cur)?)?;
                    let p_count = read_var_u32(slice, cur)? as usize;
                    let mut params = Vec::with_capacity(p_count.min(64));
                    for _ in 0..p_count {
                        let p_name = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                        let p_type = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                        let req_b = read_u8_rel(slice, cur)?;
                        let required = match req_b {
                            0 => false,
                            1 => true,
                            other => {
                                return Err(ProtocolError::CovertChannelViolation(format!(
                                    "non-boolean param.required byte: {}",
                                    other
                                )))
                            }
                        };
                        let default_val = read_opt_len_str(slice, cur, "param_default")?;
                        params.push(ParamSig {
                            name: p_name,
                            param_type: p_type,
                            required,
                            default_val,
                        });
                    }
                    let summary = read_len_str(slice, cur, "tool_summary")?;
                    tools.push(ToolSig {
                        name,
                        mode,
                        params,
                        summary,
                    });
                }

                let ver_count = read_var_u32(slice, cur)? as usize;
                let mut verifiers = Vec::with_capacity(ver_count.min(256));
                for _ in 0..ver_count {
                    let name = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                    let kind = VerifierKind::from_u8(read_u8_rel(slice, cur)?)?;
                    let glob = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                    let pattern = read_len_str(slice, cur, "verifier_pattern")?;
                    let severity = Severity::from_u8(read_u8_rel(slice, cur)?)?;
                    let message = read_len_str(slice, cur, "verifier_message")?;
                    verifiers.push(VerifierEntry {
                        name,
                        kind,
                        glob,
                        pattern,
                        severity,
                        message,
                    });
                }

                let mem_count = read_var_u32(slice, cur)? as usize;
                let mut memory = Vec::with_capacity(mem_count.min(256));
                for _ in 0..mem_count {
                    let kind = MemoryKind::from_u8(read_u8_rel(slice, cur)?)?;
                    let key = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
                    let summary = read_len_str(slice, cur, "memory_summary")?;
                    memory.push(MemoryEntry { kind, key, summary });
                }

                mounted.push(CartridgeEntry {
                    id,
                    version,
                    trust,
                    inherits,
                    dep_triggers,
                    rules,
                    tools,
                    verifiers,
                    memory,
                });
            }
            Ok(FrameBody::CartridgeLoadout(CartridgeLoadout { mounted }))
        }
        3 => {
            let col_count = read_var_u32(slice, cur)? as usize;
            let mut fields = Vec::with_capacity(col_count.min(256));
            for _ in 0..col_count {
                fields.push(view.intern_str(read_var_u32(slice, cur)?)?.to_string());
            }
            let row_count = read_var_u32(slice, cur)? as usize;
            let mut rows = Vec::with_capacity(row_count.min(1024));
            for _ in 0..row_count {
                let mut row = Vec::with_capacity(col_count.min(256));
                for _ in 0..col_count {
                    row.push(read_len_str(slice, cur, "table_cell")?);
                }
                rows.push(row);
            }
            Ok(FrameBody::Table(TablePayload { fields, rows }))
        }
        4 => {
            let opcode = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
            let ledger_id = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
            let spec_id = read_len_str(slice, cur, "signed_task_spec")?;
            let target = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
            let inv_count = read_var_u32(slice, cur)? as usize;
            let mut invariants = Vec::with_capacity(inv_count.min(128));
            for _ in 0..inv_count {
                invariants.push(view.intern_str(read_var_u32(slice, cur)?)?.to_string());
            }
            let av_count = read_var_u32(slice, cur)? as usize;
            let mut avoids = Vec::with_capacity(av_count.min(128));
            for _ in 0..av_count {
                avoids.push(view.intern_str(read_var_u32(slice, cur)?)?.to_string());
            }
            let gate = read_opt_len_str(slice, cur, "signed_task_gate")?;
            let ttl_epoch = read_u64_le_rel(slice, cur)?;
            Ok(FrameBody::SignedTask(SignedTaskPayload {
                opcode,
                ledger_id,
                spec_id,
                target,
                invariants,
                avoids,
                gate,
                ttl_epoch,
            }))
        }
        5 => {
            let format = LatentFormat::from_u8(read_u8_rel(slice, cur)?)?;
            let target_model = view.intern_str(read_var_u32(slice, cur)?)?.to_string();
            let tensor_bytes_len = read_u64_le_rel(slice, cur)?;
            if *cur + 32 > slice.len() {
                return Err(ProtocolError::TruncatedBuffer {
                    needed: *cur + 32,
                    actual: slice.len(),
                });
            }
            let tensor_blake3 = hex::encode(&slice[*cur..*cur + 32]);
            *cur += 32;
            let laz_b = read_u8_rel(slice, cur)?;
            let lazarus_audited = match laz_b {
                0 => false,
                1 => true,
                other => {
                    return Err(ProtocolError::CovertChannelViolation(format!(
                        "non-boolean lazarus_audited byte: {}",
                        other
                    )))
                }
            };
            let fallback_rules_count = read_var_u32(slice, cur)?;
            let has_blob = read_u8_rel(slice, cur)?;
            let inline_blob = match has_blob {
                0 => None,
                1 => {
                    let blob_len = read_var_u32(slice, cur)? as usize;
                    if *cur + blob_len > slice.len() {
                        return Err(ProtocolError::TruncatedBuffer {
                            needed: *cur + blob_len,
                            actual: slice.len(),
                        });
                    }
                    let b = slice[*cur..*cur + blob_len].to_vec();
                    *cur += blob_len;
                    Some(b)
                }
                other => {
                    return Err(ProtocolError::CovertChannelViolation(format!(
                        "invalid inline_blob tag: {}",
                        other
                    )))
                }
            };
            Ok(FrameBody::LatentRef(LatentAttachment {
                format,
                target_model,
                tensor_bytes_len,
                tensor_blake3,
                lazarus_audited,
                fallback_rules_count,
                inline_blob,
            }))
        }
        other => Err(ProtocolError::ValidationError(format!(
            "unknown body_tag {}",
            other
        ))),
    }
}

fn read_var_u32(slice: &[u8], cur: &mut usize) -> Result<u32, ProtocolError> {
    let mut val = 0u32;
    let mut shift = 0u32;
    loop {
        let b = read_u8_rel(slice, cur)?;
        if shift == 28 && b > 0x0F {
            return Err(ProtocolError::CovertChannelViolation(
                "varint u32 overflow".to_string(),
            ));
        }
        if b == 0 && shift > 0 {
            return Err(ProtocolError::CovertChannelViolation(
                "non-canonical overlong varint".to_string(),
            ));
        }
        val |= u32::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
    }
}

fn read_u8_rel(slice: &[u8], cur: &mut usize) -> Result<u8, ProtocolError> {
    if *cur >= slice.len() {
        return Err(ProtocolError::TruncatedBuffer {
            needed: *cur + 1,
            actual: slice.len(),
        });
    }
    let v = slice[*cur];
    *cur += 1;
    Ok(v)
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, ProtocolError> {
    if off + 2 > buf.len() {
        return Err(ProtocolError::TruncatedBuffer {
            needed: off + 2,
            actual: buf.len(),
        });
    }
    Ok(u16::from_le_bytes([buf[off], buf[off + 1]]))
}

fn read_u16_le_rel(slice: &[u8], cur: &mut usize) -> Result<u16, ProtocolError> {
    let v = read_u16_le(slice, *cur)?;
    *cur += 2;
    Ok(v)
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, ProtocolError> {
    if off + 4 > buf.len() {
        return Err(ProtocolError::TruncatedBuffer {
            needed: off + 4,
            actual: buf.len(),
        });
    }
    Ok(u32::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
    ]))
}

fn read_i32_le(buf: &[u8], off: usize) -> Result<i32, ProtocolError> {
    if off + 4 > buf.len() {
        return Err(ProtocolError::TruncatedBuffer {
            needed: off + 4,
            actual: buf.len(),
        });
    }
    Ok(i32::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
    ]))
}

fn read_u64_le(buf: &[u8], off: usize) -> Result<u64, ProtocolError> {
    if off + 8 > buf.len() {
        return Err(ProtocolError::TruncatedBuffer {
            needed: off + 8,
            actual: buf.len(),
        });
    }
    Ok(u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ]))
}

fn read_u64_le_rel(slice: &[u8], cur: &mut usize) -> Result<u64, ProtocolError> {
    let v = read_u64_le(slice, *cur)?;
    *cur += 8;
    Ok(v)
}

fn read_i64_le(buf: &[u8], off: usize) -> Result<i64, ProtocolError> {
    if off + 8 > buf.len() {
        return Err(ProtocolError::TruncatedBuffer {
            needed: off + 8,
            actual: buf.len(),
        });
    }
    Ok(i64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ]))
}

fn read_len_str(slice: &[u8], cur: &mut usize, context: &'static str) -> Result<String, ProtocolError> {
    let len = read_var_u32(slice, cur)? as usize;
    if *cur + len > slice.len() {
        return Err(ProtocolError::TruncatedBuffer {
            needed: *cur + len,
            actual: slice.len(),
        });
    }
    let s = std::str::from_utf8(&slice[*cur..*cur + len])
        .map_err(|e| ProtocolError::InvalidUtf8 {
            context,
            detail: e.to_string(),
        })?
        .to_string();
    *cur += len;
    Ok(s)
}

fn read_opt_len_str(
    slice: &[u8],
    cur: &mut usize,
    context: &'static str,
) -> Result<Option<String>, ProtocolError> {
    match read_u8_rel(slice, cur)? {
        0 => Ok(None),
        1 => Ok(Some(read_len_str(slice, cur, context)?)),
        other => Err(ProtocolError::CovertChannelViolation(format!(
            "invalid opt string tag: {}",
            other
        ))),
    }
}
