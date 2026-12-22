use crate::error::{TrustError, TrustErrorCode, TrustResult};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::Signer;
use serde::Serialize;
use std::collections::BTreeSet;

use crate::protocol::{TEE_REGISTRY_SCHEMA, TeeClaim, TeeProfile, TeeProfilePolicy, TeeRegistry};
use crate::signing::{
    decode_ed25519_public_key, decode_ed25519_signature, decode_ed25519_signing_key,
};

pub const TEE_REGISTRY_PUBLIC_KEY_B64: &str = "6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct TeeRegistrySigningPayload<'a> {
    schema: &'a str,
    version: &'a str,
    profiles: &'a [TeeProfilePolicy],
}

pub fn tee_registry_signing_payload(registry: &TeeRegistry) -> TrustResult<Vec<u8>> {
    serde_json::to_vec(&TeeRegistrySigningPayload {
        schema: &registry.schema,
        version: &registry.version,
        profiles: &registry.profiles,
    })
    .map_err(|error| {
        TrustError::new(
            TrustErrorCode::TeeRegistrySigningPayloadSerializationFailed,
            format!("serialize TEE registry signing payload: {error}"),
        )
        .with_source(error)
    })
}

pub fn verify_tee_registry_signature(
    registry_json: &str,
    public_key_b64: &str,
) -> TrustResult<TeeRegistry> {
    let registry: TeeRegistry = serde_json::from_str(registry_json).map_err(|error| {
        TrustError::new(
            TrustErrorCode::TeeRegistryJsonInvalid,
            format!("parse TEE registry: {error}"),
        )
        .with_source(error)
    })?;
    validate_tee_registry_shape(&registry)?;
    if registry.signature_b64.trim().is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::TeeRegistrySignatureMissing,
            "TEE registry is missing signatureB64",
        ));
    }
    let public_key = decode_ed25519_public_key(public_key_b64, "TEE registry public key")?;
    let signature = decode_ed25519_signature(&registry.signature_b64, "TEE registry signature")?;
    let payload = tee_registry_signing_payload(&registry)?;
    public_key.verify_strict(&payload, &signature).map_err(|error| {
        TrustError::new(
            TrustErrorCode::TeeRegistrySignatureVerificationFailed,
            format!("verify TEE registry signature: {error}"),
        )
        .with_source(error)
    })?;
    Ok(registry)
}

pub fn verify_tee_registry_signature_with_keys(
    registry_json: &str,
    public_keys_b64: &str,
) -> TrustResult<TeeRegistry> {
    let public_keys = split_public_keys(public_keys_b64);
    if public_keys.is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::TeeRegistryPublicKeysMissing,
            "at least one TEE registry public key is required",
        ));
    }

    let mut last_error = None;
    for public_key in public_keys {
        match verify_tee_registry_signature(registry_json, public_key) {
            Ok(registry) => return Ok(registry),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        TrustError::new(
            TrustErrorCode::TeeRegistrySignatureNoMatchingKey,
            "TEE registry signature did not match any public key",
        )
    }))
}

fn split_public_keys(public_keys_b64: &str) -> Vec<&str> {
    public_keys_b64
        .split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect()
}

pub fn sign_tee_registry(
    mut registry: TeeRegistry,
    signing_key_b64: &str,
) -> TrustResult<TeeRegistry> {
    validate_tee_registry_shape(&registry)?;
    let signing_key = decode_ed25519_signing_key(signing_key_b64, "TEE registry signing key")?;
    let payload = tee_registry_signing_payload(&registry)?;
    registry.signature_b64 = STANDARD.encode(signing_key.sign(&payload).to_bytes());
    Ok(registry)
}

pub fn derive_tee_registry_public_key_b64(signing_key_b64: &str) -> TrustResult<String> {
    let signing_key = decode_ed25519_signing_key(signing_key_b64, "TEE registry signing key")?;
    Ok(STANDARD.encode(signing_key.verifying_key().to_bytes()))
}

