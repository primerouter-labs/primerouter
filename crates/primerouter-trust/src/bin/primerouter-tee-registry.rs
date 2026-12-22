use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signer, SigningKey};
use openssl::sha::sha256;
use primerouter_trust::{
    AttestationDocument, AttestationVerificationPolicy, EVIDENCE_FORMAT_AMD_SEV_SNP_REPORT,
    EvidenceFormat, TEE_PROFILE_SEV_SNP, TEE_REGISTRY_SCHEMA,
    TEE_REGISTRY_SCHEMA as REGISTRY_SCHEMA, TeeClaim, TeeClaimPolicy, TeeProfile, TeeProfilePolicy,
    TeeRegistry, derive_tee_registry_public_key_b64, sign_tee_registry,
    validate_attestation_document, verified_sev_snp_claims_from_evidence,
    verify_tee_registry_signature,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const TEE_RELEASE_BUNDLE_SCHEMA: &str = "primerouter.tee_release_bundle.v1";

type CliResult<T> = Result<T, Box<dyn Error>>;

fn main() {
    if let Err(error) = run() {
        eprintln!("primerouter-tee-registry: {error}");
        std::process::exit(1);
    }
}

fn run() -> CliResult<()> {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let remaining = args.collect::<Vec<_>>();
    match command.as_str() {
        "inspect-snp-evidence" => inspect_snp_evidence(Args::new(remaining)),
        "snp-registry" => snp_registry(Args::new(remaining)),
        "sign-registry" => sign_registry(Args::new(remaining)),
        "build-release" => build_release(Args::new(remaining)),
        "verify-attestation" => verify_attestation(Args::new(remaining)),
        "-h" | "--help" | "" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown command {other}").into()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseBundleSpec {
    version: String,
    sequence: u64,
    #[serde(default)]
    git_commit: Option<String>,
    issued_at_unix: u64,
    #[serde(default)]
    expires_at_unix: Option<u64>,
    signing_key_id: String,
    #[serde(default)]
    previous_bundle_sha256: Option<String>,
    #[serde(default = "default_registry_path")]
    registry_path: String,
    artifacts: Vec<ReleaseArtifactSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseArtifactSpec {
    source_path: PathBuf,
    path: String,
    platform: String,
    architecture: String,
    format: String,
    tee_profile: String,
    attested_worker_version: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseManifest<'a> {
    schema: &'static str,
    version: &'a str,
    sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_commit: Option<&'a str>,
    issued_at_unix: u64,
    expires_at_unix: Option<u64>,
    signing_key_id: &'a str,
    previous_bundle_sha256: Option<&'a str>,
    registry_path: &'a str,
    artifacts: &'a [ReleaseArtifact],
    signature_b64: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseManifestSigningPayload<'a> {
    schema: &'static str,
    version: &'a str,
    sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    git_commit: Option<&'a str>,
    issued_at_unix: u64,
    expires_at_unix: Option<u64>,
    signing_key_id: &'a str,
    previous_bundle_sha256: Option<&'a str>,
    registry_path: &'a str,
    artifacts: &'a [ReleaseArtifact],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReleaseArtifact {
    path: String,
    platform: String,
    architecture: String,
    format: String,
    tee_profile: String,
    attested_worker_version: String,
    size_bytes: u64,
    sha256: String,
}

fn default_registry_path() -> String {
    "registry.json".to_string()
}

fn build_release(mut args: Args) -> CliResult<()> {
    let spec_file = args.required("--spec-file")?;
    let registry_file = args.required("--registry-file")?;
    let out = args.required("--out")?;
    let signing_key_b64 = args
        .optional("--signing-key-b64")
        .or_else(|| env::var("PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64").ok())
        .ok_or("missing --signing-key-b64 or PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64")?;
    args.finish()?;

    let spec: ReleaseBundleSpec = serde_json::from_slice(&fs::read(&spec_file)?)?;
    validate_release_spec(&spec)?;
    let registry_json = fs::read_to_string(&registry_file)?;
    let public_key_b64 = derive_tee_registry_public_key_b64(signing_key_b64.trim())?;
    let registry = verify_tee_registry_signature(&registry_json, &public_key_b64)?;
    if registry.version != spec.version.trim() {
        return Err("registry version does not match release spec version".into());
    }

    let profile_pairs = registry
        .profiles
        .iter()
        .map(|profile| {
            (
                profile.tee_profile.as_wire_name().to_string(),
                profile.attested_worker_version.clone(),
            )
        })
        .collect::<BTreeSet<_>>();
    let artifacts = spec
        .artifacts
        .iter()
        .map(|artifact| release_artifact(artifact, &profile_pairs))
        .collect::<CliResult<Vec<_>>>()?;

    let signing_payload = ReleaseManifestSigningPayload {
        schema: TEE_RELEASE_BUNDLE_SCHEMA,
        version: spec.version.trim(),
        sequence: spec.sequence,
        git_commit: spec
            .git_commit
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty()),
        issued_at_unix: spec.issued_at_unix,
        expires_at_unix: spec.expires_at_unix,
        signing_key_id: spec.signing_key_id.trim(),
        previous_bundle_sha256: spec.previous_bundle_sha256.as_deref(),
        registry_path: spec.registry_path.trim(),
        artifacts: &artifacts,
    };
    let signing_key = decode_signing_key(signing_key_b64.trim())?;
    let signature_b64 = STANDARD.encode(
        signing_key
            .sign(&serde_json::to_vec(&signing_payload)?)
            .to_bytes(),
    );
    let manifest = ReleaseManifest {
        schema: signing_payload.schema,
        version: signing_payload.version,
        sequence: signing_payload.sequence,
        git_commit: signing_payload.git_commit,
        issued_at_unix: signing_payload.issued_at_unix,
        expires_at_unix: signing_payload.expires_at_unix,
        signing_key_id: signing_payload.signing_key_id,
        previous_bundle_sha256: signing_payload.previous_bundle_sha256,
        registry_path: signing_payload.registry_path,
        artifacts: signing_payload.artifacts,
        signature_b64,
    };

    let output_path = Path::new(&out);
    if let Some(parent) = output_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let temporary_path = output_path.with_extension("zip.part");
    if let Err(error) = write_release_zip(
        &temporary_path,
        &serde_json::to_vec_pretty(&manifest)?,
        spec.registry_path.trim(),
        registry_json.as_bytes(),
        &spec.artifacts,
    ) {
        let _ = fs::remove_file(&temporary_path);
        return Err(error);
    }
    fs::rename(&temporary_path, output_path)?;
    println!("{}", output_path.display());
    Ok(())
}

fn validate_release_spec(spec: &ReleaseBundleSpec) -> CliResult<()> {
    if spec.version.trim().is_empty()
        || spec.sequence == 0
        || spec.issued_at_unix == 0
        || spec.signing_key_id.trim().is_empty()
        || spec.artifacts.is_empty()
    {
        return Err("release spec fields are incomplete".into());
    }
    if spec
        .expires_at_unix
        .is_some_and(|value| value <= spec.issued_at_unix)
    {
        return Err("expiresAtUnix must be after issuedAtUnix".into());
    }
    require_safe_bundle_path(&spec.registry_path)?;
    let mut paths = BTreeSet::from(["manifest.json".to_string(), spec.registry_path.clone()]);
    for artifact in &spec.artifacts {
        require_safe_bundle_path(&artifact.path)?;
        if !artifact.path.starts_with("artifacts/") {
            return Err(
                format!("artifact path must be under artifacts/: {}", artifact.path).into(),
            );
        }
        if !paths.insert(artifact.path.clone()) {
            return Err(format!("duplicate package path {}", artifact.path).into());
        }
    }
    if let Some(digest) = spec.previous_bundle_sha256.as_deref()
        && !is_sha256(digest)
    {
        return Err("previousBundleSha256 must be a lowercase SHA-256 digest".into());
    }
    Ok(())
}

fn release_artifact(
    spec: &ReleaseArtifactSpec,
    profile_pairs: &BTreeSet<(String, String)>,
) -> CliResult<ReleaseArtifact> {
    if !spec.source_path.is_file() {
        return Err(format!("artifact does not exist: {}", spec.source_path.display()).into());
    }
    if spec.tee_profile.trim() != TEE_PROFILE_SEV_SNP {
        return Err("production release artifacts require the sev_snp TEE profile".into());
    }
    let profile_pair = (
        spec.tee_profile.trim().to_string(),
        spec.attested_worker_version.trim().to_string(),
    );
    if !profile_pairs.contains(&profile_pair) {
        return Err(format!(
            "artifact {} has no matching signed registry profile",
            spec.path
        )
        .into());
    }
    let bytes = fs::read(&spec.source_path)?;
    Ok(ReleaseArtifact {
        path: spec.path.clone(),
        platform: required_text("platform", &spec.platform)?,
        architecture: required_text("architecture", &spec.architecture)?,
        format: required_text("format", &spec.format)?,
        tee_profile: profile_pair.0,
        attested_worker_version: profile_pair.1,
        size_bytes: bytes.len() as u64,
        sha256: lower_hex(&sha256(&bytes)),
    })
}

fn write_release_zip(
    path: &Path,
    manifest_json: &[u8],
    registry_path: &str,
    registry_json: &[u8],
    artifact_specs: &[ReleaseArtifactSpec],
) -> CliResult<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("manifest.json", options)?;
    zip.write_all(manifest_json)?;
    zip.start_file(registry_path, options)?;
    zip.write_all(registry_json)?;
    for artifact in artifact_specs {
        zip.start_file(&artifact.path, options)?;
        let mut source = File::open(&artifact.source_path)?;
        std::io::copy(&mut source, &mut zip)?;
    }
    zip.finish()?;
    Ok(())
}

fn decode_signing_key(value: &str) -> CliResult<SigningKey> {
    let bytes = STANDARD.decode(value)?;
    let seed: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| "TEE signing key must be a 32 byte Ed25519 seed")?;
    Ok(SigningKey::from_bytes(&seed))
}

