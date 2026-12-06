//! HMAC-SHA256 signed records for server-side authority (`docs/architecture.md` §5.6).
//!
//! A validation server signs the records it hands to clients or to other servers: the
//! [`SessionAnchor`] a client starts an offline segment from, the [`ValidationReceipt`] it
//! issues after replaying an uploaded segment, and the [`CatalogSignature`] that binds a
//! published artifact catalog. Clients cannot verify or forge them (HMAC keys never leave the
//! server side); they only carry the bytes back.
//!
//! Signed record (`WGQH`) layout, little-endian:
//!
//! ```text
//! magic "WGQH" | spec_version u16 | kind u8 | key_id (u32 len + UTF-8) | body (u32 len + bytes) | mac [32]
//! mac = HMAC-SHA256(secret, "WGQ-SIG\x01" || every byte before mac)
//! ```

use std::collections::BTreeMap;
use std::fmt;

use hmac::{Hmac, Mac};
use sha2::Sha256;
use thiserror::Error;

use crate::envelopes::CommandEnvelope;
use crate::hasher::DeterministicBinaryWriter;
use crate::primitives::Sha256Digest;
use crate::wire_codec::{DeterministicBinaryReader, SPEC_VERSION, WireCodec, WireFormatError};

type HmacSha256 = Hmac<Sha256>;

const WGQH_MAGIC: &[u8; 4] = b"WGQH";
const WGQU_MAGIC: &[u8; 4] = b"WGQU";
const SIGNATURE_DOMAIN_PREFIX: &[u8] = b"WGQ-SIG\x01";
pub const MAC_LENGTH: usize = 32;
pub const MIN_HMAC_SECRET_LENGTH: usize = 32;
pub const MAX_KEY_ID_LENGTH: usize = 64;
const MAX_RECORD_BODY_BYTES: usize = 1024 * 1024;
const MAX_STRING_BYTES: usize = 64 * 1024;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SignatureError {
    #[error("Malformed signed record: {0}")]
    Malformed(String),
    #[error("Signed record uses unknown key id '{0}'.")]
    UnknownKey(String),
    #[error("Signed record MAC does not match its contents.")]
    BadMac,
    #[error("Expected a {expected:?} record, found {found:?}.")]
    WrongKind {
        expected: SignedRecordKind,
        found: SignedRecordKind,
    },
}

impl From<WireFormatError> for SignatureError {
    fn from(e: WireFormatError) -> Self {
        SignatureError::Malformed(e.0)
    }
}

/// What a signed record carries; part of the signed bytes, so a MAC cannot be replayed on
/// another kind of record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SignedRecordKind {
    SessionAnchor = 1,
    ValidationReceipt = 2,
    CatalogSignature = 3,
}

impl SignedRecordKind {
    pub fn from_byte(b: u8) -> Result<Self, String> {
        match b {
            1 => Ok(Self::SessionAnchor),
            2 => Ok(Self::ValidationReceipt),
            3 => Ok(Self::CatalogSignature),
            _ => Err(format!("Unknown SignedRecordKind {b}.")),
        }
    }
}

/// A named HMAC-SHA256 secret. The key id travels in every signed record so verifiers can
/// rotate keys without invalidating records signed with an older one.
#[derive(Clone)]
pub struct HmacKey {
    key_id: String,
    secret: Vec<u8>,
}

impl HmacKey {
    pub fn new(key_id: impl Into<String>, secret: impl Into<Vec<u8>>) -> Result<Self, String> {
        let key_id = key_id.into();
        let secret = secret.into();
        if key_id.is_empty() || key_id.len() > MAX_KEY_ID_LENGTH {
            return Err(format!(
                "HMAC key id must be 1..={MAX_KEY_ID_LENGTH} bytes."
            ));
        }
        if secret.len() < MIN_HMAC_SECRET_LENGTH {
            return Err(format!(
                "HMAC secret '{key_id}' must be at least {MIN_HMAC_SECRET_LENGTH} bytes, got {}.",
                secret.len()
            ));
        }
        Ok(Self { key_id, secret })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    fn mac(&self, signed_bytes: &[u8]) -> HmacSha256 {
        let mut mac =
            HmacSha256::new_from_slice(&self.secret).expect("HMAC accepts any key length");
        mac.update(SIGNATURE_DOMAIN_PREFIX);
        mac.update(signed_bytes);
        mac
    }
}

impl fmt::Debug for HmacKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HmacKey")
            .field("key_id", &self.key_id)
            .field("secret", &"<redacted>")
            .finish()
    }
}

