use crate::error::{TrustError, TrustErrorCode, TrustResult};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use openssl::derive::Deriver;
use openssl::pkey::{Id, PKey};
use openssl::rand::rand_bytes;
use openssl::sha::sha256;
use openssl::symm::{Cipher, decrypt_aead, encrypt_aead};
use serde::Serialize;
use serde::de::DeserializeOwned;
use snow::params::NoiseParams;
use snow::{Builder, TransportState};
use zeroize::{Zeroize, Zeroizing};

use crate::protocol::{
    PARTNER_E2EE_NOISE_PATTERN, SealedAttestedWorkerPayload, SealedPartnerClientPayload,
    WireNoisePayload,
};

mod noise_frame;
mod noise_large;

const PROLOGUE_PREFIX: &[u8] = b"primerouter/noise-nk-framed/v1/";
const NOISE_MESSAGE_OVERHEAD: usize = 1024;
const SEALED_ATTESTED_WORKER_PAYLOAD_VERSION: u32 = 1;
const SEALED_ATTESTED_WORKER_PAYLOAD_ALGORITHM: &str = "X25519-ChaCha20Poly1305-SHA256";
const SEALED_ATTESTED_WORKER_NONCE_BYTES: usize = 12;
const SEALED_ATTESTED_WORKER_TAG_BYTES: usize = 16;
const SEALED_ATTESTED_WORKER_KEY_INFO_PREFIX: &[u8] =
    b"primerouter/sealed-attested-worker-payload/v1/";
pub const MAX_NOISE_PLAINTEXT_BYTES: usize = 32 * 1024;

#[derive(Clone)]
pub struct AttestedWorkerNoiseKeypair {
    private: Vec<u8>,
    public: Vec<u8>,
}

impl Zeroize for AttestedWorkerNoiseKeypair {
    fn zeroize(&mut self) {
        self.private.zeroize();
    }
}

impl Drop for AttestedWorkerNoiseKeypair {
    fn drop(&mut self) {
        self.private.zeroize();
    }
}

#[derive(Clone)]
pub struct PartnerClientSyncKeypair {
    inner: AttestedWorkerNoiseKeypair,
}

impl Zeroize for PartnerClientSyncKeypair {
    fn zeroize(&mut self) {
        self.inner.zeroize();
    }
}

pub struct NoiseSession {
    transport: TransportState,
}

pub struct PendingNoiseSession {
    handshake: snow::HandshakeState,
}

impl std::fmt::Debug for AttestedWorkerNoiseKeypair {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AttestedWorkerNoiseKeypair")
            .field("public_key_len", &self.public.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for PartnerClientSyncKeypair {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PartnerClientSyncKeypair")
            .field("public_key_len", &self.inner.public.len())
            .finish_non_exhaustive()
    }
}

impl PartnerClientSyncKeypair {
    pub fn generate() -> TrustResult<Self> {
        AttestedWorkerNoiseKeypair::generate().map(|inner| Self { inner })
    }

    pub fn from_base64_parts(private_key_b64: &str, public_key_b64: &str) -> TrustResult<Self> {
        AttestedWorkerNoiseKeypair::from_base64_parts(private_key_b64, public_key_b64)
            .map(|inner| Self { inner })
    }

    pub fn private_key_b64(&self) -> String {
        self.inner.private_key_b64()
    }

    pub fn public_key_b64(&self) -> String {
        self.inner.public_key_b64()
    }