fn require_safe_bundle_path(value: &str) -> CliResult<()> {
    let path = Path::new(value);
    if value.trim() != value
        || value.is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
        || value.contains('\\')
    {
        return Err(format!("unsafe package path: {value}").into());
    }
    Ok(())
}

fn required_text(name: &str, value: &str) -> CliResult<String> {
    let value = value.trim();
    if value.is_empty() {
        Err(format!("{name} must not be blank").into())
    } else {
        Ok(value.to_string())
    }
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .chars()
            .all(|ch| ch.is_ascii_digit() || ('a'..='f').contains(&ch))
}

fn verify_attestation(mut args: Args) -> CliResult<()> {
    let registry_file = args.required("--registry-file")?;
    let document_file = args.required("--attestation-document-file")?;
    let tee_profile = TeeProfile::from_wire_name(&args.required("--tee-profile")?)?;
    let attested_worker_version = args.required("--attested-worker-version")?;
    let nonce_b64 = args.required("--nonce-b64")?;
    let max_age_seconds = args.required("--max-age-seconds")?.parse::<u64>()?;
    args.finish()?;

    let registry: TeeRegistry = serde_json::from_slice(&fs::read(registry_file)?)?;
    let document: AttestationDocument = serde_json::from_slice(&fs::read(document_file)?)?;
    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    validate_attestation_document(
        &document,
        &AttestationVerificationPolicy {
            attested_worker_tee_profile: tee_profile,
            attested_worker_version: &attested_worker_version,
            registry: &registry,
            nonce_b64: &nonce_b64,
            max_age_seconds,
            now_unix,
        },
    )?;
    println!("verified");
    Ok(())
}