/// The server's keys: one active key signs, every key still in the ring verifies.
#[derive(Clone, Debug)]
pub struct HmacKeyRing {
    active_key_id: String,
    keys: BTreeMap<String, HmacKey>,
}

/// A record whose MAC was verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedRecord {
    pub kind: SignedRecordKind,
    pub key_id: String,
    pub body: Vec<u8>,
}

impl HmacKeyRing {
    pub fn new(active: HmacKey) -> Self {
        let mut keys = BTreeMap::new();
        let active_key_id = active.key_id.clone();
        keys.insert(active_key_id.clone(), active);
        Self {
            active_key_id,
            keys,
        }
    }

    pub fn active_key_id(&self) -> &str {
        &self.active_key_id
    }

    /// Adds a key that verifies records but does not sign new ones (for example the previous key
    /// during a rotation).
    pub fn add_verification_key(&mut self, key: HmacKey) {
        self.keys.insert(key.key_id.clone(), key);
    }

    /// Makes `key` the signing key; the previous one keeps verifying until retired.
    pub fn rotate_to(&mut self, key: HmacKey) {
        self.active_key_id = key.key_id.clone();
        self.keys.insert(key.key_id.clone(), key);
    }

    /// Stops accepting records signed with `key_id`. The active key cannot be retired.
    pub fn retire(&mut self, key_id: &str) -> bool {
        key_id != self.active_key_id && self.keys.remove(key_id).is_some()
    }

    pub fn sign(&self, kind: SignedRecordKind, body: &[u8]) -> Vec<u8> {
        let key = &self.keys[&self.active_key_id];
        let mut w = DeterministicBinaryWriter::with_capacity(body.len() + 128);
        w.write_raw_bytes(WGQH_MAGIC);
        w.write_u16(SPEC_VERSION);
        w.write_u8(kind as u8);
        w.write_str(&key.key_id);
        w.write_length_prefixed_bytes(body);
        let tag = key.mac(w.as_slice()).finalize().into_bytes();
        w.write_raw_bytes(&tag);
        w.into_vec()
    }

    pub fn verify(&self, record: &[u8]) -> Result<VerifiedRecord, SignatureError> {
        if record.len() < MAC_LENGTH {
            return Err(SignatureError::Malformed(
                "record is shorter than its MAC".into(),
            ));
        }
        let (signed, tag) = record.split_at(record.len() - MAC_LENGTH);
        let mut r = DeterministicBinaryReader::new(signed);
        if r.read_raw_bytes(4)? != WGQH_MAGIC {
            return Err(SignatureError::Malformed("missing WGQH magic".into()));
        }
        let version = r.read_u16()?;
        if version != SPEC_VERSION {
            return Err(SignatureError::Malformed(format!(
                "unsupported WGQH version {version}"
            )));
        }
        let kind = SignedRecordKind::from_byte(r.read_u8()?).map_err(SignatureError::Malformed)?;
        let key_id = r.read_string(MAX_KEY_ID_LENGTH)?;
        let body = r.read_length_prefixed_bytes(MAX_RECORD_BODY_BYTES)?;
        if r.remaining() != 0 {
            return Err(SignatureError::Malformed(
                "trailing bytes before the MAC".into(),
            ));
        }
        let key = self
            .keys
            .get(&key_id)
            .ok_or_else(|| SignatureError::UnknownKey(key_id.clone()))?;
        key.mac(signed)
            .verify_slice(tag)
            .map_err(|_| SignatureError::BadMac)?;
        Ok(VerifiedRecord { kind, key_id, body })
    }

