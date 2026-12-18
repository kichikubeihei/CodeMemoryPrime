use crate::error::ProtocolError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Current canonical protocol schema version.
pub const SCHEMA_VERSION: u16 = 3;

/// Top-level canonical envelope shared across BF30, BNW1, and RAE1 projections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub schema_version: u16,
    pub epoch_base: i64,
    pub session_id: String,
    pub provenance: Option<Provenance>,
    pub frames: Vec<Frame>,
}

impl Envelope {
    /// Creates an empty v3 envelope anchored at `epoch_base` for `session_id`.
    pub fn new(epoch_base: i64, session_id: impl Into<String>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            epoch_base,
            session_id: session_id.into(),
            provenance: None,
            frames: Vec::new(),
        }
    }

    /// Normalizes all `-0.0` floats to `0.0` and validates all structural and covert-channel invariants.
    pub fn normalize_and_validate(&mut self) -> Result<(), ProtocolError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ProtocolError::UnsupportedVersion(self.schema_version));
        }
        if self.session_id.contains('\0') {
            return Err(ProtocolError::ValidationError(
                "session_id cannot contain NUL bytes".to_string(),
            ));
        }
        for (idx, frame) in self.frames.iter_mut().enumerate() {
            for (m_idx, val) in frame.metrics.iter_mut().enumerate() {
                if !val.is_finite() {
                    return Err(ProtocolError::ValidationError(format!(
                        "frame {} metric[{}] is non-finite ({})",
                        idx, m_idx, val
                    )));
                }
                if *val == 0.0 {
                    *val = 0.0;
                }
            }
            frame.validate_body(idx)?;
        }
        Ok(())
    }

    /// Validates all structural and numerical invariants without mutating `self`.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(ProtocolError::UnsupportedVersion(self.schema_version));
        }
        if self.session_id.contains('\0') {
            return Err(ProtocolError::ValidationError(
                "session_id cannot contain NUL bytes".to_string(),
            ));
        }
        for (idx, frame) in self.frames.iter().enumerate() {
            for (m_idx, val) in frame.metrics.iter().enumerate() {
                if !val.is_finite() {
                    return Err(ProtocolError::ValidationError(format!(
                        "frame {} metric[{}] is non-finite ({})",
                        idx, m_idx, val
                    )));
                }
            }
            frame.validate_body(idx)?;
        }
        Ok(())
    }

    /// Computes a deterministic 32-byte BLAKE3 digest over canonical IR contents (excluding provenance).
    pub fn canonical_blake3(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        h.update(b"BIFROST_IR_V3");
        h.update(&self.schema_version.to_le_bytes());
        h.update(&self.epoch_base.to_le_bytes());
        hash_str(&mut h, &self.session_id);
        h.update(&(self.frames.len() as u32).to_le_bytes());
        for f in &self.frames {
            f.hash_into(&mut h);
        }
        *h.finalize().as_bytes()
    }

    /// Computes canonical BLAKE3 hex string.
    pub fn canonical_blake3_hex(&self) -> String {
        hex::encode(self.canonical_blake3())
    }

    /// Attaches cryptographic provenance binding canonical IR digest, English audit digest, and MAC.
    pub fn sign(
        &mut self,
        signer_id: &str,
        key: &[u8],
        created_epoch: i64,
        ttl_secs: u64,
        audit_en_digest: [u8; 32],
    ) {
        let ir_hex = hex::encode(self.canonical_blake3());
        let en_hex = hex::encode(audit_en_digest);
        let mac_hex = compute_provenance_mac(
            key,
            signer_id,
            created_epoch,
            ttl_secs,
            &ir_hex,
            &en_hex,
        );
        self.provenance = Some(Provenance {
            signer_id: signer_id.to_string(),
            created_epoch,
            ttl_secs,
            ir_blake3_hex: ir_hex,
            audit_en_blake3_hex: en_hex,
            mac_hex,
        });
    }

    /// Verifies cryptographic provenance digests, optional MAC key, and optional TTL against `now_epoch`.
    pub fn verify_provenance(
        &self,
        key: Option<&[u8]>,
        now_epoch: Option<i64>,
        actual_audit_en_digest: [u8; 32],
    ) -> ProvenanceStatus {
        let Some(ref prov) = self.provenance else {
            return ProvenanceStatus::Unsigned;
        };
        let expected_ir = hex::encode(self.canonical_blake3());
        let expected_en = hex::encode(actual_audit_en_digest);
        if prov.ir_blake3_hex != expected_ir || prov.audit_en_blake3_hex != expected_en {
            return ProvenanceStatus::DigestMismatch;
        }
        if let Some(k) = key {
            let expected_mac = compute_provenance_mac(
                k,
                &prov.signer_id,
                prov.created_epoch,
                prov.ttl_secs,
                &prov.ir_blake3_hex,
                &prov.audit_en_blake3_hex,
            );
            if !constant_time_eq_str(&prov.mac_hex, &expected_mac) {
                return ProvenanceStatus::MacInvalid;
            }
        }
        if let Some(now) = now_epoch {
            if prov.ttl_secs > 0 {
                let expiry = prov
                    .created_epoch
                    .saturating_add(i64::try_from(prov.ttl_secs).unwrap_or(i64::MAX));
                if now > expiry || now < prov.created_epoch {
                    return ProvenanceStatus::Expired;
                }
            }
        }
        if key.is_some() {
            ProvenanceStatus::Valid
        } else {
            ProvenanceStatus::DigestsValidNoKey
        }
    }
}

