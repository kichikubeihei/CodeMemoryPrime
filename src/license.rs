use base64::Engine;
use ed25519_dalek::{Signature, Verifier as EdVerifier, VerifyingKey};
use fips204::ml_dsa_87;
use fips204::traits::{SerDes, Verifier as PqVerifier};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

// Production Ed25519 public key (32 bytes base64-encoded) for CodeMemoryPrime CNSA 2.0 PQ1 licensing.
pub const DEFAULT_ED25519_PUBLIC_KEY_B64: &str = "5LCAUejgP8WvvcqUWjPLha/YvZ8IaGmipYBs8699zVs=";

// Production FIPS 204 ML-DSA-87 public key (2592 bytes base64-encoded) for CNSA 2.0 PQ1 licensing.
pub const DEFAULT_MLDSA87_PUBLIC_KEY_B64: &str = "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";

/// Domain-separation context string shared with the ML-DSA-87 license issuer (`@noble/post-quantum`).
pub const PQ1_CONTEXT: &[u8] = b"CMP-PQ1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LicensePayload {
    pub licensee: String,
    pub seats: u32,
    pub expires: String,      // YYYY-MM-DD
    pub license_type: String, // "commercial" | "enterprise"
    #[serde(default)]
    pub entitlements: Vec<String>, // e.g. ["pro"] or ["cartridge:coding.rust"]
    #[serde(default)]
    pub alg: String, // "ed25519+ml-dsa-87"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LicenseStatus {
    FreeTier {
        message: String,
    },
    ValidCommercial {
        licensee: String,
        seats: u32,
        expires: String,
        license_type: String,
        entitlements: Vec<String>,
        alg: String,
    },
    Expired {
        licensee: String,
        expires: String,
    },
    Invalid {
        reason: String,
    },
}

impl LicenseStatus {
    /// Returns true if the active license grants the requested entitlement
    /// (e.g. `"pro"` or `"cartridge:coding.rust"`).
    pub fn has_entitlement(&self, entitlement: &str) -> bool {
        match self {
            LicenseStatus::ValidCommercial { entitlements, .. } => {
                entitlements.is_empty()
                    || entitlements
                        .iter()
                        .any(|e| e == "pro" || e == "*" || e == entitlement)
            }
            _ => false,
        }
    }
}

