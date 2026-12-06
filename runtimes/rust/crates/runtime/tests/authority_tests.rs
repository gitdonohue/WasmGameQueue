//! Server-side authority end to end on the TermFarm artifacts: signed anchors, segment
//! validation across checkpoints, tamper detection and signed catalogs.

use std::path::PathBuf;
use wasm_game_queue_protocol::{
    CommandEnvelope, ExecutionProfile, HmacKey, HmacKeyRing, QueueCommandPayload, SegmentUpload,
    StructuredValue, ValidationVerdict, ValueTree, signed_record_digest,
};
use wasm_game_queue_runtime::{
    ArtifactCatalog, CatalogError, ClockEnvelope, ContentAddressedArtifactStore, QueueSequencer,
    QueueSequencerOptions, ValidationAuthority, ValidationPolicy, WasmtimeComponentSandboxFactory,
};

type Sequencer = QueueSequencer<ContentAddressedArtifactStore, WasmtimeComponentSandboxFactory>;

const SESSION: &str = "authority-e2e";
const T0: u64 = 1_800_000_000_000;

fn artifacts_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../examples/termfarm/artifacts")
}

fn catalog() -> ArtifactCatalog {
    ArtifactCatalog::load_from_directory(artifacts_dir()).unwrap()
}

fn options() -> QueueSequencerOptions {
    QueueSequencerOptions {
        emit_state_hash_every_command: true,
        atomic_upgrade_rollback: true,
    }
}

fn sequencer(catalog: &ArtifactCatalog) -> Sequencer {
    QueueSequencer::new(
        catalog.create_artifact_store(true, true),
        WasmtimeComponentSandboxFactory::new(),
        options(),
    )
}

fn keys() -> HmacKeyRing {
    HmacKeyRing::new(HmacKey::new("server-2026", vec![7u8; 32]).unwrap())
}

fn authority(policy: ValidationPolicy) -> ValidationAuthority {
    ValidationAuthority::new(keys(), policy)
}

fn domain(kind: &str, payload: StructuredValue) -> QueueCommandPayload {
    QueueCommandPayload::DomainCommand {
        actor_id: Some("farmer".into()),
        command_kind: kind.into(),
        payload,
    }
}

/// A client playing offline: records what it runs so it can upload segments.
struct Client {
    seq: Sequencer,
    commands: Vec<CommandEnvelope>,
}

impl Client {
    fn run(&mut self, tick: u64, command: QueueCommandPayload) {
        let env = CommandEnvelope {
            sequence: self.seq.expected_sequence(),
            logical_tick: tick,
            command,
        };
        self.seq.process_command(&env);
        self.commands.push(env);
    }

    fn upload(&mut self, anchor_record: &[u8], from: usize) -> SegmentUpload {
        SegmentUpload {
            anchor_record: anchor_record.to_vec(),
            claimed_state_digest: self.seq.current_state_digest().unwrap(),
            claimed_transcript_digest: self.seq.rolling_transcript_digest(),
            commands: self.commands[from..].to_vec(),
        }
    }
}

fn genesis_client(catalog: &ArtifactCatalog) -> Client {
    let mut client = Client {
        seq: sequencer(catalog),
        commands: Vec::new(),
    };
    client.run(
        0,
        QueueCommandPayload::InitSession {
            session_id: SESSION.into(),
            initial_seed: 7,
            profile: ExecutionProfile::default(),
            params: StructuredValue::empty(),
        },
    );
    client.run(0, QueueCommandPayload::LoadLogic { logic_digest: catalog.logic.digest });
    for cmd in catalog.create_bootstrap_static_data_commands() {
        client.run(0, cmd);
    }
    client.run(0, domain("farm.inspect", StructuredValue::empty()));
    client
}

fn buy_and_plant(client: &mut Client, tick: u64) {
    client.run(
        tick,
        domain(
            "market.buy",
            ValueTree::map(vec![("amount", ValueTree::u32(1)), ("seed_id", ValueTree::str("wheat"))]).build(),
        ),
    );
    client.run(tick, domain("farm.plant", ValueTree::map(vec![("seed_id", ValueTree::str("wheat"))]).build()));
}

#[test]
fn segments_chain_through_signed_anchors_and_checkpoints() {
    let catalog = catalog();
    let auth = authority(ValidationPolicy::default());
    let (genesis, _) = auth.issue_genesis_anchor(SESSION, Some("farmer"), T0);

    // Segment 1 starts at genesis.
    let mut client = genesis_client(&catalog);
    buy_and_plant(&mut client, 10);
    client.run(400, QueueCommandPayload::AdvanceClock);
    let first = auth.validate_segment(sequencer(&catalog), &client.upload(&genesis, 0), None, T0 + 1_000);
    assert!(first.is_accepted(), "{:?}", first.receipt);
    let receipt = auth.keys().verify_receipt(&first.receipt_record).unwrap();
    assert_eq!(receipt.anchor_digest, signed_record_digest(&genesis));
    let next_anchor_record = first.next_anchor_record.unwrap();
    assert_eq!(receipt.next_anchor_digest, Some(signed_record_digest(&next_anchor_record)));
    let checkpoint = first.next_snapshot.unwrap();

    // Segment 2 continues the same client run; the server resumes from its checkpoint.
    let from = client.commands.len();
    client.run(500, domain("farm.harvest", StructuredValue::empty()));
    client.run(500, domain("inventory.sell", StructuredValue::empty()));
    client.run(20_000, QueueCommandPayload::AdvanceClock);
    let upload = client.upload(&next_anchor_record, from);
    let wire = SegmentUpload::decode(&upload.encode(), 65_536).unwrap();
    let second = auth.validate_segment(sequencer(&catalog), &wire, Some(&checkpoint), T0 + 2_000);
    assert!(second.is_accepted(), "{:?}", second.receipt);
    assert_eq!(second.receipt.first_sequence, from as u64);
    assert_eq!(second.receipt.final_transcript_digest, client.seq.rolling_transcript_digest());

    // The same anchor without its checkpoint cannot be validated.
    let missing = auth.validate_segment(sequencer(&catalog), &wire, None, T0 + 2_000);
    assert_eq!(missing.receipt.rejection_code, "AnchorSnapshotMissing");
}