/// Cryptographic provenance metadata attached to an envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub signer_id: String,
    pub created_epoch: i64,
    pub ttl_secs: u64,
    pub ir_blake3_hex: String,
    pub audit_en_blake3_hex: String,
    pub mac_hex: String,
}

/// Outcome of verifying provenance digests, MAC signature, and expiration window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProvenanceStatus {
    Unsigned,
    Valid,
    DigestsValidNoKey,
    DigestMismatch,
    MacInvalid,
    Expired,
}

/// Individual protocol frame inside an envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub id: u64,
    pub timestamp_delta: i32,
    pub kind: FrameKind,
    pub priority: Priority,
    pub name: String,
    pub attributes: BTreeMap<String, String>,
    pub metrics: [f32; 4],
    pub body: FrameBody,
}

impl Frame {
    /// Creates a new frame with default `Normal` priority, zero metrics, and empty body.
    pub fn new(kind: FrameKind, name: impl Into<String>) -> Self {
        Self {
            id: 0,
            timestamp_delta: 0,
            kind,
            priority: Priority::Normal,
            name: name.into(),
            attributes: BTreeMap::new(),
            metrics: [0.0; 4],
            body: FrameBody::Empty,
        }
    }

    pub fn with_id(mut self, id: u64) -> Self {
        self.id = id;
        self
    }

    pub fn with_delta(mut self, timestamp_delta: i32) -> Self {
        self.timestamp_delta = timestamp_delta;
        self
    }

    pub fn with_priority(mut self, priority: Priority) -> Self {
        self.priority = priority;
        self
    }

    pub fn with_attr(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.attributes.insert(key.into(), value.into());
        self
    }

    pub fn with_metrics(mut self, metrics: [f32; 4]) -> Self {
        self.metrics = metrics;
        self
    }

    pub fn with_body(mut self, body: FrameBody) -> Self {
        self.body = body;
        self
    }

    fn validate_body(&self, idx: usize) -> Result<(), ProtocolError> {
        match &self.body {
            FrameBody::Table(t) => {
                if t.fields.is_empty() {
                    return Err(ProtocolError::ValidationError(format!(
                        "frame {} table has zero columns",
                        idx
                    )));
                }
                for (r_idx, row) in t.rows.iter().enumerate() {
                    if row.len() != t.fields.len() {
                        return Err(ProtocolError::ValidationError(format!(
                            "frame {} table row {} has {} cells, expected {}",
                            idx,
                            r_idx,
                            row.len(),
                            t.fields.len()
                        )));
                    }
                }
            }
            FrameBody::LatentRef(lat) => {
                if let Some(ref blob) = lat.inline_blob {
                    if blob.len() as u64 != lat.tensor_bytes_len {
                        return Err(ProtocolError::ValidationError(format!(
                            "frame {} latent inline_blob len {} != declared tensor_bytes_len {}",
                            idx,
                            blob.len(),
                            lat.tensor_bytes_len
                        )));
                    }
                    let actual_hex = hex::encode(blake3::hash(blob).as_bytes());
                    if actual_hex != lat.tensor_blake3 {
                        return Err(ProtocolError::ChecksumMismatch(format!(
                            "frame {} latent inline_blob BLAKE3 {} != declared {}",
                            idx, actual_hex, lat.tensor_blake3
                        )));
                    }
                }
            }
            FrameBody::CartridgeLoadout(loadout) => {
                for c in &loadout.mounted {
                    for rule in &c.rules {
                        if rule.alpha == 0 || rule.beta == 0 {
                            return Err(ProtocolError::ValidationError(format!(
                                "frame {} cartridge '{}' rule '{}' has zero Beta bandit weight",
                                idx, c.id, rule.id
                            )));
                        }
                    }
                }
            }
            FrameBody::Empty | FrameBody::Text(_) | FrameBody::SignedTask(_) => {}
        }
        Ok(())
    }

    fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(&self.id.to_le_bytes());
        h.update(&self.timestamp_delta.to_le_bytes());
        h.update(&[self.kind.as_u8(), self.priority.as_u8()]);
        hash_str(h, &self.name);
        h.update(&(self.attributes.len() as u32).to_le_bytes());
        for (k, v) in &self.attributes {
            hash_str(h, k);
            hash_str(h, v);
        }
        for m in self.metrics {
            let norm = if m == 0.0 { 0.0_f32 } else { m };
            h.update(&norm.to_bits().to_le_bytes());
        }
        self.body.hash_into(h);
    }
}

/// Semantic category of a protocol frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FrameKind {
    Intent = 0,
    Action = 1,
    Status = 2,
    Patch = 3,
    CartridgeLoadout = 4,
    ToolCall = 5,
    ToolResult = 6,
    MemoryDelta = 7,
    AuditEvent = 8,
}

impl FrameKind {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Intent),
            1 => Ok(Self::Action),
            2 => Ok(Self::Status),
            3 => Ok(Self::Patch),
            4 => Ok(Self::CartridgeLoadout),
            5 => Ok(Self::ToolCall),
            6 => Ok(Self::ToolResult),
            7 => Ok(Self::MemoryDelta),
            8 => Ok(Self::AuditEvent),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid FrameKind tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> char {
        match self {
            Self::Intent => 'I',
            Self::Action => 'A',
            Self::Status => 'S',
            Self::Patch => 'P',
            Self::CartridgeLoadout => 'C',
            Self::ToolCall => 'Q',
            Self::ToolResult => 'R',
            Self::MemoryDelta => 'M',
            Self::AuditEvent => 'E',
        }
    }

    pub fn from_code(c: char) -> Result<Self, ProtocolError> {
        match c {
            'I' => Ok(Self::Intent),
            'A' => Ok(Self::Action),
            'S' => Ok(Self::Status),
            'P' => Ok(Self::Patch),
            'C' => Ok(Self::CartridgeLoadout),
            'Q' => Ok(Self::ToolCall),
            'R' => Ok(Self::ToolResult),
            'M' => Ok(Self::MemoryDelta),
            'E' => Ok(Self::AuditEvent),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown frame kind code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::Intent => "Intent",
            Self::Action => "Action",
            Self::Status => "Status",
            Self::Patch => "Patch",
            Self::CartridgeLoadout => "Cartridge Loadout",
            Self::ToolCall => "Tool Call",
            Self::ToolResult => "Tool Result",
            Self::MemoryDelta => "Memory Delta",
            Self::AuditEvent => "Audit Event",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Intent" => Ok(Self::Intent),
            "Action" => Ok(Self::Action),
            "Status" => Ok(Self::Status),
            "Patch" => Ok(Self::Patch),
            "Cartridge Loadout" => Ok(Self::CartridgeLoadout),
            "Tool Call" => Ok(Self::ToolCall),
            "Tool Result" => Ok(Self::ToolResult),
            "Memory Delta" => Ok(Self::MemoryDelta),
            "Audit Event" => Ok(Self::AuditEvent),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown English frame kind '{}'",
                other
            ))),
        }
    }
}

/// Dispatch priority level of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Priority {
    Low = 0,
    Normal = 1,
    High = 2,
    Critical = 3,
}