fn inspect_snp_evidence(mut args: Args) -> CliResult<()> {
    let evidence_source = EvidenceSource::from_args(&mut args)?;
    let out = args.optional("--out");
    args.finish()?;

    let evidence = evidence_source.read()?;
    let claims = verified_sev_snp_claims_from_evidence(&evidence)?;
    write_json(out.as_deref(), &claims)
}

fn snp_registry(mut args: Args) -> CliResult<()> {
    let evidence_source = EvidenceSource::from_args(&mut args)?;
    let attested_worker_version = args.required("--attested-worker-version")?;
    let registry_version = args.required("--registry-version")?;
    let signing_key_b64 = args
        .optional("--signing-key-b64")
        .or_else(|| env::var("PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64").ok())
        .ok_or("missing --signing-key-b64 or PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64")?;
    let out = args.required("--out")?;
    let expected_vmpl = args
        .optional("--expected-vmpl")
        .unwrap_or_else(|| "0".to_string());
    let manifest_file = args.optional("--manifest-file");
    let git_commit = args
        .optional("--git-commit")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    args.finish()?;

    let evidence = evidence_source.read()?;
    let claims = verified_sev_snp_claims_from_evidence(&evidence)?;
    let claim_map = claim_map(&claims);

    require_claim(&claim_map, "snp.policy.debug", "false")?;
    require_claim(&claim_map, "snp.policy.migration_agent", "false")?;
    require_claim(&claim_map, "snp.vmpl", &expected_vmpl)?;

    if let Some(path) = manifest_file.as_deref() {
        let manifest_hash = lower_hex(&sha256(&fs::read(path)?));
        require_claim(&claim_map, "snp.host_data", &manifest_hash)?;
    }

    let registry = TeeRegistry {
        schema: REGISTRY_SCHEMA.to_string(),
        version: registry_version,
        profiles: vec![TeeProfilePolicy {
            tee_profile: TeeProfile::SevSnp,
            evidence_format: EvidenceFormat::AmdSevSnpReport,
            attested_worker_version,
            git_commit,
            claims: stable_snp_claim_policies(&claim_map, manifest_file.is_some())?,
        }],
        signature_b64: String::new(),
    };
    let signed = sign_tee_registry(registry, signing_key_b64.trim())?;
    write_json(Some(&out), &signed)
}

