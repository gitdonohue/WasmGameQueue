use termfarm_client::{SessionController, TermFarmCatalog};
use termfarm_client::runtime::SequencerState;

fn controller() -> SessionController {
    let catalog = TermFarmCatalog::load_default().expect("termfarm artifacts (run gamelogic/build.ps1)");
    SessionController::new(catalog)
}

#[test]
fn rust_runtime_executes_termfarm_component_end_to_end() {
    let mut session = controller();
    assert_eq!(session.catalog().inner.game_id, "termfarm");

    session.start_new_session(20261129, "termfarm-e2e");
    assert_eq!(session.sequencer_state(), SequencerState::Active);

    let info = session.component_info().expect("component descriptor");
    assert_eq!(info.game_id, "termfarm");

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
    session.start_new_session(7, "termfarm-archive");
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