impl Priority {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Low),
            1 => Ok(Self::Normal),
            2 => Ok(Self::High),
            3 => Ok(Self::Critical),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid Priority tag: {}",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::High => "High",
            Self::Critical => "Critical",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Low" => Ok(Self::Low),
            "Normal" => Ok(Self::Normal),
            "High" => Ok(Self::High),
            "Critical" => Ok(Self::Critical),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown priority '{}'",
                other
            ))),
        }
    }
}

/// Typed payload carried inside a `Frame`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FrameBody {
    Empty,
    Text(String),
    CartridgeLoadout(CartridgeLoadout),
    Table(TablePayload),
    SignedTask(SignedTaskPayload),
    LatentRef(LatentAttachment),
}

impl FrameBody {
    pub fn tag_u8(&self) -> u8 {
        match self {
            Self::Empty => 0,
            Self::Text(_) => 1,
            Self::CartridgeLoadout(_) => 2,
            Self::Table(_) => 3,
            Self::SignedTask(_) => 4,
            Self::LatentRef(_) => 5,
        }
    }

    fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(&[self.tag_u8()]);
        match self {
            Self::Empty => {}
            Self::Text(s) => hash_str(h, s),
            Self::CartridgeLoadout(cl) => cl.hash_into(h),
            Self::Table(tb) => tb.hash_into(h),
            Self::SignedTask(st) => st.hash_into(h),
            Self::LatentRef(lat) => lat.hash_into(h),
        }
    }
}

/// Tabular payload replacing verbose JSON arrays and `CMP1` blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TablePayload {
    pub fields: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

impl TablePayload {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(&(self.fields.len() as u32).to_le_bytes());
        for f in &self.fields {
            hash_str(h, f);
        }
        h.update(&(self.rows.len() as u32).to_le_bytes());
        for row in &self.rows {
            h.update(&(row.len() as u32).to_le_bytes());
            for cell in row {
                hash_str(h, cell);
            }
        }
    }
}

/// CSA-WP compatible signed task contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedTaskPayload {
    pub opcode: String,
    pub ledger_id: String,
    pub spec_id: String,
    pub target: String,
    pub invariants: Vec<String>,
    pub avoids: Vec<String>,
    pub gate: Option<String>,
    pub ttl_epoch: u64,
}

impl SignedTaskPayload {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        hash_str(h, &self.opcode);
        hash_str(h, &self.ledger_id);
        hash_str(h, &self.spec_id);
        hash_str(h, &self.target);
        h.update(&(self.invariants.len() as u32).to_le_bytes());
        for inv in &self.invariants {
            hash_str(h, inv);
        }
        h.update(&(self.avoids.len() as u32).to_le_bytes());
        for av in &self.avoids {
            hash_str(h, av);
        }
        match &self.gate {
            Some(g) => {
                h.update(&[1]);
                hash_str(h, g);
            }
            None => {
                h.update(&[0]);
            }
        }
        h.update(&self.ttl_epoch.to_le_bytes());
    }
}

/// Neural binary attachment format for Tier 2 Cartridge injection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LatentFormat {
    KvCartridge = 0,
    Mtf1Int8 = 1,
    SafetensorsLora = 2,
}

impl LatentFormat {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::KvCartridge),
            1 => Ok(Self::Mtf1Int8),
            2 => Ok(Self::SafetensorsLora),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid LatentFormat tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::KvCartridge => "kv",
            Self::Mtf1Int8 => "m8",
            Self::SafetensorsLora => "lr",
        }
    }

    pub fn from_code(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "kv" => Ok(Self::KvCartridge),
            "m8" => Ok(Self::Mtf1Int8),
            "lr" => Ok(Self::SafetensorsLora),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown latent format code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::KvCartridge => "KV Cartridge",
            Self::Mtf1Int8 => "MTF1 Int8",
            Self::SafetensorsLora => "Safetensors LoRA",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "KV Cartridge" => Ok(Self::KvCartridge),
            "MTF1 Int8" => Ok(Self::Mtf1Int8),
            "Safetensors LoRA" => Ok(Self::SafetensorsLora),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown latent format label '{}'",
                other
            ))),
        }
    }
}

/// Reference to (or inline payload of) a Tier 2 neural attachment; always flagged loudly in audits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatentAttachment {
    pub format: LatentFormat,
    pub target_model: String,
    pub tensor_bytes_len: u64,
    pub tensor_blake3: String,
    pub lazarus_audited: bool,
    pub fallback_rules_count: u32,
    pub inline_blob: Option<Vec<u8>>,
}