fn rejection(auth: &ValidationAuthority, upload: &SegmentUpload, now: u64) -> String {
    let result = auth.validate_segment(sequencer(&catalog()), upload, None, now);
    assert_eq!(result.receipt.verdict, ValidationVerdict::Rejected);
    assert!(result.next_anchor_record.is_none());
    auth.keys().verify_receipt(&result.receipt_record).unwrap();
    result.receipt.rejection_code
}

#[test]
fn tampered_or_unauthorized_segments_are_rejected() {
    let catalog = catalog();
    let auth = authority(ValidationPolicy {
        clock: Some(ClockEnvelope {
            ticks_per_second: 1,
            skew_tolerance_ticks: 60,
        }),
        ..ValidationPolicy::default()
    });
    let (genesis, _) = auth.issue_genesis_anchor(SESSION, Some("farmer"), T0);
    let mut client = genesis_client(&catalog);
    buy_and_plant(&mut client, 10);
    let honest = client.upload(&genesis, 0);
    let now = T0 + 3_600_000;
    assert!(auth.validate_segment(sequencer(&catalog), &honest, None, now).is_accepted());

    let mut forged = honest.clone();
    forged.claimed_state_digest = forged.claimed_transcript_digest;
    assert_eq!(rejection(&auth, &forged, now), "StateMismatch");

    let mut edited = honest.clone();
    if let QueueCommandPayload::DomainCommand { payload, .. } = &mut edited.commands[5].command {
        *payload = ValueTree::map(vec![("amount", ValueTree::u32(2)), ("seed_id", ValueTree::str("wheat"))]).build();
    }
    assert_eq!(rejection(&auth, &edited, now), "TranscriptMismatch");

    let mut self_signed = honest.clone();
    let rogue = HmacKeyRing::new(HmacKey::new("server-2026", vec![8u8; 32]).unwrap());
    self_signed.anchor_record = rogue.issue_like(&genesis, &auth);
    assert_eq!(rejection(&auth, &self_signed, now), "InvalidAnchorSignature");

    let mut impersonated = honest.clone();
    if let QueueCommandPayload::DomainCommand { actor_id, .. } = &mut impersonated.commands[4].command {
        *actor_id = Some("someone-else".into());
    }
    assert_eq!(rejection(&auth, &impersonated, now), "ActorMismatch");

    let mut gap = honest.clone();
    gap.commands.remove(3);
    assert_eq!(rejection(&auth, &gap, now), "SequenceGap");

    // 10 ticks of play claimed 5 seconds after the anchor was issued, with 0 skew allowed.
    let strict = authority(ValidationPolicy {
        clock: Some(ClockEnvelope {
            ticks_per_second: 1,
            skew_tolerance_ticks: 0,
        }),
        ..ValidationPolicy::default()
    });
    let (strict_genesis, _) = strict.issue_genesis_anchor(SESSION, Some("farmer"), T0);
    let mut fast = honest.clone();
    fast.anchor_record = strict_genesis;
    assert_eq!(rejection(&strict, &fast, T0 + 5_000), "ClockAheadOfWallTime");

    let expired = authority(ValidationPolicy {
        anchor_ttl_ms: Some(1_000),
        ..ValidationPolicy::default()
    });
    let (short_lived, _) = expired.issue_genesis_anchor(SESSION, Some("farmer"), T0);
    let mut late = honest;
    late.anchor_record = short_lived;
    assert_eq!(rejection(&expired, &late, T0 + 2_000), "AnchorExpired");
}

trait IssueLike {
    fn issue_like(&self, record: &[u8], auth: &ValidationAuthority) -> Vec<u8>;
}

impl IssueLike for HmacKeyRing {
    /// Re-signs a genuine anchor's contents with this (wrong) key.
    fn issue_like(&self, record: &[u8], auth: &ValidationAuthority) -> Vec<u8> {
        self.sign_anchor(&auth.keys().verify_anchor(record).unwrap())
    }
}

#[test]
fn signed_catalogs_load_only_with_a_matching_signature() {
    let dir = artifacts_dir();
    let manifest = std::fs::read(dir.join("catalog.json")).unwrap();
    let ring = keys();
    let signature = ArtifactCatalog::sign_manifest(&ring, &manifest, T0).unwrap();

    let load = |manifest: Vec<u8>, signature: Vec<u8>, ring: &HmacKeyRing| {
        ArtifactCatalog::load_signed(
            |path| match path {
                "catalog.json" => Ok(manifest.clone()),
                "catalog.json.sig" => Ok(signature.clone()),
                other => Ok(std::fs::read(dir.join(other))?),
            },
            "catalog.json",
            65_536,
            ring,
        )
    };

    assert_eq!(load(manifest.clone(), signature.clone(), &ring).unwrap().game_id, "termfarm");

    let mut tampered = manifest.clone();
    tampered.extend_from_slice(b"\n");
    assert!(matches!(load(tampered, signature.clone(), &ring), Err(CatalogError::InvalidData(_))));

    let other = HmacKeyRing::new(HmacKey::new("other", vec![9u8; 32]).unwrap());
    assert!(matches!(load(manifest, signature, &other), Err(CatalogError::Signature(_))));
}
