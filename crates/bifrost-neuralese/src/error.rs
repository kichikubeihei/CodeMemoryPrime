use thiserror::Error;

/// Errors produced by Bifrost v3 / Glass-Box Neuralese encoding, decoding, and verification.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("invalid wire magic: expected BF30")]
    InvalidMagic,

    #[error("unsupported wire version: {0}")]
    UnsupportedVersion(u16),

    #[error("truncated buffer: needed {needed} bytes, had {actual}")]
    TruncatedBuffer { needed: usize, actual: usize },

    #[error("invalid UTF-8 string in {context}: {detail}")]
    InvalidUtf8 {
        context: &'static str,
        detail: String,
    },

    #[error("checksum or digest mismatch: {0}")]
    ChecksumMismatch(String),

    #[error("covert-channel guard violation: {0}")]
    CovertChannelViolation(String),

    #[error("{format} parse error at line {line}: {detail}")]
    ParseError {
        format: &'static str,
        line: usize,
        detail: String,
    },

    #[error("validation error: {0}")]
    ValidationError(String),

    #[error("compression/decompression failed: {0}")]
    CompressionError(String),

    #[error("tokenizer error: {0}")]
    TokenizerError(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML parse error: {0}")]
    Toml(#[from] toml::de::Error),
}