impl LatentAttachment {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(&[self.format.as_u8()]);
        hash_str(h, &self.target_model);
        h.update(&self.tensor_bytes_len.to_le_bytes());
        hash_str(h, &self.tensor_blake3);
        h.update(&[u8::from(self.lazarus_audited)]);
        h.update(&self.fallback_rules_count.to_le_bytes());
        match &self.inline_blob {
            Some(b) => {
                h.update(&[1]);
                h.update(&(b.len() as u64).to_le_bytes());
                h.update(b);
            }
            None => {
                h.update(&[0]);
            }
        }
    }
}

/// Mounted Cartridge Loadout collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CartridgeLoadout {
    pub mounted: Vec<CartridgeEntry>,
}

impl CartridgeLoadout {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(&(self.mounted.len() as u32).to_le_bytes());
        for c in &self.mounted {
            c.hash_into(h);
        }
    }
}

/// Trust tier matching `cmp-operator` cartridge security model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrustTier {
    Local = 0,
    Verified = 1,
    CommunityRo = 2,
}

impl TrustTier {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Local),
            1 => Ok(Self::Verified),
            2 => Ok(Self::CommunityRo),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid TrustTier tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> char {
        match self {
            Self::Local => 'L',
            Self::Verified => 'V',
            Self::CommunityRo => 'R',
        }
    }

    pub fn from_code(c: char) -> Result<Self, ProtocolError> {
        match c {
            'L' => Ok(Self::Local),
            'V' => Ok(Self::Verified),
            'R' => Ok(Self::CommunityRo),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown TrustTier code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::Local => "Local",
            Self::Verified => "Verified",
            Self::CommunityRo => "CommunityRo",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Local" => Ok(Self::Local),
            "Verified" => Ok(Self::Verified),
            "CommunityRo" => Ok(Self::CommunityRo),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown TrustTier label '{}'",
                other
            ))),
        }
    }
}

/// Single mounted Cartridge payload inside a `CartridgeLoadout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CartridgeEntry {
    pub id: String,
    pub version: String,
    pub trust: TrustTier,
    pub inherits: Vec<String>,
    pub dep_triggers: BTreeMap<String, String>,
    pub rules: Vec<RuleEntry>,
    pub tools: Vec<ToolSig>,
    pub verifiers: Vec<VerifierEntry>,
    pub memory: Vec<MemoryEntry>,
}

impl CartridgeEntry {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        hash_str(h, &self.id);
        hash_str(h, &self.version);
        h.update(&[self.trust.as_u8()]);
        h.update(&(self.inherits.len() as u32).to_le_bytes());
        for inh in &self.inherits {
            hash_str(h, inh);
        }
        h.update(&(self.dep_triggers.len() as u32).to_le_bytes());
        for (k, v) in &self.dep_triggers {
            hash_str(h, k);
            hash_str(h, v);
        }
        h.update(&(self.rules.len() as u32).to_le_bytes());
        for r in &self.rules {
            r.hash_into(h);
        }
        h.update(&(self.tools.len() as u32).to_le_bytes());
        for t in &self.tools {
            t.hash_into(h);
        }
        h.update(&(self.verifiers.len() as u32).to_le_bytes());
        for v in &self.verifiers {
            v.hash_into(h);
        }
        h.update(&(self.memory.len() as u32).to_le_bytes());
        for m in &self.memory {
            m.hash_into(h);
        }
    }
}

/// Operational instruction kind inside a Cartridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RuleKind {
    Rule = 0,
    Prefer = 1,
    Forbid = 2,
    Require = 3,
    Step = 4,
}