pub(crate) fn validate_tee_claims(
    profile: &TeeProfilePolicy,
    claims: &[TeeClaim],
    document_name: &str,
) -> TrustResult<()> {
    if profile.claims.is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::TeeRegistryProfileClaimsMissing,
            "TEE registry profile did not include claims",
        ));
    }
    if claims.is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::AttestationClaimsMissing,
            format!("{document_name} did not include TEE claims"),
        ));
    }
    for requirement in &profile.claims {
        let claim = claims
            .iter()
            .find(|claim| claim.name == requirement.name)
            .ok_or_else(|| {
                TrustError::new(
                    TrustErrorCode::AttestationRequiredClaimMissing,
                    format!(
                        "{document_name} is missing registry-required claim {}",
                        requirement.name
                    ),
                )
            })?;
        if claim.value != requirement.value {
            return Err(TrustError::new(
                TrustErrorCode::AttestationClaimValueMismatch,
                format!(
                    "{document_name} claim {} does not match the registry value",
                    requirement.name
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn profile_for_attested_worker_claims<'a>(
    registry: &'a TeeRegistry,
    tee_profile: &TeeProfile,
    attested_worker_version: &str,
) -> TrustResult<&'a TeeProfilePolicy> {
    let attested_worker_version = attested_worker_version.trim();
    if attested_worker_version.is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::TeeRegistryWorkerVersionRequired,
            "selected worker version is required",
        ));
    }
    registry
        .attested_worker_profile(tee_profile, attested_worker_version)
        .ok_or_else(|| {
            TrustError::new(
                TrustErrorCode::TeeRegistryProfileVersionMissing,
                "TEE registry does not include selected worker TEE profile and version",
            )
        })
}

fn validate_tee_registry_shape(registry: &TeeRegistry) -> TrustResult<()> {
    if registry.schema != TEE_REGISTRY_SCHEMA {
        return Err(TrustError::new(
            TrustErrorCode::TeeRegistrySchemaUnsupported,
            "TEE registry schema is unsupported",
        ));
    }
    if registry.version.trim().is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::TeeRegistryVersionMissing,
            "TEE registry version is empty",
        ));
    }
    if registry.profiles.is_empty() {
        return Err(TrustError::new(
            TrustErrorCode::TeeRegistryProfilesMissing,
            "TEE registry profiles are required",
        ));
    }
    let mut profile_keys = BTreeSet::new();
    for profile in &registry.profiles {
        let sev_snp_pair_mismatch = (profile.tee_profile == TeeProfile::SevSnp)
            != (profile.evidence_format == crate::EvidenceFormat::AmdSevSnpReport);
        if sev_snp_pair_mismatch {
            return Err(TrustError::new(
                TrustErrorCode::EvidenceFormatUnsupported,
                "registry profile and evidence format do not match",
            ));
        }
        if profile.attested_worker_version.trim().is_empty() {
            return Err(TrustError::new(
                TrustErrorCode::TeeRegistryProfileWorkerVersionMissing,
                "TEE registry profile attestedWorkerVersion is empty",
            ));
        }
        let profile_key = format!(
            "{}:{}",
            profile.tee_profile.as_wire_name(),
            profile.attested_worker_version
        );
        if !profile_keys.insert(profile_key) {
            return Err(TrustError::new(
                TrustErrorCode::TeeRegistryProfileDuplicated,
                "TEE registry profile teeProfile and attestedWorkerVersion are duplicated",
            ));
        }
        if profile.claims.is_empty() {
            return Err(TrustError::new(
                TrustErrorCode::TeeRegistryProfileClaimsMissing,
                "TEE registry profile claims are required",
            ));
        }
        for claim in &profile.claims {
            if claim.name.trim().is_empty() {
                return Err(TrustError::new(
                    TrustErrorCode::TeeRegistryProfileClaimNameMissing,
                    "TEE registry profile claim name is empty",
                ));
            }
            if claim.value.trim().is_empty() {
                return Err(TrustError::new(
                    TrustErrorCode::TeeRegistryProfileClaimValueMissing,
                    "TEE registry profile claim value is empty",
                ));
            }
        }
    }
    Ok(())
}
