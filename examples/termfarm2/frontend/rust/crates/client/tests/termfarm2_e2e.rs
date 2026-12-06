use termfarm2_client::{SessionController, TermFarm2Catalog};
use termfarm2_client::runtime::SequencerState;

fn controller() -> SessionController {
    let catalog = TermFarm2Catalog::load_default().expect("termfarm2 artifacts (run gamelogic/build.ps1)");
    SessionController::new(catalog)
}

#[test]
fn rust_runtime_executes_csharp_termfarm2_component_end_to_end() {
    let mut session = controller();
    assert_eq!(session.catalog().inner.game_id, "termfarm2");

    session.start_new_session(20261129, "termfarm2-e2e");
    assert_eq!(session.sequencer_state(), SequencerState::Active);

    let info = session.component_info().expect("component descriptor");
    assert_eq!(info.game_id, "termfarm2");

    let farm = session.current_farm.clone();
    assert_eq!(farm.coins, 150);
    assert_eq!(farm.total_plots, 3);
    assert_eq!(farm.crop_catalog_size, 13);
    assert_eq!(farm.market_listings.len(), 3);
    assert_eq!(session.next_event_tick(), Some(14_400));

    let seed = farm.market_listings[0].clone();
    let (ok, msg) = session.buy_seed(&seed.id, 2);
    assert!(ok, "{msg}");
    assert!(session.plant_seed(&seed.id, None).0);
    assert!(session.plant_seed(&seed.id, None).0);
    assert_eq!(session.next_event_tick(), Some(seed.grow_time));

    // Rejections leave state untouched and are reported as rule rejections.
    let (ok, msg) = session.harvest(None);
    assert!(!ok);
    assert!(msg.contains("NothingToHarvest"), "{msg}");

    let (receipt, notes) = session.fast_forward(seed.grow_time);
    assert_eq!(receipt.scheduled_steps.len(), 1);
    assert_eq!(notes.len(), 2);
    assert_eq!(session.current_farm.ready_to_harvest, 2);

    assert!(session.harvest(None).0);
    let (ok, msg) = session.sell_crops(None, 0);
    assert!(ok, "{msg}");
    assert!(session.current_farm.total_crops == 0);

    let (ok, _) = session.apply_live_ops_overlay("harvest-festival");
    assert!(ok);
    assert!(session.is_overlay_active("harvest-festival"));

    session.create_checkpoint_snapshot().expect("snapshot");

    // Server replay reproduces transcript + state hashes bit-for-bit.
    let report = session.validate_session_on_authoritative_server().unwrap();
    assert!(report.is_valid, "{}", report.summary);
}

#[test]
fn portable_archive_round_trips_and_replays_identically() {
    let mut session = controller();
    session.start_new_session(7, "termfarm2-archive");
    session.fast_forward(14_400 * 3);
    let before_state = session.recorded_responses().last().unwrap().post_state_digest;
    let before_farm = session.current_farm.clone();

    let archive = session.export_portable_replay_archive();

    let mut restored = controller();
    restored.load_portable_replay_archive(&archive).unwrap();
    // Loading appends one refresh `farm.inspect`, which never mutates state.
    assert_eq!(restored.recorded_responses().last().unwrap().post_state_digest, before_state);
    assert_eq!(restored.current_farm, before_farm);
    assert_eq!(restored.current_farm.market_listings, before_farm.market_listings);
    assert_eq!(restored.display_tick, 14_400 * 3);
}

fn play_script(session: &mut SessionController) -> termfarm2_client::FarmView {
    session.start_new_session(20261129, "parity");
    let seed = session.current_farm.market_listings[0].clone();
    assert!(session.buy_seed(&seed.id, 3).0);
    assert!(session.plant_seed(&seed.id, None).0);
    assert!(session.plant_seed(&seed.id, Some(2)).0);
    session.fast_forward(seed.grow_time);
    assert!(session.harvest(None).0);
    assert!(session.sell_crops(None, 0).0);
    session.buy_plot();
    session.fast_forward(14_400 * 2);
    assert!(session.apply_live_ops_overlay("harvest-festival").0);
    session.rotate_market_now();
    session.current_farm.clone()
}

/// The C# guest is a faithful port of the Rust TermFarm guest (same PRNG, same rules), so the
/// same command script must produce an identical farm view from both WebAssembly components.
#[test]
fn csharp_guest_matches_rust_guest_behaviour_for_identical_command_script() {
    let rust_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../../termfarm/artifacts");
    let rust_catalog = TermFarm2Catalog::load(&rust_dir).expect("termfarm (Rust) artifacts");
    assert_eq!(rust_catalog.inner.game_id, "termfarm");

    let mut rust_session = SessionController::new(rust_catalog);
    let mut csharp_session = controller();

    let rust_view = play_script(&mut rust_session);
    let csharp_view = play_script(&mut csharp_session);

    assert_eq!(csharp_view, rust_view);
}