impl RuleKind {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Rule),
            1 => Ok(Self::Prefer),
            2 => Ok(Self::Forbid),
            3 => Ok(Self::Require),
            4 => Ok(Self::Step),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid RuleKind tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> char {
        match self {
            Self::Rule => 'g',
            Self::Prefer => 'p',
            Self::Forbid => 'f',
            Self::Require => 'q',
            Self::Step => 's',
        }
    }

    pub fn from_code(c: char) -> Result<Self, ProtocolError> {
        match c {
            'g' => Ok(Self::Rule),
            'p' => Ok(Self::Prefer),
            'f' => Ok(Self::Forbid),
            'q' => Ok(Self::Require),
            's' => Ok(Self::Step),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown RuleKind code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::Rule => "Rule",
            Self::Prefer => "Prefer",
            Self::Forbid => "Forbid",
            Self::Require => "Require",
            Self::Step => "Step",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Rule" => Ok(Self::Rule),
            "Prefer" => Ok(Self::Prefer),
            "Forbid" => Ok(Self::Forbid),
            "Require" => Ok(Self::Require),
            "Step" => Ok(Self::Step),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown RuleKind label '{}'",
                other
            ))),
        }
    }
}

/// Cartridge instruction entry with SRAM Beta-bandit `(alpha, beta)` confidence weights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEntry {
    pub id: String,
    pub kind: RuleKind,
    pub text: String,
    pub prefer: Option<String>,
    pub avoid: Option<String>,
    pub alpha: u16,
    pub beta: u16,
}

impl RuleEntry {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        hash_str(h, &self.id);
        h.update(&[self.kind.as_u8()]);
        hash_str(h, &self.text);
        hash_opt_str(h, self.prefer.as_deref());
        hash_opt_str(h, self.avoid.as_deref());
        h.update(&self.alpha.to_le_bytes());
        h.update(&self.beta.to_le_bytes());
    }
}

/// Tool read/exec permission mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolMode {
    Read = 0,
    Exec = 1,
}

impl ToolMode {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Read),
            1 => Ok(Self::Exec),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid ToolMode tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> char {
        match self {
            Self::Read => 'r',
            Self::Exec => 'x',
        }
    }

    pub fn from_code(c: char) -> Result<Self, ProtocolError> {
        match c {
            'r' => Ok(Self::Read),
            'x' => Ok(Self::Exec),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown ToolMode code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::Read => "Read",
            Self::Exec => "Exec",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Read" => Ok(Self::Read),
            "Exec" => Ok(Self::Exec),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown ToolMode label '{}'",
                other
            ))),
        }
    }
}

/// Compact tool declaration bundled in a Cartridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSig {
    pub name: String,
    pub mode: ToolMode,
    pub params: Vec<ParamSig>,
    pub summary: String,
}

impl ToolSig {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        hash_str(h, &self.name);
        h.update(&[self.mode.as_u8()]);
        h.update(&(self.params.len() as u32).to_le_bytes());
        for p in &self.params {
            p.hash_into(h);
        }
        hash_str(h, &self.summary);
    }
}

/// Typed parameter descriptor inside `ToolSig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParamSig {
    pub name: String,
    pub param_type: String,
    pub required: bool,
    pub default_val: Option<String>,
}

impl ParamSig {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        hash_str(h, &self.name);
        hash_str(h, &self.param_type);
        h.update(&[u8::from(self.required)]);
        hash_opt_str(h, self.default_val.as_deref());
    }
}

/// Executable invariant kind bundled in a Cartridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VerifierKind {
    RegexForbid = 0,
    RegexRequire = 1,
    CmdGate = 2,
}

impl VerifierKind {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::RegexForbid),
            1 => Ok(Self::RegexRequire),
            2 => Ok(Self::CmdGate),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid VerifierKind tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::RegexForbid => "rf",
            Self::RegexRequire => "rr",
            Self::CmdGate => "cg",
        }
    }

    pub fn from_code(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "rf" => Ok(Self::RegexForbid),
            "rr" => Ok(Self::RegexRequire),
            "cg" => Ok(Self::CmdGate),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown VerifierKind code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::RegexForbid => "Regex Forbid",
            Self::RegexRequire => "Regex Require",
            Self::CmdGate => "Cmd Gate",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Regex Forbid" => Ok(Self::RegexForbid),
            "Regex Require" => Ok(Self::RegexRequire),
            "Cmd Gate" => Ok(Self::CmdGate),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown VerifierKind label '{}'",
                other
            ))),
        }
    }
}

/// Severity level for an executable verifier rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Severity {
    Error = 0,
    Warn = 1,
}