fn sign_registry(mut args: Args) -> CliResult<()> {
    let registry_file = args.required("--registry-file")?;
    let signing_key_b64 = args
        .optional("--signing-key-b64")
        .or_else(|| env::var("PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64").ok())
        .ok_or("missing --signing-key-b64 or PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64")?;
    let out = args.required("--out")?;
    args.finish()?;

    let registry: TeeRegistry = serde_json::from_slice(&fs::read(registry_file)?)?;
    let signed = sign_tee_registry(registry, signing_key_b64.trim())?;
    write_json(Some(&out), &signed)
}

fn stable_snp_claim_policies(
    claims: &BTreeMap<String, String>,
    require_host_data: bool,
) -> CliResult<Vec<TeeClaimPolicy>> {
    let mut policies = Vec::new();
    push_claim(&mut policies, claims, "snp.measurement")?;
    push_claim(&mut policies, claims, "snp.policy")?;
    push_claim(&mut policies, claims, "snp.policy.debug")?;
    push_claim(&mut policies, claims, "snp.policy.migration_agent")?;
    push_claim(&mut policies, claims, "snp.vmpl")?;
    if require_host_data || non_zero_hex_claim(claims, "snp.host_data") {
        push_claim(&mut policies, claims, "snp.host_data")?;
    }
    Ok(policies)
}

fn push_claim(
    policies: &mut Vec<TeeClaimPolicy>,
    claims: &BTreeMap<String, String>,
    name: &str,
) -> CliResult<()> {
    let value = claims
        .get(name)
        .ok_or_else(|| format!("SEV-SNP evidence is missing stable claim {name}"))?;
    policies.push(TeeClaimPolicy {
        name: name.to_string(),
        value: value.clone(),
    });
    Ok(())
}

fn require_claim(claims: &BTreeMap<String, String>, name: &str, expected: &str) -> CliResult<()> {
    let actual = claims
        .get(name)
        .ok_or_else(|| format!("SEV-SNP evidence is missing required claim {name}"))?;
    if actual != expected {
        return Err(format!("SEV-SNP claim {name} is {actual}, expected {expected}").into());
    }
    Ok(())
}

fn claim_map(claims: &[TeeClaim]) -> BTreeMap<String, String> {
    claims
        .iter()
        .map(|claim| (claim.name.clone(), claim.value.clone()))
        .collect()
}