pub fn calculate_chunk_hash(code_content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(code_content.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn get_license_file_path() -> Option<std::path::PathBuf> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()?;
    let home_path = std::path::PathBuf::from(home);
    let p1 = home_path.join(".cmp").join("license.key");
    if p1.exists() {
        return Some(p1);
    }
    let p2 = home_path.join(".codememoryprime").join("license.key");
    if p2.exists() {
        return Some(p2);
    }
    Some(p1)
}

pub fn read_license_from_disk() -> Option<String> {
    if let Some(p) = get_license_file_path() {
        if p.exists() {
            if let Ok(content) = std::fs::read_to_string(p) {
                let trimmed = content.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

pub fn try_refresh_license_online(current_key: &str) -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_millis(2500))
        .build()
        .ok()?;

    let resp = client
        .get("https://www.codememoryprime.com/api/refresh-license")
        .query(&[("key", current_key)])
        .send()
        .ok()?;

    if resp.status().is_success() {
        let json: serde_json::Value = resp.json().ok()?;
        if let Some(new_key) = json.get("license_key").and_then(|k| k.as_str()) {
            if let Some(path) = get_license_file_path() {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&path, new_key.trim());
            }
            return Some(new_key.trim().to_string());
        }
    }
    None
}

fn check_expiration_status(payload: &LicensePayload) -> Option<LicenseStatus> {
    if let Ok(exp_date) = chrono::NaiveDate::parse_from_str(&payload.expires, "%Y-%m-%d") {
        let now = chrono::Local::now().naive_local().date();
        if now > exp_date {
            return Some(LicenseStatus::Expired {
                licensee: payload.licensee.clone(),
                expires: payload.expires.clone(),
            });
        }
    }
    None
}

/// Pure cryptographic verification for hybrid `CMP-PQ1-<payload>.<ed25519_sig>.<mldsa87_sig>` keys.
/// Both Ed25519 and FIPS 204 ML-DSA-87 signatures MUST verify over the raw payload JSON bytes.
pub fn verify_hybrid_key_with_pubkeys(
    key: &str,
    ed25519_pk: &[u8; 32],
    mldsa87_pk: &[u8],
) -> LicenseStatus {
    let trimmed = key.trim();
    let Some(rest) = trimmed.strip_prefix("CMP-PQ1-") else {
        return LicenseStatus::Invalid {
            reason: "Expected CMP-PQ1- prefix for post-quantum hybrid license key.".to_string(),
        };
    };

    let parts: Vec<&str> = rest.split('.').collect();
    if parts.len() != 3 {
        return LicenseStatus::Invalid {
            reason: "CMP-PQ1 license format invalid. Expected payload.ed25519_sig.mldsa87_sig."
                .to_string(),
        };
    }

    let b64 = &base64::engine::general_purpose::STANDARD;
    let Ok(payload_bytes) = b64.decode(parts[0]) else {
        return LicenseStatus::Invalid {
            reason: "Failed to decode PQ1 license payload base64.".to_string(),
        };
    };
    let Ok(ed_sig_bytes) = b64.decode(parts[1]) else {
        return LicenseStatus::Invalid {
            reason: "Failed to decode PQ1 Ed25519 signature base64.".to_string(),
        };
    };
    let Ok(pq_sig_bytes) = b64.decode(parts[2]) else {
        return LicenseStatus::Invalid {
            reason: "Failed to decode PQ1 ML-DSA-87 signature base64.".to_string(),
        };
    };

    let Ok(payload) = serde_json::from_slice::<LicensePayload>(&payload_bytes) else {
        return LicenseStatus::Invalid {
            reason: "Invalid JSON payload structure inside PQ1 license key.".to_string(),
        };
    };

    if !payload.alg.is_empty() && payload.alg != "ed25519+ml-dsa-87" {
        return LicenseStatus::Invalid {
            reason: format!("Unsupported PQ1 license algorithm '{}'.", payload.alg),
        };
    }

    let Ok(ed_sig_arr): Result<[u8; 64], _> = ed_sig_bytes.try_into() else {
        return LicenseStatus::Invalid {
            reason: "Ed25519 signature length must be 64 bytes.".to_string(),
        };
    };
    let ed_sig = Signature::from_bytes(&ed_sig_arr);
    let Ok(verifying_key) = VerifyingKey::from_bytes(ed25519_pk) else {
        return LicenseStatus::Invalid {
            reason: "Failed to parse compiled Ed25519 public key.".to_string(),
        };
    };
    if verifying_key.verify_strict(&payload_bytes, &ed_sig).is_err() {
        return LicenseStatus::Invalid {
            reason: "Ed25519 signature verification failed.".to_string(),
        };
    }

    let Ok(pq_pk_arr): Result<[u8; ml_dsa_87::PK_LEN], _> = mldsa87_pk.try_into() else {
        return LicenseStatus::Invalid {
            reason: format!(
                "Compiled ML-DSA-87 public key must be {} bytes.",
                ml_dsa_87::PK_LEN
            ),
        };
    };
    let Ok(pq_pk) = ml_dsa_87::PublicKey::try_from_bytes(pq_pk_arr) else {
        return LicenseStatus::Invalid {
            reason: "Failed to parse compiled ML-DSA-87 public key.".to_string(),
        };
    };
    let Ok(pq_sig_arr): Result<[u8; ml_dsa_87::SIG_LEN], _> = pq_sig_bytes.try_into() else {
        return LicenseStatus::Invalid {
            reason: format!(
                "ML-DSA-87 signature length must be {} bytes.",
                ml_dsa_87::SIG_LEN
            ),
        };
    };
    if !pq_pk.verify(&payload_bytes, &pq_sig_arr, PQ1_CONTEXT) {
        return LicenseStatus::Invalid {
            reason: "ML-DSA-87 signature verification failed.".to_string(),
        };
    }

    if let Some(expired) = check_expiration_status(&payload) {
        return expired;
    }

    let alg = if payload.alg.is_empty() {
        "ed25519+ml-dsa-87".to_string()
    } else {
        payload.alg
    };

    LicenseStatus::ValidCommercial {
        licensee: payload.licensee,
        seats: payload.seats,
        expires: payload.expires,
        license_type: payload.license_type,
        entitlements: payload.entitlements,
        alg,
    }
}

fn verify_legacy_ed25519_key(key: &str) -> LicenseStatus {
    let parts: Vec<&str> = key.split('.').collect();
    if parts.len() != 2 {
        return LicenseStatus::Invalid {
            reason: "License key format invalid. Expected payload.signature format.".to_string(),
        };
    }

    let payload_part = parts[0]
        .trim_start_matches("CMP-LICENSE-")
        .trim_start_matches("DIVIDER-LICENSE-");
    let sig_part = parts[1];

    let b64 = &base64::engine::general_purpose::STANDARD;
    let Ok(payload_bytes) = b64.decode(payload_part) else {
        return LicenseStatus::Invalid {
            reason: "Failed to decode license payload base64.".to_string(),
        };
    };

    let Ok(sig_bytes) = b64.decode(sig_part) else {
        return LicenseStatus::Invalid {
            reason: "Failed to decode license signature base64.".to_string(),
        };
    };

    let Ok(payload) = serde_json::from_slice::<LicensePayload>(&payload_bytes) else {
        return LicenseStatus::Invalid {
            reason: "Invalid JSON payload structure inside license key.".to_string(),
        };
    };

    if let Ok(exp_date) = chrono::NaiveDate::parse_from_str(&payload.expires, "%Y-%m-%d") {
        let now = chrono::Local::now().naive_local().date();
        let days_remaining = (exp_date - now).num_days();

        if payload.license_type == "enterprise" && days_remaining <= 7 {
            if let Some(refreshed_key) = try_refresh_license_online(key) {
                if refreshed_key != key {
                    return check_license_key(Some(&refreshed_key));
                }
            }
        }

        if now > exp_date {
            return LicenseStatus::Expired {
                licensee: payload.licensee,
                expires: payload.expires,
            };
        }
    }

    let Ok(sig_arr): Result<[u8; 64], _> = sig_bytes.try_into() else {
        return LicenseStatus::Invalid {
            reason: "Signature length must be 64 bytes.".to_string(),
        };
    };
    let sig = Signature::from_bytes(&sig_arr);

    let Ok(pub_bytes) = b64.decode(DEFAULT_ED25519_PUBLIC_KEY_B64) else {
        return LicenseStatus::Invalid {
            reason: "Failed to decode compiled public key.".to_string(),
        };
    };

    let Ok(pub_arr): Result<[u8; 32], _> = pub_bytes.try_into() else {
        return LicenseStatus::Invalid {
            reason: "Compiled public key is not 32 bytes.".to_string(),
        };
    };

    let Ok(verifying_key) = VerifyingKey::from_bytes(&pub_arr) else {
        return LicenseStatus::Invalid {
            reason: "Failed to parse compiled public key.".to_string(),
        };
    };

    if verifying_key.verify(&payload_bytes, &sig).is_err() {
        return LicenseStatus::Invalid {
            reason: "Signature verification failed.".to_string(),
        };
    }

    LicenseStatus::ValidCommercial {
        licensee: payload.licensee,
        seats: payload.seats,
        expires: payload.expires,
        license_type: payload.license_type,
        entitlements: payload.entitlements,
        alg: "ed25519-legacy".to_string(),
    }
}

pub fn check_license_key(key_str: Option<&str>) -> LicenseStatus {
    let key = match key_str {
        Some(k) if !k.trim().is_empty() => k.trim().to_string(),
        _ => match std::env::var("CMP_LICENSE_KEY")
            .or_else(|_| std::env::var("DIVIDER_LICENSE_KEY"))
        {
            Ok(k) if !k.trim().is_empty() => k,
            _ => match read_license_from_disk() {
                Some(k) => k,
                None => {
                    return LicenseStatus::FreeTier {
                        message: "Running CodeMemoryPrime (CMP) Open-Source Core (MIT). Unlimited personal & commercial use of Core; for Pro cartridges & Team licensing, visit https://www.codememoryprime.com".to_string(),
                    };
                }
            },
        },
    };

    if key.starts_with("CMP-PQ1-") {
        let b64 = &base64::engine::general_purpose::STANDARD;
        let Ok(ed_bytes) = b64.decode(DEFAULT_ED25519_PUBLIC_KEY_B64) else {
            return LicenseStatus::Invalid {
                reason: "Failed to decode compiled Ed25519 public key.".to_string(),
            };
        };
        let Ok(ed_arr): Result<[u8; 32], _> = ed_bytes.try_into() else {
            return LicenseStatus::Invalid {
                reason: "Compiled Ed25519 public key is not 32 bytes.".to_string(),
            };
        };
        let Ok(pq_bytes) = b64.decode(DEFAULT_MLDSA87_PUBLIC_KEY_B64) else {
            return LicenseStatus::Invalid {
                reason: "Failed to decode compiled ML-DSA-87 public key.".to_string(),
            };
        };

        let status = verify_hybrid_key_with_pubkeys(&key, &ed_arr, &pq_bytes);

        if let LicenseStatus::ValidCommercial {
            ref expires,
            ref license_type,
            ..
        } = status
        {
            if license_type == "enterprise" {
                if let Ok(exp_date) = chrono::NaiveDate::parse_from_str(expires, "%Y-%m-%d") {
                    let now = chrono::Local::now().naive_local().date();
                    if (exp_date - now).num_days() <= 7 {
                        if let Some(refreshed_key) = try_refresh_license_online(&key) {
                            if refreshed_key != key {
                                return check_license_key(Some(&refreshed_key));
                            }
                        }
                    }
                }
            }
        }
        return status;
    }

    let allow_legacy = std::env::var("CMP_ALLOW_LEGACY_ED25519")
        .ok()
        .as_deref()
        == Some("1");
    if !allow_legacy {
        return LicenseStatus::Invalid {
            reason: "Legacy Ed25519-only key format is deprecated (NSA CNSA 2.0 requires CMP-PQ1 hybrid Ed25519+ML-DSA-87). Set CMP_ALLOW_LEGACY_ED25519=1 only for temporary migration.".to_string(),
        };
    }

    verify_legacy_ed25519_key(&key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer as EdSigner, SigningKey};
    use fips204::traits::{KeyGen, Signer as PqSigner};

    fn make_hybrid_key(
        ed_sk: &SigningKey,
        pq_sk: &ml_dsa_87::PrivateKey,
        payload: &LicensePayload,
    ) -> String {
        let payload_json = serde_json::to_vec(payload).unwrap();
        let ed_sig = ed_sk.sign(&payload_json);
        let pq_sig = pq_sk.try_sign(&payload_json, PQ1_CONTEXT).unwrap();
        let b64 = &base64::engine::general_purpose::STANDARD;
        format!(
            "CMP-PQ1-{}.{}.{}",
            b64.encode(&payload_json),
            b64.encode(ed_sig.to_bytes()),
            b64.encode(pq_sig)
        )
    }

    #[test]
    fn test_pq1_hybrid_roundtrip_and_entitlements() {
        let ed_sk = SigningKey::from_bytes(&[7u8; 32]);
        let ed_pk = ed_sk.verifying_key().to_bytes();
        let (pq_pk, pq_sk) = ml_dsa_87::KG::keygen_from_seed(&[0x42u8; 32]);
        let pq_pk_bytes = pq_pk.into_bytes();

        let payload = LicensePayload {
            licensee: "PQ1 Tester".to_string(),
            seats: 5,
            expires: "2099-12-31".to_string(),
            license_type: "commercial".to_string(),
            entitlements: vec!["pro".to_string()],
            alg: "ed25519+ml-dsa-87".to_string(),
        };
        let key = make_hybrid_key(&ed_sk, &pq_sk, &payload);

        let status = verify_hybrid_key_with_pubkeys(&key, &ed_pk, &pq_pk_bytes);
        assert!(matches!(status, LicenseStatus::ValidCommercial { .. }));
        assert!(status.has_entitlement("pro"));
        assert!(status.has_entitlement("cartridge:coding.rust"));

        // Per-cartridge scoped entitlement
        let scoped_payload = LicensePayload {
            entitlements: vec!["cartridge:coding.rust".to_string()],
            ..payload
        };
        let scoped_key = make_hybrid_key(&ed_sk, &pq_sk, &scoped_payload);
        let scoped_status = verify_hybrid_key_with_pubkeys(&scoped_key, &ed_pk, &pq_pk_bytes);
        assert!(scoped_status.has_entitlement("cartridge:coding.rust"));
        assert!(!scoped_status.has_entitlement("cartridge:re.android"));
        assert!(!scoped_status.has_entitlement("pro"));
    }

    #[test]
    fn test_pq1_tamper_detection() {
        let ed_sk = SigningKey::from_bytes(&[9u8; 32]);
        let ed_pk = ed_sk.verifying_key().to_bytes();
        let (pq_pk, pq_sk) = ml_dsa_87::KG::keygen_from_seed(&[0x43u8; 32]);
        let pq_pk_bytes = pq_pk.into_bytes();

        let payload = LicensePayload {
            licensee: "Tamper Target".to_string(),
            seats: 1,
            expires: "2099-12-31".to_string(),
            license_type: "commercial".to_string(),
            entitlements: vec!["pro".to_string()],
            alg: "ed25519+ml-dsa-87".to_string(),
        };
        let key = make_hybrid_key(&ed_sk, &pq_sk, &payload);
        let parts: Vec<&str> = key.strip_prefix("CMP-PQ1-").unwrap().split('.').collect();

        // 1. Tamper payload
        let b64 = &base64::engine::general_purpose::STANDARD;
        let mut altered_payload = payload.clone();
        altered_payload.seats = 999;
        let bad_payload_b64 = b64.encode(serde_json::to_vec(&altered_payload).unwrap());
        let bad_payload_key = format!("CMP-PQ1-{}.{}.{}", bad_payload_b64, parts[1], parts[2]);
        assert!(matches!(
            verify_hybrid_key_with_pubkeys(&bad_payload_key, &ed_pk, &pq_pk_bytes),
            LicenseStatus::Invalid { .. }
        ));

        // 2. Tamper Ed25519 signature (flip 1 byte)
        let mut ed_bytes = b64.decode(parts[1]).unwrap();
        ed_bytes[0] ^= 0xff;
        let bad_ed_key = format!("CMP-PQ1-{}.{}.{}", parts[0], b64.encode(&ed_bytes), parts[2]);
        assert!(matches!(
            verify_hybrid_key_with_pubkeys(&bad_ed_key, &ed_pk, &pq_pk_bytes),
            LicenseStatus::Invalid { .. }
        ));

        // 3. Tamper ML-DSA-87 signature (flip 1 byte)
        let mut pq_bytes = b64.decode(parts[2]).unwrap();
        pq_bytes[10] ^= 0xff;
        let bad_pq_key = format!("CMP-PQ1-{}.{}.{}", parts[0], parts[1], b64.encode(&pq_bytes));
        assert!(matches!(
            verify_hybrid_key_with_pubkeys(&bad_pq_key, &ed_pk, &pq_pk_bytes),
            LicenseStatus::Invalid { .. }
        ));
    }

    #[test]
    fn test_pq1_expired_license() {
        let ed_sk = SigningKey::from_bytes(&[11u8; 32]);
        let ed_pk = ed_sk.verifying_key().to_bytes();
        let (pq_pk, pq_sk) = ml_dsa_87::KG::keygen_from_seed(&[0x44u8; 32]);
        let pq_pk_bytes = pq_pk.into_bytes();

        let payload = LicensePayload {
            licensee: "Expired PQ1".to_string(),
            seats: 2,
            expires: "2020-01-01".to_string(),
            license_type: "commercial".to_string(),
            entitlements: vec!["pro".to_string()],
            alg: "ed25519+ml-dsa-87".to_string(),
        };
        let key = make_hybrid_key(&ed_sk, &pq_sk, &payload);
        let res = verify_hybrid_key_with_pubkeys(&key, &ed_pk, &pq_pk_bytes);
        match res {
            LicenseStatus::Expired { licensee, expires } => {
                assert_eq!(licensee, "Expired PQ1");
                assert_eq!(expires, "2020-01-01");
            }
            other => panic!("Expected Expired status, got {:?}", other),
        }
    }

    #[test]
    fn test_legacy_key_rejected_unless_migration_env_set() {
        let payload = LicensePayload {
            licensee: "Legacy Tester".to_string(),
            seats: 1,
            expires: "2020-01-01".to_string(),
            license_type: "commercial".to_string(),
            entitlements: vec![],
            alg: String::new(),
        };
        let b64 = &base64::engine::general_purpose::STANDARD;
        let key = format!(
            "CMP-LICENSE-{}.{}",
            b64.encode(serde_json::to_vec(&payload).unwrap()),
            b64.encode([0u8; 64])
        );

        std::env::remove_var("CMP_ALLOW_LEGACY_ED25519");
        let rejected = check_license_key(Some(&key));
        match rejected {
            LicenseStatus::Invalid { reason } => {
                assert!(reason.contains("CMP-PQ1"));
            }
            other => panic!("Expected Invalid deprecation message, got {:?}", other),
        }

        std::env::set_var("CMP_ALLOW_LEGACY_ED25519", "1");
        let expired_legacy = check_license_key(Some(&key));
        std::env::remove_var("CMP_ALLOW_LEGACY_ED25519");
        assert!(matches!(expired_legacy, LicenseStatus::Expired { .. }));
    }

    #[test]
    fn test_compiled_production_pq1_public_keys_valid_and_not_dev_seed() {
        let b64 = &base64::engine::general_purpose::STANDARD;
        let ed_bytes = b64.decode(DEFAULT_ED25519_PUBLIC_KEY_B64).unwrap();
        let ed_arr: [u8; 32] = ed_bytes.try_into().unwrap();
        assert!(VerifyingKey::from_bytes(&ed_arr).is_ok());
        assert_ne!(
            DEFAULT_ED25519_PUBLIC_KEY_B64,
            "453G9lTA37XHXhDe+sw/yoEIjybAtP/cNWhlJpnvvx8="
        );

        let pq_bytes = b64.decode(DEFAULT_MLDSA87_PUBLIC_KEY_B64).unwrap();
        let pq_arr: [u8; ml_dsa_87::PK_LEN] = pq_bytes.try_into().unwrap();
        assert!(ml_dsa_87::PublicKey::try_from_bytes(pq_arr).is_ok());
        let (dev_pq_pk, _) = ml_dsa_87::KG::keygen_from_seed(&[0x42u8; 32]);
        assert_ne!(
            DEFAULT_MLDSA87_PUBLIC_KEY_B64,
            b64.encode(dev_pq_pk.into_bytes())
        );
    }

    #[test]
    fn test_invalid_license_format() {
        let res = check_license_key(Some("CMP-PQ1-badpayload.badsig"));
        assert!(matches!(res, LicenseStatus::Invalid { .. }));
    }

    #[test]
    fn test_noble_js_cross_language_pq1_interop() {
        let b64 = &base64::engine::general_purpose::STANDARD;
        let ed_pk: [u8; 32] = b64
            .decode("6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=")
            .unwrap()
            .try_into()
            .unwrap();
        let (test_pq_pk, _) = ml_dsa_87::KG::keygen_from_seed(&[0x42u8; 32]);
        let pq_pk = test_pq_pk.into_bytes().to_vec();
        let node_signed_key = "CMP-PQ1-eyJsaWNlbnNlZSI6Ik5vYmxlSW50ZXJvcFZlY3RvciIsInNlYXRzIjoyLCJleHBpcmVzIjoiMjA5OS0xMi0zMSIsImxpY2Vuc2VfdHlwZSI6ImNvbW1lcmNpYWwiLCJlbnRpdGxlbWVudHMiOlsicHJvIl0sImFsZyI6ImVkMjU1MTkrbWwtZHNhLTg3In0=.YVWGOydMlYKasfcKnIzn2vhGMduYCGY1rKhTO3+Smha8zxXva6BUZBmUvfkB+HLe69N3DfkWHYtnh4v6WIXDAg==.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";
        let status = verify_hybrid_key_with_pubkeys(node_signed_key, &ed_pk, &pq_pk);
        assert!(
            matches!(
                status,
                LicenseStatus::ValidCommercial {
                    ref licensee,
                    seats: 2,
                    ..
                } if licensee == "NobleInteropVector"
            ),
            "Expected ValidCommercial from Noble JS signed PQ1 vector, got {:?}",
            status
        );
        assert!(status.has_entitlement("pro"));
    }
}
