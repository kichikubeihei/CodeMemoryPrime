use crate::error::ProtocolError;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use tiktoken_rs::CoreBPE;

static CL100K_BPE: OnceLock<Result<CoreBPE, String>> = OnceLock::new();
static O200K_BPE: OnceLock<Result<CoreBPE, String>> = OnceLock::new();

/// Exact BPE token counts across OpenAI `cl100k_base` and `o200k_base` encodings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenCounts {
    pub cl100k: usize,
    pub o200k: usize,
}

fn get_cl100k() -> Result<&'static CoreBPE, ProtocolError> {
    let res = CL100K_BPE.get_or_init(|| tiktoken_rs::cl100k_base().map_err(|e| e.to_string()));
    match res {
        Ok(bpe) => Ok(bpe),
        Err(msg) => Err(ProtocolError::TokenizerError(format!(
            "cl100k_base init failed: {}",
            msg
        ))),
    }
}

fn get_o200k() -> Result<&'static CoreBPE, ProtocolError> {
    let res = O200K_BPE.get_or_init(|| tiktoken_rs::o200k_base().map_err(|e| e.to_string()));
    match res {
        Ok(bpe) => Ok(bpe),
        Err(msg) => Err(ProtocolError::TokenizerError(format!(
            "o200k_base init failed: {}",
            msg
        ))),
    }
}

/// Counts exact `cl100k_base` BPE tokens for `text`.
pub fn count_cl100k_tokens(text: &str) -> Result<usize, ProtocolError> {
    if text.is_empty() {
        return Ok(0);
    }
    let bpe = get_cl100k()?;
    Ok(bpe.encode_with_special_tokens(text).len())
}

/// Counts exact `o200k_base` BPE tokens for `text`.
pub fn count_o200k_tokens(text: &str) -> Result<usize, ProtocolError> {
    if text.is_empty() {
        return Ok(0);
    }
    let bpe = get_o200k()?;
    Ok(bpe.encode_with_special_tokens(text).len())
}

/// Counts exact tokens on both `cl100k_base` and `o200k_base`.
pub fn count_tokens_pair(text: &str) -> Result<TokenCounts, ProtocolError> {
    Ok(TokenCounts {
        cl100k: count_cl100k_tokens(text)?,
        o200k: count_o200k_tokens(text)?,
    })
}

/// Measures identical leading `cl100k_base` prefix tokens between two wire strings
/// (`shared_prefix_tokens`, `a_total_tokens`, `overlap_pct_of_a`) for KV-cache telemetry.
pub fn measure_cl100k_prefix_overlap(
    a: &str,
    b: &str,
) -> Result<(usize, usize, f64), ProtocolError> {
    let bpe = get_cl100k()?;
    let ta = bpe.encode_with_special_tokens(a);
    let tb = bpe.encode_with_special_tokens(b);
    let shared = ta.iter().zip(tb.iter()).take_while(|(x, y)| x == y).count();
    let a_len = ta.len();
    let pct = if a_len == 0 {
        if tb.is_empty() {
            100.0
        } else {
            0.0
        }
    } else {
        (shared as f64 / a_len as f64) * 100.0
    };
    Ok((shared, a_len, pct))
}