    pub fn open_refresh_result_json<T>(
        &self,
        operation_id: &str,
        sealed_payload: &SealedPartnerClientPayload,
    ) -> TrustResult<T>
    where
        T: DeserializeOwned,
    {
        self.inner.open_sealed_attested_worker_json(
            &partner_client_sync_context(operation_id),
            &SealedAttestedWorkerPayload {
                version: sealed_payload.version,
                algorithm: sealed_payload.algorithm.clone(),
                ephemeral_public_key_b64: sealed_payload.ephemeral_public_key_b64.clone(),
                nonce_b64: sealed_payload.nonce_b64.clone(),
                ciphertext_b64: sealed_payload.ciphertext_b64.clone(),
                tag_b64: sealed_payload.tag_b64.clone(),
            },
        )
    }
}

impl AttestedWorkerNoiseKeypair {
    pub fn generate() -> TrustResult<Self> {
        let keypair = Builder::new(noise_params()?)
            .generate_keypair()
            .map_err(|error| {
                TrustError::new(
                    TrustErrorCode::WorkerNoiseKeypairGenerationFailed,
                    format!("generate worker Noise keypair: {error}"),
                )
                .with_source(error)
            })?;

        Ok(Self {
            private: keypair.private,
            public: keypair.public,
        })
    }

    pub fn from_base64_parts(private_key_b64: &str, public_key_b64: &str) -> TrustResult<Self> {
        let mut private = decode_b64(
            TrustErrorCode::WorkerNoisePrivateKeyBase64DecodeFailed,
            private_key_b64,
            "decode worker Noise private key",
        )?;
        let public = match decode_b64(
            TrustErrorCode::WorkerNoisePublicKeyBase64DecodeFailed,
            public_key_b64,
            "decode worker Noise public key",
        ) {
            Ok(public) => public,
            Err(error) => {
                private.zeroize();
                return Err(error);
            }
        };
        if private.len() != 32 || public.len() != 32 {
            private.zeroize();
            return Err(TrustError::new(
                TrustErrorCode::WorkerNoiseKeypairLengthInvalid,
                "worker Noise keys must be 32 raw bytes",
            ));
        }

        Ok(Self { private, public })
    }

    pub fn private_key_b64(&self) -> String {
        STANDARD.encode(&self.private)
    }

    pub fn public_key_b64(&self) -> String {
        STANDARD.encode(&self.public)
    }

    pub fn open_session(
        &self,
        request_id: &str,
        noise_handshake_b64: &str,
    ) -> TrustResult<(String, NoiseSession)> {
        let handshake = decode_b64(
            TrustErrorCode::NoiseHandshakeBase64DecodeFailed,
            noise_handshake_b64,
            "decode Noise handshake",
        )?;
        let mut responder = Builder::new(noise_params()?)
            .prologue(&noise_prologue(request_id))
            .local_private_key(&self.private)
            .build_responder()
            .map_err(|error| {
                TrustError::new(
                    TrustErrorCode::NoiseResponderBuildFailed,
                    format!("build Noise NK responder: {error}"),
                )
                .with_source(error)
            })?;
        let plaintext = read_noise_message(&mut responder, &handshake).map_err(|error| {
            TrustError::new(
                TrustErrorCode::NoiseResponderHandshakeReadFailed,
                format!("read Noise NK handshake: {error}"),
            )
            .with_source(error)
        })?;
        if !plaintext.is_empty() {
            return Err(TrustError::new(
                TrustErrorCode::NoiseHandshakePayloadUnexpected,
                "Noise session handshake payload must be empty",
            ));
        }
        let response_handshake_b64 =
            STANDARD.encode(write_noise_message(&mut responder, &[]).map_err(|error| {
                TrustError::new(
                    TrustErrorCode::NoiseResponderHandshakeWriteFailed,
                    format!("write Noise NK response handshake: {error}"),
                )
                .with_source(error)
            })?);
        let transport = responder.into_transport_mode().map_err(|error| {
            TrustError::new(
                TrustErrorCode::NoiseResponderTransportModeFailed,
                format!("enter Noise responder transport mode: {error}"),
            )
            .with_source(error)
        })?;

        Ok((response_handshake_b64, NoiseSession { transport }))
    }

