// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

use std::collections::BTreeSet;
use std::rc::Rc;

use boswars_client::runtime::WasmtimeComponentSandboxFactory;
use boswars_client::{BosWarsCatalog, ReplayTimeline, SessionController};

fn controller() -> SessionController {
    let catalog = BosWarsCatalog::load_default().expect("artifact catalog");
    SessionController::new(catalog)
}

fn player_units(c: &SessionController) -> Vec<&boswars_model::UnitView> {
    c.current_view
        .units
        .iter()
        .filter(|u| u.owner == 0)
        .collect()
}

#[test]
fn genesis_harvest_train_wave_and_validation() {
    let mut c = controller();
    c.start_new_session(42, "test");
    let view = c.current_view.clone();
    assert_eq!(view.phase, "playing");
    assert_eq!(view.gold, 650);
    assert_eq!(view.oil, 120);
    assert_eq!(view.map_width, 40);
    assert_eq!(view.map_height, 32);
    assert_eq!(view.tiles.len(), (40 * 32) as usize);
    assert_eq!(view.unit_types.len(), 3);
    assert_eq!(view.building_types.len(), 6);
    assert_eq!(view.player_hq_hp, view.player_hq_max_hp);
    assert_eq!(view.next_wave_tick, Some(900));
    assert!(view.buildings.iter().any(|b| b.kind == "hq" && b.owner == 0));
    assert_eq!(player_units(&c).len(), 4);

    // Send the workers to the closest gold field and let them make a delivery.
    let workers: Vec<u32> = view
        .units
        .iter()
        .filter(|u| u.owner == 0 && u.kind == "worker")
        .map(|u| u.id)
        .collect();
    let gold = view
        .resources
        .iter()
        .filter(|r| r.kind == "gold")
        .min_by_key(|r| {
            let dx = r.x as i64 - 6;
            let dy = r.y as i64 - 26;
            dx * dx + dy * dy
        })
        .expect("a gold field");
    let (ok, msg) = c.harvest_resources(workers.clone(), gold.id);
    assert!(ok, "{msg}");
    c.fast_forward(400);
    assert!(
        c.current_view.gold > 650,
        "gold should be delivered: {}",
        c.current_view.gold
    );

    // HQ trains another worker.
    let hq = c
        .current_view
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == "hq")
        .expect("hq")
        .id;
    let units_before = player_units(&c).len();
    let (ok, msg) = c.train_units(hq, "worker", 1);
    assert!(ok, "{msg}");
    c.fast_forward(90);
    assert_eq!(player_units(&c).len(), units_before + 1);

    // The first enemy wave arrives at tick 900.
    c.fast_forward(520);
    assert_eq!(c.current_view.wave, 1);
    assert!(c.current_view.next_wave_tick.unwrap_or(0) > 900);

    // Live-ops changes the roster mid-session.
    let (ok, msg) = c.apply_live_ops_overlay("veteran-arsenal");
    assert!(ok, "{msg}");
    assert!(c.current_view.unit_types.iter().any(|u| u.id == "mammoth"));
    let (ok, msg) = c.apply_live_ops_overlay("oil-rush");
    assert!(ok, "{msg}");

    assert!(c.create_checkpoint_snapshot().is_ok());
    let report = c.validate_session_on_authoritative_server().expect("validation");
    assert!(report.is_valid, "{}", report.summary);

    let archive = c.export_portable_replay_archive();
    let mut replay = controller();
    replay.load_portable_replay_archive(&archive).expect("replay");
    assert_eq!(replay.current_view, c.current_view);
    assert_eq!(
        replay.rolling_transcript_digest(),
        c.rolling_transcript_digest()
    );
    assert_eq!(replay.current_view.gold, c.current_view.gold);
    assert!(!c.event_log().is_empty());
}

#[test]
fn replay_timeline_seeks_forward_and_backward() {
    let catalog = BosWarsCatalog::load_default().expect("catalog");
    let replay_catalog = catalog.clone();
    let mut controller = SessionController::new(catalog);
    controller.start_new_session(5150, "replay-test");
    controller.fast_forward(1200);
    let upload = controller.export_server_upload();
    let archive = controller.export_portable_replay_archive();
    let factory = Rc::new(WasmtimeComponentSandboxFactory::new());

    let mut timeline =
        ReplayTimeline::load(replay_catalog.clone(), factory.clone(), &upload).expect("replay");
    assert_eq!(timeline.max_tick(), 1200);
    timeline.seek(0).unwrap();
    assert!(timeline.tick() == 0);
    assert_eq!(timeline.view().tick, 0);

    timeline.seek(200).unwrap();
    let early = timeline.view().clone();
    timeline.seek(900).unwrap();
    let late = timeline.view().clone();
    assert_eq!(timeline.tick(), 900);
    assert_eq!(late.tick, 900);

    // Backward seek resumes a checkpoint, then forwarding must reproduce the same view.
    timeline.seek(200).unwrap();
    assert_eq!(timeline.view(), &early);
    timeline.seek(900).unwrap();
    assert_eq!(timeline.view(), &late);
    assert!(timeline.checkpoint_count() >= 2);

    let mut archive_timeline =
        ReplayTimeline::load(replay_catalog, factory, &archive).expect("archive");
    archive_timeline.seek(900).unwrap();
    assert_eq!(archive_timeline.view(), &late);
}