impl Severity {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Error),
            1 => Ok(Self::Warn),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid Severity tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> char {
        match self {
            Self::Error => 'e',
            Self::Warn => 'w',
        }
    }

    pub fn from_code(c: char) -> Result<Self, ProtocolError> {
        match c {
            'e' => Ok(Self::Error),
            'w' => Ok(Self::Warn),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown Severity code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::Error => "Error",
            Self::Warn => "Warn",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Error" => Ok(Self::Error),
            "Warn" => Ok(Self::Warn),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown Severity label '{}'",
                other
            ))),
        }
    }
}

/// Executable verifier bundled inside a Cartridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifierEntry {
    pub name: String,
    pub kind: VerifierKind,
    pub glob: String,
    pub pattern: String,
    pub severity: Severity,
    pub message: String,
}

impl VerifierEntry {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        hash_str(h, &self.name);
        h.update(&[self.kind.as_u8()]);
        hash_str(h, &self.glob);
        hash_str(h, &self.pattern);
        h.update(&[self.severity.as_u8()]);
        hash_str(h, &self.message);
    }
}

/// Memory record kind inside a Cartridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MemoryKind {
    Fact = 0,
    MicroSkill = 1,
    Node = 2,
}

impl MemoryKind {
    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn from_u8(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Fact),
            1 => Ok(Self::MicroSkill),
            2 => Ok(Self::Node),
            other => Err(ProtocolError::ValidationError(format!(
                "invalid MemoryKind tag: {}",
                other
            ))),
        }
    }

    pub fn code(self) -> char {
        match self {
            Self::Fact => 'f',
            Self::MicroSkill => 's',
            Self::Node => 'n',
        }
    }

    pub fn from_code(c: char) -> Result<Self, ProtocolError> {
        match c {
            'f' => Ok(Self::Fact),
            's' => Ok(Self::MicroSkill),
            'n' => Ok(Self::Node),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown MemoryKind code '{}'",
                other
            ))),
        }
    }

    pub fn english_label(self) -> &'static str {
        match self {
            Self::Fact => "Fact",
            Self::MicroSkill => "MicroSkill",
            Self::Node => "Node",
        }
    }

    pub fn from_english_label(s: &str) -> Result<Self, ProtocolError> {
        match s {
            "Fact" => Ok(Self::Fact),
            "MicroSkill" => Ok(Self::MicroSkill),
            "Node" => Ok(Self::Node),
            other => Err(ProtocolError::ValidationError(format!(
                "unknown MemoryKind label '{}'",
                other
            ))),
        }
    }
}

/// Curated memory summary bundled inside a Cartridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub kind: MemoryKind,
    pub key: String,
    pub summary: String,
}

impl MemoryEntry {
    fn hash_into(&self, h: &mut blake3::Hasher) {
        h.update(&[self.kind.as_u8()]);
        hash_str(h, &self.key);
        hash_str(h, &self.summary);
    }
}

fn hash_str(h: &mut blake3::Hasher, s: &str) {
    h.update(&(s.len() as u32).to_le_bytes());
    h.update(s.as_bytes());
}

fn hash_opt_str(h: &mut blake3::Hasher, s: Option<&str>) {
    match s {
        Some(v) => {
            h.update(&[1]);
            hash_str(h, v);
        }
        None => {
            h.update(&[0]);
        }
    }
}

fn compute_provenance_mac(
    key: &[u8],
    signer_id: &str,
    created_epoch: i64,
    ttl_secs: u64,
    ir_hex: &str,
    en_hex: &str,
) -> String {
    let key_hash = blake3::hash(key);
    let mut mac_payload = Vec::with_capacity(128 + signer_id.len() + ir_hex.len() + en_hex.len());
    mac_payload.extend_from_slice(b"BIFROST_PROV_V3|");
    mac_payload.extend_from_slice(&(signer_id.len() as u32).to_le_bytes());
    mac_payload.extend_from_slice(signer_id.as_bytes());
    mac_payload.extend_from_slice(&created_epoch.to_le_bytes());
    mac_payload.extend_from_slice(&ttl_secs.to_le_bytes());
    mac_payload.extend_from_slice(ir_hex.as_bytes());
    mac_payload.push(b'|');
    mac_payload.extend_from_slice(en_hex.as_bytes());
    let tag = blake3::keyed_hash(key_hash.as_bytes(), &mac_payload);
    hex::encode(&tag.as_bytes()[..16])
}

fn constant_time_eq_str(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}