fn non_zero_hex_claim(claims: &BTreeMap<String, String>, name: &str) -> bool {
    claims
        .get(name)
        .map(|value| value.chars().any(|ch| ch != '0'))
        .unwrap_or(false)
}

fn lower_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

fn write_json<T: serde::Serialize>(out: Option<&str>, value: &T) -> CliResult<()> {
    let json = serde_json::to_string_pretty(value)?;
    if let Some(path) = out {
        fs::write(path, format!("{json}\n"))?;
    } else {
        println!("{json}");
    }
    Ok(())
}

fn print_usage() {
    eprintln!(
        r#"usage:
  primerouter-tee-registry inspect-snp-evidence --evidence-file <evidence.json> [--out <claims.json>]
  primerouter-tee-registry inspect-snp-evidence --attestation-document-file <attestation.json> [--out <claims.json>]
  primerouter-tee-registry snp-registry (--evidence-file <evidence.json> | --attestation-document-file <attestation.json>) --attested-worker-version <version> --registry-version <version> --out <registry.json> [--manifest-file <manifest.json>] [--expected-vmpl 0] [--signing-key-b64 <base64>]
  primerouter-tee-registry sign-registry --registry-file <unsigned-registry.json> --out <signed-registry.json> [--signing-key-b64 <base64>]
  primerouter-tee-registry build-release --spec-file <release-spec.json> --registry-file <signed-registry.json> --out <tee-release.zip> [--signing-key-b64 <base64>]
  primerouter-tee-registry verify-attestation --registry-file <registry.json> --attestation-document-file <attestation.json> --tee-profile <sev_snp> --attested-worker-version <version> --nonce-b64 <base64> --max-age-seconds <seconds>

env:
  PRIMEROUTER_TEE_REGISTRY_SIGNING_KEY_B64 may provide the signing key for commands that sign.

notes:
  snp-registry emits schema {schema}, tee profile {tee_profile}, and evidence format {evidence_format}.
  It selects stable SNP claims only; runtime fields such as snp.report_data and snp.report_id are never written into registry policy.
"#,
        schema = TEE_REGISTRY_SCHEMA,
        tee_profile = TEE_PROFILE_SEV_SNP,
        evidence_format = EVIDENCE_FORMAT_AMD_SEV_SNP_REPORT
    );
}

struct Args {
    values: Vec<String>,
}

impl Args {
    fn new(values: Vec<String>) -> Self {
        Self { values }
    }

    fn required(&mut self, name: &str) -> CliResult<String> {
        self.optional(name)
            .ok_or_else(|| format!("missing required argument {name}").into())
    }

    fn optional(&mut self, name: &str) -> Option<String> {
        let index = self.values.iter().position(|value| value == name)?;
        self.values.remove(index);
        if index >= self.values.len() {
            return Some(String::new());
        }
        Some(self.values.remove(index))
    }

    fn finish(self) -> CliResult<()> {
        if self.values.is_empty() {
            Ok(())
        } else {
            Err(format!("unexpected arguments: {}", self.values.join(" ")).into())
        }
    }
}

enum EvidenceSource {
    EvidenceFile(String),
    AttestationDocumentFile(String),
}

impl EvidenceSource {
    fn from_args(args: &mut Args) -> CliResult<Self> {
        let evidence_file = args.optional("--evidence-file");
        let document_file = args.optional("--attestation-document-file");
        match (evidence_file, document_file) {
            (Some(path), None) => Ok(Self::EvidenceFile(path)),
            (None, Some(path)) => Ok(Self::AttestationDocumentFile(path)),
            (None, None) => Err("missing --evidence-file or --attestation-document-file".into()),
            (Some(_), Some(_)) => {
                Err("use only one of --evidence-file or --attestation-document-file".into())
            }
        }
    }

    fn read(&self) -> CliResult<Vec<u8>> {
        match self {
            Self::EvidenceFile(path) => Ok(fs::read(path)?),
            Self::AttestationDocumentFile(path) => {
                let document: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
                let evidence_b64 = document
                    .get("evidenceB64")
                    .and_then(serde_json::Value::as_str)
                    .ok_or("attestation document is missing evidenceB64")?;
                Ok(STANDARD.decode(evidence_b64.trim())?)
            }
        }
    }
}