    fn verify_kind(
        &self,
        record: &[u8],
        expected: SignedRecordKind,
    ) -> Result<Vec<u8>, SignatureError> {
        let verified = self.verify(record)?;
        if verified.kind != expected {
            return Err(SignatureError::WrongKind {
                expected,
                found: verified.kind,
            });
        }
        Ok(verified.body)
    }

    pub fn sign_anchor(&self, anchor: &SessionAnchor) -> Vec<u8> {
        self.sign(SignedRecordKind::SessionAnchor, &anchor.encode_body())
    }

    pub fn verify_anchor(&self, record: &[u8]) -> Result<SessionAnchor, SignatureError> {
        SessionAnchor::decode_body(&self.verify_kind(record, SignedRecordKind::SessionAnchor)?)
    }

    pub fn sign_receipt(&self, receipt: &ValidationReceipt) -> Vec<u8> {
        self.sign(SignedRecordKind::ValidationReceipt, &receipt.encode_body())
    }

    pub fn verify_receipt(&self, record: &[u8]) -> Result<ValidationReceipt, SignatureError> {
        ValidationReceipt::decode_body(
            &self.verify_kind(record, SignedRecordKind::ValidationReceipt)?,
        )
    }

    pub fn sign_catalog(&self, catalog: &CatalogSignature) -> Vec<u8> {
        self.sign(SignedRecordKind::CatalogSignature, &catalog.encode_body())
    }

    pub fn verify_catalog(&self, record: &[u8]) -> Result<CatalogSignature, SignatureError> {
        CatalogSignature::decode_body(
            &self.verify_kind(record, SignedRecordKind::CatalogSignature)?,
        )
    }
}

/// Digest that names a signed record (MAC included), used to chain receipts to anchors.
pub fn signed_record_digest(record: &[u8]) -> Sha256Digest {
    Sha256Digest::compute(record)
}

fn finish<T>(r: &DeterministicBinaryReader<'_>, value: T, what: &str) -> Result<T, SignatureError> {
    if r.remaining() != 0 {
        return Err(SignatureError::Malformed(format!(
            "trailing bytes after {what}"
        )));
    }
    Ok(value)
}

/// The server-attested point a client continues its session from. The genesis anchor has no
/// snapshot: the segment must start with `InitSession`. Later anchors point at a checkpoint the
/// server captured after validating the previous segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionAnchor {
    pub session_id: String,
    /// Sequence of the first command the next segment must carry.
    pub next_sequence: u64,
    /// Logical tick at the anchor; uploaded commands may not go back before it.
    pub anchor_tick: u64,
    /// Guest state digest at the anchor (`None` at genesis).
    pub state_digest: Option<Sha256Digest>,
    /// Rolling transcript digest covering every command before `next_sequence`.
    pub transcript_digest: Sha256Digest,
    /// Server-stored checkpoint (`QueueSequencer::capture_snapshot`) to resume from (`None` at genesis).
    pub snapshot_digest: Option<Sha256Digest>,
    /// Authenticated principal; every domain command must carry it as `actor_id` when set.
    pub principal: Option<String>,
    pub issued_at_unix_ms: u64,
    pub expires_at_unix_ms: Option<u64>,
}