    pub fn open_sealed_attested_worker_json<T>(
        &self,
        context_id: &str,
        sealed_payload: &SealedAttestedWorkerPayload,
    ) -> TrustResult<T>
    where
        T: DeserializeOwned,
    {
        open_sealed_attested_worker_json_with_private_key(
            &self.private,
            &self.public,
            context_id,
            sealed_payload,
        )
    }
}

impl PendingNoiseSession {
    pub fn finish(mut self, response_handshake_b64: &str) -> TrustResult<NoiseSession> {
        let response_handshake = decode_b64(
            TrustErrorCode::NoiseResponseHandshakeBase64DecodeFailed,
            response_handshake_b64,
            "decode Noise response handshake",
        )?;
        let plaintext =
            read_noise_message(&mut self.handshake, &response_handshake).map_err(|error| {
                TrustError::new(
                    TrustErrorCode::NoiseInitiatorResponseHandshakeReadFailed,
                    format!("read Noise NK response handshake: {error}"),
                )
                .with_source(error)
            })?;
        if !plaintext.is_empty() {
            return Err(TrustError::new(
                TrustErrorCode::NoiseHandshakePayloadUnexpected,
                "Noise response handshake payload must be empty",
            ));
        }
        let transport = self.handshake.into_transport_mode().map_err(|error| {
            TrustError::new(
                TrustErrorCode::NoiseInitiatorTransportModeFailed,
                format!("enter Noise initiator transport mode: {error}"),
            )
            .with_source(error)
        })?;

        Ok(NoiseSession { transport })
    }
}

impl NoiseSession {
    pub fn encrypt_attested_worker_bytes(
        &mut self,
        plaintext: &[u8],
    ) -> TrustResult<WireNoisePayload> {
        encrypt_bytes(&mut self.transport, plaintext)
    }

    pub fn decrypt_attested_worker_bytes(
        &mut self,
        payload: &WireNoisePayload,
    ) -> TrustResult<Vec<u8>> {
        decrypt_bytes(&mut self.transport, payload)
    }

    pub fn encrypt_attested_worker_json<T>(&mut self, value: &T) -> TrustResult<WireNoisePayload>
    where
        T: Serialize,
    {
        encrypt_json(&mut self.transport, value)
    }

    /// Keep each authenticated record bounded while preserving a complete realtime message.
    pub fn encrypt_attested_worker_large_json<T>(
        &mut self,
        value: &T,
    ) -> TrustResult<WireNoisePayload>
    where
        T: Serialize,
    {
        noise_large::encrypt(&mut self.transport, &json_plaintext_bytes(value)?)
    }

    /// The same authenticated container for an already encoded complete message.
    pub fn encrypt_attested_worker_large_bytes(
        &mut self,
        bytes: &[u8],
    ) -> TrustResult<WireNoisePayload> {
        noise_large::encrypt(&mut self.transport, bytes)
    }

    pub fn decrypt_attested_worker_json<T>(&mut self, payload: &WireNoisePayload) -> TrustResult<T>
    where
        T: DeserializeOwned,
    {
        decrypt_json(&mut self.transport, payload)
    }
}

pub fn json_plaintext_bytes<T>(value: &T) -> TrustResult<Vec<u8>>
where
    T: Serialize,
{
    serde_json::to_vec(value).map_err(|error| {
        TrustError::new(
            TrustErrorCode::EncryptedJsonSerializationFailed,
            format!("serialize encrypted json: {error}"),
        )
        .with_source(error)
    })
}

pub fn json_plaintext_len<T>(value: &T) -> TrustResult<usize>
where
    T: Serialize,
{
    json_plaintext_bytes(value).map(|bytes| bytes.len())
}

pub fn noise_json_plaintext_bytes<T>(value: &T) -> TrustResult<Vec<u8>>
where
    T: Serialize,
{
    let plaintext = json_plaintext_bytes(value)?;
    ensure_noise_plaintext_size(&plaintext)?;
    Ok(plaintext)
}

pub fn prepare_client_session(
    attested_worker_public_key_b64: &str,
    request_id: &str,
) -> TrustResult<(String, PendingNoiseSession)> {
    prepare_client_handshake(attested_worker_public_key_b64, request_id)
}

pub fn seal_json_to_attested_worker<T>(
    attested_worker_public_key_b64: &str,
    context_id: &str,
    value: &T,
) -> TrustResult<SealedAttestedWorkerPayload>
where
    T: Serialize,
{
    let plaintext = Zeroizing::new(serde_json::to_vec(value).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedWorkerJsonSerializationFailed,
            format!("serialize sealed worker json: {error}"),
        )
        .with_source(error)
    })?);
    seal_bytes_to_attested_worker(attested_worker_public_key_b64, context_id, &plaintext)
}

