use std::path::PathBuf;
use wasm_game_queue_protocol::{
    CanonicalHasher, CommandEnvelope, DataLoadMode, ExecutionProfile, OutcomeStatus,
    QueueCommandPayload, ResponsePayload, ScalarValue, SemVer, Sha256Digest, StructuredValue,
    ValueTree, WireCodec, CANONICAL_QUIET_NAN_F64_BITS,
};
use wasm_game_queue_runtime::{
    ArtifactCatalog, ArtifactStore, QueueSequencer, QueueSequencerOptions, SequencerState,
    WasmDeterministicValidator, WasmtimeComponentSandboxFactory,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn validator_rejects_wasi_core_and_component_host_imports() {
    let wasi_core = wat::parse_str(
        r#"(module (import "wasi_snapshot_preview1" "random_get" (func (param i32 i32) (result i32))))"#,
    )
    .unwrap();
    let err = WasmDeterministicValidator::validate(&wasi_core).unwrap_err();
    assert_eq!(err.code, "ForbiddenWasiImport");

    let comp_import = wat::parse_str(r#"(component (import "wasi:random" (func)))"#).unwrap();
    let comp_err = WasmDeterministicValidator::validate(&comp_import).unwrap_err();
    assert_eq!(comp_err.code, "ForbiddenHostImport");
}

#[test]
fn cranelift_nan_canonicalization_normalizes_runtime_nans() {
    let cfg = WasmtimeComponentSandboxFactory::create_deterministic_config(&ExecutionProfile::default());
    let engine = wasmtime::Engine::new(&cfg).unwrap();
    let module = wasmtime::Module::new(
        &engine,
        r#"
        (module
          (func (export "div_zero_bits") (param $z f64) (result i64)
            (i64.reinterpret_f64 (f64.div (local.get $z) (local.get $z))))
          (func (export "sqrt_neg_bits") (param $neg f64) (result i64)
            (i64.reinterpret_f64 (f64.sqrt (local.get $neg))))
        )
        "#,
    )
    .unwrap();

    let mut store = wasmtime::Store::new(&engine, ());
    store.set_fuel(100_000).unwrap();
    let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
    let div_zero = instance
        .get_typed_func::<f64, i64>(&mut store, "div_zero_bits")
        .unwrap();
    let sqrt_neg = instance
        .get_typed_func::<f64, i64>(&mut store, "sqrt_neg_bits")
        .unwrap();

    assert_eq!(
        div_zero.call(&mut store, 0.0).unwrap() as u64,
        CANONICAL_QUIET_NAN_F64_BITS
    );
    assert_eq!(
        sqrt_neg.call(&mut store, -1.0).unwrap() as u64,
        CANONICAL_QUIET_NAN_F64_BITS
    );
}

#[test]
fn rust_runtime_executes_termfarm_wasm_and_catalog_end_to_end() {
    let artifacts_dir = repo_root().join("examples").join("termfarm").join("artifacts");
    let catalog = ArtifactCatalog::load_from_directory(&artifacts_dir).unwrap();

    assert_eq!(catalog.game_id, "termfarm");
    assert_eq!(
        catalog.namespaces(),
        vec!["termfarm.crops".to_string(), "termfarm.economy".to_string()]
    );
    assert_eq!(catalog.static_data_packs("termfarm.crops").len(), 2);
    assert_eq!(catalog.static_data_packs("termfarm.economy").len(), 1);

    let store = catalog.create_artifact_store(true, true);
    let mut seq = QueueSequencer::new(
        store,
        WasmtimeComponentSandboxFactory::new(),
        QueueSequencerOptions {
            emit_state_hash_every_command: true,
            atomic_upgrade_rollback: true,
        },
    );

    let mut commands = vec![
        CommandEnvelope {
            sequence: 0,
            logical_tick: 0,
            command: QueueCommandPayload::InitSession {
                session_id: "rust-rt-e2e".to_string(),
                initial_seed: 20261129,
                profile: ExecutionProfile::default(),
                params: StructuredValue::empty(),
            },
        },
        CommandEnvelope {
            sequence: 1,
            logical_tick: 0,
            command: QueueCommandPayload::LoadLogic {
                logic_digest: catalog.logic.digest,
            },
        },
    ];

    for (idx, cmd) in catalog
        .create_bootstrap_static_data_commands()
        .into_iter()
        .enumerate()
    {
        commands.push(CommandEnvelope {
            sequence: 2 + idx as u64,
            logical_tick: 0,
            command: cmd,
        });
    }

    let inspect_seq = commands.len() as u64;
    commands.push(CommandEnvelope {
        sequence: inspect_seq,
        logical_tick: 0,
        command: QueueCommandPayload::DomainCommand {
            actor_id: Some("farmer".to_string()),
            command_kind: "farm.inspect".to_string(),
            payload: StructuredValue::empty(),
        },
    });

    let responses = seq.process_queue(&commands);
    assert!(responses.iter().all(|r| r.status == OutcomeStatus::Applied));
    assert_eq!(seq.state(), SequencerState::Active);
    assert_eq!(seq.next_event_tick(), Some(14_400));

    // Active namespace lookup API on QueueSequencer
    assert_eq!(
        seq.active_static_data_namespaces(),
        vec!["termfarm.crops".to_string(), "termfarm.economy".to_string()]
    );
    assert_eq!(seq.static_data_packs("termfarm.crops").unwrap().len(), 1);

    let inspect_view = match &responses.last().unwrap().payload {
        ResponsePayload::DomainApplied { response, .. } => response.clone(),
        other => panic!("Expected DomainApplied, got {other:?}"),
    };
    assert_eq!(inspect_view.get_u32(0, "coins"), 150);
    assert_eq!(inspect_view.get_u32(0, "total_plots"), 3);
    assert_eq!(inspect_view.get_u32(0, "crop_catalog_size"), 13);

    // Pick first market listing, buy 2 seeds, plant both, fast-forward to maturity, harvest, sell!
    let listings_idx = inspect_view.get_field(0, "market_listings").unwrap();
    let first_listing = inspect_view.seq_at(listings_idx).unwrap()[0];
    let seed_id = inspect_view.get_str(first_listing, "id").unwrap().to_string();
    let grow_time = inspect_view.get_u64(first_listing, "grow_time");

    let buy_resp = seq.process_command(&CommandEnvelope {
        sequence: seq.expected_sequence(),
        logical_tick: 0,
        command: QueueCommandPayload::DomainCommand {
            actor_id: Some("farmer".into()),
            command_kind: "market.buy".into(),
            payload: ValueTree::map(vec![
                ("amount", ValueTree::u32(2)),
                ("seed_id", ValueTree::str(&seed_id)),
            ])
            .build(),
        },
    });
    assert_eq!(buy_resp.status, OutcomeStatus::Applied);

    for _ in 0..2 {
        let plant_resp = seq.process_command(&CommandEnvelope {
            sequence: seq.expected_sequence(),
            logical_tick: 0,
            command: QueueCommandPayload::DomainCommand {
                actor_id: Some("farmer".into()),
                command_kind: "farm.plant".into(),
                payload: ValueTree::map(vec![("seed_id", ValueTree::str(&seed_id))]).build(),
            },
        });
        assert_eq!(plant_resp.status, OutcomeStatus::Applied);
    }

    assert_eq!(seq.next_event_tick(), Some(grow_time));

    // Sparse jump to exact maturity tick -> fires 1 step_next_event with 2 crop.matured events!
    let adv_resp = seq.process_command(&CommandEnvelope {
        sequence: seq.expected_sequence(),
        logical_tick: grow_time,
        command: QueueCommandPayload::AdvanceClock,
    });
    assert_eq!(adv_resp.status, OutcomeStatus::Applied);
    assert_eq!(adv_resp.scheduled_steps.len(), 1);
    assert_eq!(adv_resp.scheduled_steps[0].events.len(), 2);

    // Harvest + sell + apply Harvest Festival overlay + snapshot
    let harv_resp = seq.process_command(&CommandEnvelope {
        sequence: seq.expected_sequence(),
        logical_tick: grow_time,
        command: QueueCommandPayload::DomainCommand {
            actor_id: Some("farmer".into()),
            command_kind: "farm.harvest".into(),
            payload: StructuredValue::empty(),
        },
    });
    assert_eq!(harv_resp.status, OutcomeStatus::Applied);

    let sell_resp = seq.process_command(&CommandEnvelope {
        sequence: seq.expected_sequence(),
        logical_tick: grow_time,
        command: QueueCommandPayload::DomainCommand {
            actor_id: Some("farmer".into()),
            command_kind: "inventory.sell".into(),
            payload: StructuredValue::empty(),
        },
    });
    assert_eq!(sell_resp.status, OutcomeStatus::Applied);

    let overlay = catalog.find_overlay_by_id("harvest-festival").unwrap();
    let overlay_resp = seq.process_command(&CommandEnvelope {
        sequence: seq.expected_sequence(),
        logical_tick: grow_time,
        command: overlay.to_load_command(),
    });
    assert_eq!(overlay_resp.status, OutcomeStatus::Applied);
    assert_eq!(seq.static_data_packs("termfarm.crops").unwrap().len(), 2);
    assert_eq!(
        seq.try_get_latest_static_data("termfarm.crops").unwrap().mode,
        DataLoadMode::Overlay
    );

    let snap_resp = seq.process_command(&CommandEnvelope {
        sequence: seq.expected_sequence(),
        logical_tick: grow_time,
        command: QueueCommandPayload::CreateSnapshot,
    });
    let snap_digest = match snap_resp.payload {
        ResponsePayload::ControlAck {
            snapshot_digest: Some(d),
            ..
        } => d,
        other => panic!("Expected snapshot digest ack, got {other:?}"),
    };

    // Round-trip encode/decode WGQI, WGQO, and WGQS!
    let encoded_wgqi =
        WireCodec::encode_command_queue(&commands, Some(&catalog.build_bundled_artifacts()));
    let decoded_wgqi = WireCodec::decode_command_queue(&encoded_wgqi, 65_536).unwrap();
    assert_eq!(decoded_wgqi.commands, commands);

    let encoded_wgqo = WireCodec::encode_response_queue(&responses);
    let decoded_wgqo = WireCodec::decode_response_queue(&encoded_wgqo, 65_536).unwrap();
    assert_eq!(decoded_wgqo, responses);

    let snap_env = seq
        .artifact_store()
        .resolve_snapshot(snap_digest)
        .unwrap();
    let encoded_snap = WireCodec::encode_snapshot(&snap_env);
    let decoded_snap = WireCodec::decode_snapshot(&encoded_snap).unwrap();
    assert_eq!(decoded_snap, snap_env);

    // Canonical hash determinism sanity check
    let val = StructuredValue::from_scalar(ScalarValue::f64(f64::NAN));
    assert_eq!(
        CanonicalHasher::hash_structured_value(&val),
        CanonicalHasher::hash_structured_value(&StructuredValue::from_scalar(ScalarValue::F64Val(
            CANONICAL_QUIET_NAN_F64_BITS
        )))
    );
    assert_ne!(Sha256Digest::ZERO, seq.rolling_transcript_digest());
    let _ = SemVer::new(1, 0, 0);
}