impl SessionAnchor {
    pub fn genesis(
        session_id: impl Into<String>,
        principal: Option<String>,
        issued_at_unix_ms: u64,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            next_sequence: 0,
            anchor_tick: 0,
            state_digest: None,
            transcript_digest: Sha256Digest::ZERO,
            snapshot_digest: None,
            principal,
            issued_at_unix_ms,
            expires_at_unix_ms: None,
        }
    }

    pub fn is_genesis(&self) -> bool {
        self.snapshot_digest.is_none()
    }

    pub fn encode_body(&self) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(192);
        w.write_str(&self.session_id);
        w.write_u64(self.next_sequence);
        w.write_u64(self.anchor_tick);
        w.write_optional_digest(self.state_digest);
        w.write_digest(self.transcript_digest);
        w.write_optional_digest(self.snapshot_digest);
        w.write_optional_str(self.principal.as_deref());
        w.write_u64(self.issued_at_unix_ms);
        w.write_optional_u64(self.expires_at_unix_ms);
        w.into_vec()
    }

    pub fn decode_body(body: &[u8]) -> Result<Self, SignatureError> {
        let mut r = DeterministicBinaryReader::new(body);
        let anchor = Self {
            session_id: r.read_string(MAX_STRING_BYTES)?,
            next_sequence: r.read_u64()?,
            anchor_tick: r.read_u64()?,
            state_digest: r.read_optional_digest()?,
            transcript_digest: r.read_digest()?,
            snapshot_digest: r.read_optional_digest()?,
            principal: r.read_optional_string()?,
            issued_at_unix_ms: r.read_u64()?,
            expires_at_unix_ms: r.read_optional_u64()?,
        };
        finish(&r, anchor, "SessionAnchor")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ValidationVerdict {
    Accepted = 1,
    Rejected = 2,
}

/// The server's signed verdict on one uploaded segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationReceipt {
    pub session_id: String,
    /// `signed_record_digest` of the anchor the segment was validated against.
    pub anchor_digest: Sha256Digest,
    pub first_sequence: u64,
    /// Next expected sequence after the segment (`first_sequence` + command count when accepted).
    pub end_sequence: u64,
    pub final_tick: u64,
    pub verdict: ValidationVerdict,
    /// Empty when accepted.
    pub rejection_code: String,
    pub rejection_message: String,
    pub final_state_digest: Option<Sha256Digest>,
    pub final_transcript_digest: Sha256Digest,
    /// `signed_record_digest` of the anchor issued for the next segment (accepted only).
    pub next_anchor_digest: Option<Sha256Digest>,
    pub issued_at_unix_ms: u64,
}

impl ValidationReceipt {
    pub fn is_accepted(&self) -> bool {
        self.verdict == ValidationVerdict::Accepted
    }

    pub fn encode_body(&self) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(256);
        w.write_str(&self.session_id);
        w.write_digest(self.anchor_digest);
        w.write_u64(self.first_sequence);
        w.write_u64(self.end_sequence);
        w.write_u64(self.final_tick);
        w.write_u8(self.verdict as u8);
        w.write_str(&self.rejection_code);
        w.write_str(&self.rejection_message);
        w.write_optional_digest(self.final_state_digest);
        w.write_digest(self.final_transcript_digest);
        w.write_optional_digest(self.next_anchor_digest);
        w.write_u64(self.issued_at_unix_ms);
        w.into_vec()
    }

    pub fn decode_body(body: &[u8]) -> Result<Self, SignatureError> {
        let mut r = DeterministicBinaryReader::new(body);
        let receipt = Self {
            session_id: r.read_string(MAX_STRING_BYTES)?,
            anchor_digest: r.read_digest()?,
            first_sequence: r.read_u64()?,
            end_sequence: r.read_u64()?,
            final_tick: r.read_u64()?,
            verdict: match r.read_u8()? {
                1 => ValidationVerdict::Accepted,
                2 => ValidationVerdict::Rejected,
                v => return Err(SignatureError::Malformed(format!("unknown verdict {v}"))),
            },
            rejection_code: r.read_string(MAX_STRING_BYTES)?,
            rejection_message: r.read_string(MAX_STRING_BYTES)?,
            final_state_digest: r.read_optional_digest()?,
            final_transcript_digest: r.read_digest()?,
            next_anchor_digest: r.read_optional_digest()?,
            issued_at_unix_ms: r.read_u64()?,
        };
        finish(&r, receipt, "ValidationReceipt")
    }
}

/// Binds the exact bytes of a published `catalog.json`. The manifest lists the SHA-256 of every
/// artifact, so a valid signature covers the logic components and data packs too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSignature {
    pub game_id: String,
    pub manifest_digest: Sha256Digest,
    pub issued_at_unix_ms: u64,
}