pub fn seal_refresh_result_to_partner_client<T>(
    partner_client_public_key_b64: &str,
    operation_id: &str,
    value: &T,
) -> TrustResult<SealedPartnerClientPayload>
where
    T: Serialize,
{
    let sealed = seal_json_to_attested_worker(
        partner_client_public_key_b64,
        &partner_client_sync_context(operation_id),
        value,
    )?;
    Ok(SealedPartnerClientPayload {
        version: sealed.version,
        algorithm: sealed.algorithm,
        ephemeral_public_key_b64: sealed.ephemeral_public_key_b64,
        nonce_b64: sealed.nonce_b64,
        ciphertext_b64: sealed.ciphertext_b64,
        tag_b64: sealed.tag_b64,
    })
}

fn partner_client_sync_context(operation_id: &str) -> String {
    format!("partner-client-credential-sync/{operation_id}")
}

fn noise_params() -> TrustResult<NoiseParams> {
    PARTNER_E2EE_NOISE_PATTERN.parse().map_err(|error| {
        TrustError::new(
            TrustErrorCode::NoisePatternInvalid,
            format!("parse Noise pattern {PARTNER_E2EE_NOISE_PATTERN}: {error}"),
        )
        .with_source(error)
    })
}

fn noise_prologue(request_id: &str) -> Vec<u8> {
    let mut prologue = Vec::with_capacity(PROLOGUE_PREFIX.len() + request_id.len());
    prologue.extend_from_slice(PROLOGUE_PREFIX);
    prologue.extend_from_slice(request_id.as_bytes());
    prologue
}

fn prepare_client_handshake(
    attested_worker_public_key_b64: &str,
    request_id: &str,
) -> TrustResult<(String, PendingNoiseSession)> {
    let attested_worker_public_key = decode_b64(
        TrustErrorCode::WorkerNoisePublicKeyBase64DecodeFailed,
        attested_worker_public_key_b64,
        "decode worker Noise public key",
    )?;
    if attested_worker_public_key.len() != 32 {
        return Err(TrustError::new(
            TrustErrorCode::WorkerNoisePublicKeyLengthInvalid,
            "worker Noise public key must be 32 raw bytes",
        ));
    }
    let mut initiator = Builder::new(noise_params()?)
        .prologue(&noise_prologue(request_id))
        .remote_public_key(&attested_worker_public_key)
        .build_initiator()
        .map_err(|error| {
            TrustError::new(
                TrustErrorCode::NoiseInitiatorBuildFailed,
                format!("build Noise NK initiator: {error}"),
            )
            .with_source(error)
        })?;
    let noise_handshake_b64 = STANDARD.encode(write_noise_message(&mut initiator, &[])?);

    Ok((
        noise_handshake_b64,
        PendingNoiseSession {
            handshake: initiator,
        },
    ))
}