#[test]
fn replay_timeline_seeks_an_idle_session() {
    let catalog = BosWarsCatalog::load_default().expect("catalog");
    let mut controller = SessionController::new(catalog.clone());
    controller.start_new_session(777, "idle-replay");
    let (ok, message) = controller.apply_live_ops_overlay("ceasefire");
    assert!(ok, "{message}");
    controller.fast_forward(1600);
    let upload = controller.export_server_upload();
    let factory = Rc::new(WasmtimeComponentSandboxFactory::new());

    let mut timeline = ReplayTimeline::load(catalog, factory, &upload).expect("idle replay");
    assert_eq!(timeline.max_tick(), 1600);
    timeline.seek(1600).unwrap();
    assert_eq!(timeline.tick(), 1600);
    assert_eq!(timeline.view().map_width, 40);
    timeline.seek(1200).unwrap();
    assert_eq!(timeline.tick(), 1200);
    assert_eq!(timeline.view().map_width, 40);
    timeline.seek(1600).unwrap();
    assert_eq!(timeline.tick(), 1600);
    assert!(timeline.checkpoint_count() >= 3);
}

#[test]
fn compact_upload_has_no_artifacts_and_replays_on_the_trusted_catalog() {
    use boswars_client::runtime::protocol::{QueueCommandPayload, WireCodec};

    let mut c = controller();
    c.start_new_session(99, "test");
    c.fast_forward(25);
    let upload = c.export_server_upload();
    let decoded = WireCodec::decode_command_queue(&upload, 262_144).expect("upload decodes");
    assert!(
        decoded.bundled_artifacts.is_empty(),
        "server uploads must not bundle artifacts"
    );
    let advance_ticks = decoded
        .commands
        .iter()
        .filter(|cmd| matches!(cmd.command, QueueCommandPayload::AdvanceClock))
        .count();
    assert!(
        advance_ticks >= 25,
        "one AdvanceClock must be recorded per simulation tick (found {advance_ticks})"
    );

    let archive = c.export_portable_replay_archive();
    let decoded_archive = WireCodec::decode_command_queue(&archive, 262_144).expect("archive decodes");
    assert!(!decoded_archive.bundled_artifacts.is_empty());
    assert!(archive.len() > upload.len());

    let mut replay = controller();
    replay.load_server_upload(&upload).expect("trusted replay");
    assert_eq!(replay.current_state_digest(), c.current_state_digest());
    assert_eq!(
        replay.rolling_transcript_digest(),
        c.rolling_transcript_digest()
    );
    assert_eq!(replay.command_count(), c.command_count());

    let mut wrong = controller();
    assert!(wrong.load_server_upload(&archive).is_err());
}

#[test]
fn oil_derrick_must_be_built_on_an_oil_field_and_pumps() {
    let mut c = controller();
    c.start_new_session(1234, "test");
    let worker = c
        .current_view
        .units
        .iter()
        .find(|u| u.owner == 0 && u.kind == "worker")
        .expect("worker")
        .id;

    // Explore the central oil fields by walking one worker there.
    let (ok, msg) = c.move_units(vec![worker], 20, 16);
    assert!(ok, "{msg}");
    c.fast_forward(500);
    let oil = c
        .current_view
        .resources
        .iter()
        .find(|r| r.kind == "oil")
        .cloned()
        .expect("an oil field should be visible after scouting");

    let (ok, msg) = c.build_building(worker, "derrick", oil.x, oil.y);
    assert!(ok, "{msg}");
    c.fast_forward(400);
    assert!(c.current_view.oil > 120, "derrick should pump oil");
    assert!(c
        .current_view
        .buildings
        .iter()
        .any(|b| b.kind == "derrick" && b.complete));
    assert!(c
        .current_view
        .resources
        .iter()
        .any(|r| r.id == oil.id && r.has_derrick));
    assert!(c.validate_session_on_authoritative_server().unwrap().is_valid);
}

#[test]
fn orders_are_validated_in_the_guest() {
    let mut c = controller();
    c.start_new_session(7, "test");
    let worker = c
        .current_view
        .units
        .iter()
        .find(|u| u.owner == 0 && u.kind == "worker")
        .expect("worker")
        .id;
    let soldier = c
        .current_view
        .units
        .iter()
        .find(|u| u.owner == 0 && u.kind == "soldier")
        .expect("soldier")
        .id;

    let (ok, msg) = c.harvest_resources(vec![soldier], 1);
    assert!(!ok, "soldiers cannot mine gold: {msg}");

    let (ok, msg) = c.build_building(worker, "hq", 0, 0);
    assert!(!ok, "HQ is not buildable: {msg}");

    let (ok, msg) = c.build_building(soldier, "depot", 8, 8);
    assert!(!ok, "soldiers cannot build: {msg}");

    let ids: BTreeSet<u32> = c.current_view.units.iter().map(|u| u.id).collect();
    assert!(ids.contains(&worker));
    assert!(c.validate_session_on_authoritative_server().unwrap().is_valid);
}