impl CatalogSignature {
    pub fn for_manifest(
        game_id: impl Into<String>,
        manifest_bytes: &[u8],
        issued_at_unix_ms: u64,
    ) -> Self {
        Self {
            game_id: game_id.into(),
            manifest_digest: Sha256Digest::compute(manifest_bytes),
            issued_at_unix_ms,
        }
    }

    pub fn encode_body(&self) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(96);
        w.write_str(&self.game_id);
        w.write_digest(self.manifest_digest);
        w.write_u64(self.issued_at_unix_ms);
        w.into_vec()
    }

    pub fn decode_body(body: &[u8]) -> Result<Self, SignatureError> {
        let mut r = DeterministicBinaryReader::new(body);
        let sig = Self {
            game_id: r.read_string(MAX_STRING_BYTES)?,
            manifest_digest: r.read_digest()?,
            issued_at_unix_ms: r.read_u64()?,
        };
        finish(&r, sig, "CatalogSignature")
    }
}

/// What a client uploads on reconnect (`WGQU`): the signed anchor it started from, the commands
/// it ran since, and the state and transcript digests it claims they produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentUpload {
    pub anchor_record: Vec<u8>,
    pub claimed_state_digest: Sha256Digest,
    pub claimed_transcript_digest: Sha256Digest,
    pub commands: Vec<CommandEnvelope>,
}