fn seal_bytes_to_attested_worker(
    attested_worker_public_key_b64: &str,
    context_id: &str,
    plaintext: &[u8],
) -> TrustResult<SealedAttestedWorkerPayload> {
    let attested_worker_public_key = decode_b64(
        TrustErrorCode::SealedWorkerPublicKeyBase64DecodeFailed,
        attested_worker_public_key_b64,
        "decode worker sealed-box public key",
    )?;
    ensure_x25519_key_len(
        TrustErrorCode::SealedWorkerPublicKeyLengthInvalid,
        &attested_worker_public_key,
        "worker sealed-box public key",
    )?;
    let recipient_public_key =
        PKey::public_key_from_raw_bytes(&attested_worker_public_key, Id::X25519).map_err(
            |error| {
                TrustError::new(
                    TrustErrorCode::SealedRecipientPublicKeyParseFailed,
                    format!("parse worker sealed-box public key: {error}"),
                )
                .with_source(error)
            },
        )?;
    let ephemeral_key = PKey::generate_x25519().map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedEphemeralKeyGenerationFailed,
            format!("generate sealed-box ephemeral key: {error}"),
        )
        .with_source(error)
    })?;
    let ephemeral_public_key = ephemeral_key.raw_public_key().map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedEphemeralPublicKeyExportFailed,
            format!("export sealed-box ephemeral public key: {error}"),
        )
        .with_source(error)
    })?;
    let mut deriver = Deriver::new(&ephemeral_key).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedKeyAgreementInitializationFailed,
            format!("initialize sealed-box key agreement: {error}"),
        )
        .with_source(error)
    })?;
    deriver.set_peer(&recipient_public_key).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedRecipientPublicKeySetFailed,
            format!("set sealed-box recipient public key: {error}"),
        )
        .with_source(error)
    })?;
    let shared_secret = Zeroizing::new(deriver.derive_to_vec().map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedSharedSecretDerivationFailed,
            format!("derive sealed-box shared secret: {error}"),
        )
        .with_source(error)
    })?);
    let aad = sealed_attested_worker_aad(
        context_id,
        &attested_worker_public_key,
        &ephemeral_public_key,
    );
    let key = sealed_attested_worker_key(
        &shared_secret,
        context_id,
        &attested_worker_public_key,
        &ephemeral_public_key,
    );
    let mut nonce = [0_u8; SEALED_ATTESTED_WORKER_NONCE_BYTES];
    rand_bytes(&mut nonce).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedNonceGenerationFailed,
            format!("generate sealed-box nonce: {error}"),
        )
        .with_source(error)
    })?;
    let mut tag = [0_u8; SEALED_ATTESTED_WORKER_TAG_BYTES];
    let ciphertext = encrypt_aead(
        Cipher::chacha20_poly1305(),
        &*key,
        Some(&nonce),
        &aad,
        plaintext,
        &mut tag,
    )
    .map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedPayloadEncryptionFailed,
            format!("encrypt sealed worker payload: {error}"),
        )
        .with_source(error)
    })?;

    Ok(SealedAttestedWorkerPayload {
        version: SEALED_ATTESTED_WORKER_PAYLOAD_VERSION,
        algorithm: SEALED_ATTESTED_WORKER_PAYLOAD_ALGORITHM.to_string(),
        ephemeral_public_key_b64: STANDARD.encode(ephemeral_public_key),
        nonce_b64: STANDARD.encode(nonce),
        ciphertext_b64: STANDARD.encode(ciphertext),
        tag_b64: STANDARD.encode(tag),
    })
}

fn open_sealed_attested_worker_json_with_private_key<T>(
    private_key: &[u8],
    public_key: &[u8],
    context_id: &str,
    sealed_payload: &SealedAttestedWorkerPayload,
) -> TrustResult<T>
where
    T: DeserializeOwned,
{
    let plaintext = Zeroizing::new(open_sealed_attested_worker_bytes(
        private_key,
        public_key,
        context_id,
        sealed_payload,
    )?);
    serde_json::from_slice(&plaintext).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedWorkerJsonInvalid,
            format!("deserialize sealed worker json: {error}"),
        )
        .with_source(error)
    })
}

