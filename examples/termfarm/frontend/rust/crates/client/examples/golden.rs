//! Prints the per-command digests of a fixed TermFarm session on the Rust runtime. The C++ runtime's
//! tests (`runtimes/cpp/tests/termfarm_tests.cpp`) assert the same values, which proves both hosts
//! lower, lift and hash identically. Run: `cargo run --release -p termfarm-client --example golden`.

use std::rc::Rc;

use termfarm_client::runtime::protocol::{
    CommandEnvelope, ExecutionProfile, QueueCommandPayload, StructuredValue, ValueTree,
};
use termfarm_client::runtime::{
    QueueSequencer, QueueSequencerOptions, WasmtimeComponentSandboxFactory,
};
use termfarm_client::TermFarmCatalog;

fn main() {
    let catalog = TermFarmCatalog::load_default().unwrap();
    let mut seq = QueueSequencer::new(
        catalog.create_trusted_artifact_store(),
        Rc::new(WasmtimeComponentSandboxFactory::new()),
        QueueSequencerOptions { emit_state_hash_every_command: true, atomic_upgrade_rollback: true },
    );
    let send = |seq: &mut QueueSequencer<_, _>, tick: u64, payload: QueueCommandPayload| {
        let env = CommandEnvelope { sequence: seq.expected_sequence(), logical_tick: tick, command: payload };
        let r = seq.process_command(&env);
        println!("{} {:?} next={:?} state={} transcript={}", r.sequence, r.status, r.next_event_tick,
            r.post_state_digest.map(|d| d.to_hex()).unwrap_or_default(), r.rolling_transcript_digest);
        r
    };
    let domain = |kind: &str, payload: StructuredValue| QueueCommandPayload::DomainCommand {
        actor_id: Some("farmer".into()),
        command_kind: kind.into(),
        payload,
    };

    send(&mut seq, 0, QueueCommandPayload::InitSession {
        session_id: "golden".into(),
        initial_seed: 20261129,
        profile: ExecutionProfile::default(),
        params: StructuredValue::empty(),
    });
    send(&mut seq, 0, QueueCommandPayload::LoadLogic { logic_digest: catalog.logic_digest() });
    for cmd in catalog.inner.create_bootstrap_static_data_commands() {
        send(&mut seq, 0, cmd);
    }
    let r = send(&mut seq, 0, domain("farm.inspect", StructuredValue::empty()));
    let view = match &r.payload {
        termfarm_client::runtime::protocol::ResponsePayload::DomainApplied { response, .. } => response.clone(),
        _ => panic!(),
    };
    let listings = view.get_field(0, "market_listings").unwrap();
    let first = view.seq_at(listings).unwrap()[0];
    let id = view.get_str(first, "id").unwrap().to_string();
    println!("seed {id}");
    send(&mut seq, 1, domain("market.buy", ValueTree::map(vec![("seed_id", ValueTree::str(id.clone())), ("amount", ValueTree::u32(2))]).build()));
    send(&mut seq, 2, domain("farm.plant", ValueTree::map(vec![("seed_id", ValueTree::str(id.clone()))]).build()));
    send(&mut seq, 200000, QueueCommandPayload::AdvanceClock);
    send(&mut seq, 200000, domain("farm.harvest", StructuredValue::empty()));
    send(&mut seq, 200001, domain("inventory.sell", StructuredValue::empty()));
    let overlay = catalog.inner.find_overlay_by_id("harvest-festival").unwrap().to_load_command();
    send(&mut seq, 200003, overlay);
    send(&mut seq, 200004, QueueCommandPayload::CreateSnapshot);
}