impl SegmentUpload {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(1024);
        w.write_raw_bytes(WGQU_MAGIC);
        w.write_u16(SPEC_VERSION);
        w.write_length_prefixed_bytes(&self.anchor_record);
        w.write_digest(self.claimed_state_digest);
        w.write_digest(self.claimed_transcript_digest);
        w.write_length_prefixed_bytes(&WireCodec::encode_command_queue(&self.commands, None));
        w.into_vec()
    }

    pub fn decode(data: &[u8], max_arena_nodes: u32) -> Result<Self, WireFormatError> {
        let mut r = DeterministicBinaryReader::new(data);
        if r.read_raw_bytes(4)? != WGQU_MAGIC {
            return Err(WireFormatError("Missing WGQU magic.".into()));
        }
        let version = r.read_u16()?;
        if version != SPEC_VERSION {
            return Err(WireFormatError(format!(
                "Unsupported WGQU version {version}."
            )));
        }
        let anchor_record = r.read_length_prefixed_bytes(MAX_RECORD_BODY_BYTES)?;
        let claimed_state_digest = r.read_digest()?;
        let claimed_transcript_digest = r.read_digest()?;
        let queue = r.read_length_prefixed_bytes(256 * 1024 * 1024)?;
        if r.remaining() != 0 {
            return Err(WireFormatError("Trailing bytes after WGQU upload.".into()));
        }
        let decoded = WireCodec::decode_command_queue(&queue, max_arena_nodes)?;
        if !decoded.bundled_artifacts.is_empty() {
            return Err(WireFormatError(
                "WGQU uploads may not bundle artifacts.".into(),
            ));
        }
        Ok(Self {
            anchor_record,
            claimed_state_digest,
            claimed_transcript_digest,
            commands: decoded.commands,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, fill: u8) -> HmacKey {
        HmacKey::new(id, vec![fill; 32]).unwrap()
    }

    fn sample_anchor() -> SessionAnchor {
        SessionAnchor {
            session_id: "session-1".into(),
            next_sequence: 12,
            anchor_tick: 3600,
            state_digest: Some(Sha256Digest::compute(b"state")),
            transcript_digest: Sha256Digest::compute(b"transcript"),
            snapshot_digest: Some(Sha256Digest::compute(b"snapshot")),
            principal: Some("farmer".into()),
            issued_at_unix_ms: 1_700_000_000_000,
            expires_at_unix_ms: Some(1_700_086_400_000),
        }
    }

    /// Cross-runtime vector: `WasmGameQueue.Protocol.Tests` asserts the same bytes.
    #[test]
    fn anchor_record_matches_cross_runtime_vector() {
        let ring = HmacKeyRing::new(key("k1", 0x42));
        let record = ring.sign_anchor(&sample_anchor());
        assert_eq!(
            signed_record_digest(&record).to_hex(),
            include_str!("../tests/vectors/signed_anchor.sha256").trim()
        );
        let hex: String = record.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            include_str!("../tests/vectors/signed_anchor.hex").trim()
        );
    }

    #[test]
    fn records_round_trip_and_reject_tampering() {
        let ring = HmacKeyRing::new(key("k1", 1));
        let mut record = ring.sign_anchor(&sample_anchor());
        assert_eq!(ring.verify_anchor(&record).unwrap(), sample_anchor());

        let n = record.len();
        record[n - 40] ^= 1;
        assert_eq!(ring.verify_anchor(&record), Err(SignatureError::BadMac));
    }

    #[test]
    fn kind_and_key_are_enforced() {
        let ring = HmacKeyRing::new(key("k1", 1));
        let catalog = ring.sign_catalog(&CatalogSignature::for_manifest("game", b"{}", 5));
        assert!(matches!(
            ring.verify_anchor(&catalog),
            Err(SignatureError::WrongKind { .. })
        ));

        let other = HmacKeyRing::new(key("k2", 2));
        assert_eq!(
            other.verify_anchor(&ring.sign_anchor(&sample_anchor())),
            Err(SignatureError::UnknownKey("k1".into()))
        );
        let same_id_other_secret = HmacKeyRing::new(key("k1", 2));
        assert_eq!(
            same_id_other_secret.verify_anchor(&ring.sign_anchor(&sample_anchor())),
            Err(SignatureError::BadMac)
        );
    }

    #[test]
    fn rotation_keeps_old_records_valid_until_retired() {
        let mut ring = HmacKeyRing::new(key("k1", 1));
        let old = ring.sign_anchor(&sample_anchor());
        ring.rotate_to(key("k2", 2));
        let new = ring.sign_anchor(&sample_anchor());
        assert_eq!(ring.verify(&new).unwrap().key_id, "k2");
        assert!(ring.verify_anchor(&old).is_ok());
        assert!(!ring.retire("k2"));
        assert!(ring.retire("k1"));
        assert_eq!(
            ring.verify_anchor(&old),
            Err(SignatureError::UnknownKey("k1".into()))
        );
    }

    #[test]
    fn short_secrets_are_rejected() {
        assert!(HmacKey::new("k", vec![0; 31]).is_err());
        assert!(HmacKey::new("", vec![0; 32]).is_err());
    }

    #[test]
    fn receipt_and_upload_round_trip() {
        let ring = HmacKeyRing::new(key("k1", 1));
        let receipt = ValidationReceipt {
            session_id: "s".into(),
            anchor_digest: Sha256Digest::compute(b"a"),
            first_sequence: 0,
            end_sequence: 9,
            final_tick: 60,
            verdict: ValidationVerdict::Rejected,
            rejection_code: "StateMismatch".into(),
            rejection_message: "differs".into(),
            final_state_digest: None,
            final_transcript_digest: Sha256Digest::compute(b"t"),
            next_anchor_digest: None,
            issued_at_unix_ms: 7,
        };
        assert_eq!(
            ring.verify_receipt(&ring.sign_receipt(&receipt)).unwrap(),
            receipt
        );

        let upload = SegmentUpload {
            anchor_record: ring.sign_anchor(&sample_anchor()),
            claimed_state_digest: Sha256Digest::compute(b"x"),
            claimed_transcript_digest: Sha256Digest::compute(b"y"),
            commands: vec![CommandEnvelope {
                sequence: 12,
                logical_tick: 3601,
                command: crate::envelopes::QueueCommandPayload::AdvanceClock,
            }],
        };
        assert_eq!(
            SegmentUpload::decode(&upload.encode(), 1024).unwrap(),
            upload
        );
    }
}