fn open_sealed_attested_worker_bytes(
    private_key: &[u8],
    public_key: &[u8],
    context_id: &str,
    sealed_payload: &SealedAttestedWorkerPayload,
) -> TrustResult<Vec<u8>> {
    if sealed_payload.version != SEALED_ATTESTED_WORKER_PAYLOAD_VERSION {
        return Err(TrustError::new(
            TrustErrorCode::SealedPayloadVersionUnsupported,
            format!(
                "unsupported sealed worker payload version {}",
                sealed_payload.version
            ),
        ));
    }
    if sealed_payload.algorithm != SEALED_ATTESTED_WORKER_PAYLOAD_ALGORITHM {
        return Err(TrustError::new(
            TrustErrorCode::SealedPayloadAlgorithmUnsupported,
            format!(
                "unsupported sealed worker payload algorithm {}",
                sealed_payload.algorithm
            ),
        ));
    }
    ensure_x25519_key_len(
        TrustErrorCode::SealedWorkerPrivateKeyLengthInvalid,
        private_key,
        "worker sealed-box private key",
    )?;
    ensure_x25519_key_len(
        TrustErrorCode::SealedWorkerPublicKeyLengthInvalid,
        public_key,
        "worker sealed-box public key",
    )?;
    let ephemeral_public_key = decode_b64(
        TrustErrorCode::SealedEphemeralPublicKeyBase64DecodeFailed,
        &sealed_payload.ephemeral_public_key_b64,
        "decode sealed-box ephemeral public key",
    )?;
    ensure_x25519_key_len(
        TrustErrorCode::SealedEphemeralPublicKeyLengthInvalid,
        &ephemeral_public_key,
        "sealed-box ephemeral public key",
    )?;
    let nonce = decode_b64(
        TrustErrorCode::SealedNonceBase64DecodeFailed,
        &sealed_payload.nonce_b64,
        "decode sealed-box nonce",
    )?;
    if nonce.len() != SEALED_ATTESTED_WORKER_NONCE_BYTES {
        return Err(TrustError::new(
            TrustErrorCode::SealedNonceLengthInvalid,
            format!("sealed-box nonce must be {SEALED_ATTESTED_WORKER_NONCE_BYTES} raw bytes"),
        ));
    }
    let ciphertext = decode_b64(
        TrustErrorCode::SealedCiphertextBase64DecodeFailed,
        &sealed_payload.ciphertext_b64,
        "decode sealed-box ciphertext",
    )?;
    let tag = decode_b64(
        TrustErrorCode::SealedTagBase64DecodeFailed,
        &sealed_payload.tag_b64,
        "decode sealed-box tag",
    )?;
    if tag.len() != SEALED_ATTESTED_WORKER_TAG_BYTES {
        return Err(TrustError::new(
            TrustErrorCode::SealedTagLengthInvalid,
            format!("sealed-box tag must be {SEALED_ATTESTED_WORKER_TAG_BYTES} raw bytes"),
        ));
    }
    let recipient_private_key =
        PKey::private_key_from_raw_bytes(private_key, Id::X25519).map_err(|error| {
            TrustError::new(
                TrustErrorCode::SealedWorkerPrivateKeyParseFailed,
                format!("parse worker sealed-box private key: {error}"),
            )
            .with_source(error)
        })?;
    let sender_public_key = PKey::public_key_from_raw_bytes(&ephemeral_public_key, Id::X25519)
        .map_err(|error| {
            TrustError::new(
                TrustErrorCode::SealedEphemeralPublicKeyParseFailed,
                format!("parse sealed-box ephemeral public key: {error}"),
            )
            .with_source(error)
        })?;
    let mut deriver = Deriver::new(&recipient_private_key).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedOpenerInitializationFailed,
            format!("initialize sealed-box opener: {error}"),
        )
        .with_source(error)
    })?;
    deriver.set_peer(&sender_public_key).map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedSenderPublicKeySetFailed,
            format!("set sealed-box sender public key: {error}"),
        )
        .with_source(error)
    })?;
    let shared_secret = Zeroizing::new(deriver.derive_to_vec().map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedOpenSharedSecretDerivationFailed,
            format!("derive sealed-box shared secret: {error}"),
        )
        .with_source(error)
    })?);
    let aad = sealed_attested_worker_aad(context_id, public_key, &ephemeral_public_key);
    let key = sealed_attested_worker_key(
        &shared_secret,
        context_id,
        public_key,
        &ephemeral_public_key,
    );
    decrypt_aead(
        Cipher::chacha20_poly1305(),
        &*key,
        Some(&nonce),
        &aad,
        &ciphertext,
        &tag,
    )
    .map_err(|error| {
        TrustError::new(
            TrustErrorCode::SealedPayloadDecryptionFailed,
            format!("decrypt sealed worker payload: {error}"),
        )
        .with_source(error)
    })
}

fn sealed_attested_worker_key(
    shared_secret: &[u8],
    context_id: &str,
    attested_worker_public_key: &[u8],
    ephemeral_public_key: &[u8],
) -> Zeroizing<[u8; 32]> {
    let mut material = Zeroizing::new(Vec::with_capacity(
        shared_secret.len()
            + SEALED_ATTESTED_WORKER_KEY_INFO_PREFIX.len()
            + context_id.len()
            + attested_worker_public_key.len()
            + ephemeral_public_key.len(),
    ));
    material.extend_from_slice(SEALED_ATTESTED_WORKER_KEY_INFO_PREFIX);
    material.extend_from_slice(context_id.as_bytes());
    material.extend_from_slice(shared_secret);
    material.extend_from_slice(attested_worker_public_key);
    material.extend_from_slice(ephemeral_public_key);
    Zeroizing::new(sha256(&material))
}

fn sealed_attested_worker_aad(
    context_id: &str,
    attested_worker_public_key: &[u8],
    ephemeral_public_key: &[u8],
) -> Vec<u8> {
    let mut aad = Vec::with_capacity(
        SEALED_ATTESTED_WORKER_KEY_INFO_PREFIX.len()
            + context_id.len()
            + attested_worker_public_key.len()
            + ephemeral_public_key.len(),
    );
    aad.extend_from_slice(SEALED_ATTESTED_WORKER_KEY_INFO_PREFIX);
    aad.extend_from_slice(context_id.as_bytes());
    aad.extend_from_slice(attested_worker_public_key);
    aad.extend_from_slice(ephemeral_public_key);
    aad
}

fn ensure_x25519_key_len(code: TrustErrorCode, value: &[u8], field_name: &str) -> TrustResult<()> {
    if value.len() != 32 {
        return Err(TrustError::new(
            code,
            format!("{field_name} must be 32 raw bytes"),
        ));
    }
    Ok(())
}

fn write_noise_message(state: &mut impl NoiseWrite, plaintext: &[u8]) -> TrustResult<Vec<u8>> {
    if plaintext.len() > noise_frame::MAX_ENCODED_BYTES {
        return Err(TrustError::new(
            TrustErrorCode::NoisePlaintextTooLarge,
            "encoded Noise frame exceeds its maximum length",
        ));
    }
    let mut out = vec![0_u8; plaintext.len() + NOISE_MESSAGE_OVERHEAD];
    let len = state
        .write_noise_message(plaintext, &mut out)
        .map_err(|error| {
            TrustError::new(
                TrustErrorCode::NoiseMessageWriteFailed,
                format!("write Noise message: {error}"),
            )
            .with_source(error)
        })?;
    out.truncate(len);

    Ok(out)
}

pub fn ensure_noise_plaintext_size(plaintext: &[u8]) -> TrustResult<()> {
    if plaintext.len() > MAX_NOISE_PLAINTEXT_BYTES {
        return Err(TrustError::new(
            TrustErrorCode::NoisePlaintextTooLarge,
            format!(
                "Noise plaintext too large: {} > {} bytes",
                plaintext.len(),
                MAX_NOISE_PLAINTEXT_BYTES
            ),
        ));
    }
    Ok(())
}

fn read_noise_message(state: &mut impl NoiseRead, ciphertext: &[u8]) -> TrustResult<Vec<u8>> {
    if ciphertext.len() > noise_frame::MAX_ENCODED_BYTES + 16 {
        return Err(TrustError::new(
            TrustErrorCode::NoiseFrameInvalid,
            "encrypted Noise frame exceeds its maximum length",
        ));
    }
    let mut out = vec![0_u8; ciphertext.len() + NOISE_MESSAGE_OVERHEAD];
    let len = state
        .read_noise_message(ciphertext, &mut out)
        .map_err(|error| {
            TrustError::new(
                TrustErrorCode::NoiseMessageReadFailed,
                format!("read Noise message: {error}"),
            )
            .with_source(error)
        })?;
    out.truncate(len);

    Ok(out)
}

trait NoiseWrite {
    fn write_noise_message(
        &mut self,
        plaintext: &[u8],
        out: &mut [u8],
    ) -> std::result::Result<usize, snow::Error>;
}

trait NoiseRead {
    fn read_noise_message(
        &mut self,
        ciphertext: &[u8],
        out: &mut [u8],
    ) -> std::result::Result<usize, snow::Error>;
}

impl NoiseWrite for snow::HandshakeState {
    fn write_noise_message(
        &mut self,
        plaintext: &[u8],
        out: &mut [u8],
    ) -> std::result::Result<usize, snow::Error> {
        self.write_message(plaintext, out)
    }
}

impl NoiseRead for snow::HandshakeState {
    fn read_noise_message(
        &mut self,
        ciphertext: &[u8],
        out: &mut [u8],
    ) -> std::result::Result<usize, snow::Error> {
        self.read_message(ciphertext, out)
    }
}

impl NoiseWrite for TransportState {
    fn write_noise_message(
        &mut self,
        plaintext: &[u8],
        out: &mut [u8],
    ) -> std::result::Result<usize, snow::Error> {
        self.write_message(plaintext, out)
    }
}

impl NoiseRead for TransportState {
    fn read_noise_message(
        &mut self,
        ciphertext: &[u8],
        out: &mut [u8],
    ) -> std::result::Result<usize, snow::Error> {
        self.read_message(ciphertext, out)
    }
}

fn decode_b64(code: TrustErrorCode, value: &str, context: &'static str) -> TrustResult<Vec<u8>> {
    STANDARD
        .decode(value)
        .map_err(|error| TrustError::new(code, format!("{context}: {error}")).with_source(error))
}

fn encrypt_json<T>(transport: &mut TransportState, value: &T) -> TrustResult<WireNoisePayload>
where
    T: Serialize,
{
    let plaintext = noise_json_plaintext_bytes(value)?;
    encrypt_bytes(transport, &plaintext)
}

fn decrypt_json<T>(transport: &mut TransportState, payload: &WireNoisePayload) -> TrustResult<T>
where
    T: DeserializeOwned,
{
    let plaintext = decrypt_bytes(transport, payload)?;

    serde_json::from_slice(&plaintext).map_err(|error| {
        TrustError::new(
            TrustErrorCode::EncryptedJsonInvalid,
            format!("deserialize encrypted json: {error}"),
        )
        .with_source(error)
    })
}

fn encrypt_bytes(
    transport: &mut TransportState,
    plaintext: &[u8],
) -> TrustResult<WireNoisePayload> {
    let encoded = noise_frame::encode(plaintext)?;
    let message = write_noise_message(transport, &encoded)?;

    Ok(WireNoisePayload { message })
}

fn decrypt_bytes(
    transport: &mut TransportState,
    payload: &WireNoisePayload,
) -> TrustResult<Vec<u8>> {
    if payload.message.len() > noise_frame::MAX_ENCODED_BYTES + 16 {
        return noise_large::decrypt(transport, &payload.message);
    }
    let encoded = read_noise_message(transport, &payload.message)?;
    noise_frame::decode(&encoded)
}
