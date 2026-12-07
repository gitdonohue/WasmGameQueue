// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Standalone trusted-catalog validation. The compact upload is decoded with no bundled
//! artifacts, every referenced digest must resolve against the supplied catalog, and the queue is
//! replayed on a fresh native sequencer.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use boswars_client::{BosWarsCatalog, MAX_ARENA_NODES};
use serde::{Deserialize, Serialize};
use wasm_game_queue_protocol::{QueueCommandPayload, Sha256Digest, WireCodec};
use wasm_game_queue_runtime::{
    ContentAddressedArtifactStore, QueueSequencer, QueueSequencerOptions, SequencerState,
    WasmtimeComponentSandboxFactory,
};

type Sequencer = QueueSequencer<ContentAddressedArtifactStore, WasmtimeComponentSandboxFactory>;

#[derive(Clone, Debug)]
pub struct ValidationOptions {
    pub upload_path: PathBuf,
    pub artifacts_dir: Option<PathBuf>,
    pub expected_state: Option<Sha256Digest>,
    pub expected_transcript: Option<Sha256Digest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationReport {
    pub ok: bool,
    pub game_id: String,
    pub artifacts: String,
    pub upload: String,
    pub upload_bytes: usize,
    pub bundled_artifacts: usize,
    pub commands: usize,
    pub ticks: u64,
    pub event_steps: usize,
    pub autonomous_events: usize,
    pub rejected_commands: usize,
    pub replay_ms: f64,
    pub logic_digest: String,
    pub state_digest: String,
    pub transcript_digest: String,
    pub expected_state: Option<String>,
    pub expected_transcript: Option<String>,
    pub final_sequencer_state: String,
    pub fault: Option<String>,
    pub mismatches: Vec<String>,
}

fn verify_digest(
    kind: &str,
    digest: Sha256Digest,
    trusted: &BTreeSet<Sha256Digest>,
) -> Result<(), String> {
    if trusted.contains(&digest) {
        Ok(())
    } else {
        Err(format!(
            "{kind} digest {digest} is not present in the trusted artifact catalog."
        ))
    }
}

fn preflight(
    commands: &[wasm_game_queue_protocol::CommandEnvelope],
    catalog: &BosWarsCatalog,
) -> Result<(), String> {
    let mut trusted = BTreeSet::new();
    trusted.insert(catalog.inner.logic.digest);
    for pack in catalog
        .inner
        .bootstrap_packs
        .iter()
        .chain(catalog.inner.live_ops_overlays.iter())
    {
        trusted.insert(pack.digest);
    }

    for (index, command) in commands.iter().enumerate() {
        match &command.command {
            QueueCommandPayload::LoadLogic { logic_digest } => {
                verify_digest("Logic", *logic_digest, &trusted)
                    .map_err(|e| format!("Command #{index}: {e}"))?;
            }
            QueueCommandPayload::LoadStaticData { content_digest, .. } => {
                verify_digest("Static data", *content_digest, &trusted)
                    .map_err(|e| format!("Command #{index}: {e}"))?;
            }
            QueueCommandPayload::UpgradeLogic {
                target_logic_digest,
                ..
            } => {
                verify_digest("Upgraded logic", *target_logic_digest, &trusted)
                    .map_err(|e| format!("Command #{index}: {e}"))?;
            }
            QueueCommandPayload::RestoreSnapshot { .. } => {
                return Err(format!(
                    "Command #{index}: compact uploads may not reference client snapshots; only trusted server snapshots would be allowed."
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn validate_upload(options: &ValidationOptions) -> Result<ValidationReport, String> {
    let artifacts_dir = options
        .artifacts_dir
        .clone()
        .unwrap_or_else(BosWarsCatalog::default_artifacts_dir);
    let catalog = BosWarsCatalog::load(&artifacts_dir)?;
    let upload = fs::read(&options.upload_path)
        .map_err(|e| format!("Failed to read upload '{}': {e}", options.upload_path.display()))?;
    let decoded = WireCodec::decode_command_queue(&upload, MAX_ARENA_NODES)
        .map_err(|e| format!("Invalid WGQI upload: {e}"))?;
    if !decoded.bundled_artifacts.is_empty() {
        return Err(format!(
            "Server upload must contain no bundled artifacts, found {} (use the portable archive for save/load).",
            decoded.bundled_artifacts.len()
        ));
    }
    preflight(&decoded.commands, &catalog)?;

    let sequencer_options = QueueSequencerOptions {
        emit_state_hash_every_command: true,
        atomic_upgrade_rollback: true,
    };
    let mut sequencer = Sequencer::new(
        catalog.create_trusted_artifact_store(),
        WasmtimeComponentSandboxFactory::new(),
        sequencer_options,
    );
    let started = Instant::now();
    let responses = sequencer.process_queue(&decoded.commands);
    let replay_ms = started.elapsed().as_secs_f64() * 1000.0;

    let event_steps: usize = responses.iter().map(|r| r.scheduled_steps.len()).sum();
    let autonomous_events: usize = responses
        .iter()
        .map(|r| r.scheduled_steps.iter().map(|s| s.events.len()).sum::<usize>())
        .sum();
    let rejected_commands = responses
        .iter()
        .filter(|r| r.status == wasm_game_queue_protocol::OutcomeStatus::DomainRejected)
        .count();
    let state_digest = responses
        .iter()
        .rev()
        .find_map(|r| r.post_state_digest)
        .unwrap_or(Sha256Digest::ZERO);
    let transcript_digest = sequencer.rolling_transcript_digest();
    let final_state = sequencer.state();
    let fault = responses.iter().find_map(|r| match &r.payload {
        wasm_game_queue_protocol::ResponsePayload::TrapFault { trap_code, .. } => {
            Some(format!("Trap: {trap_code:?}"))
        }
        wasm_game_queue_protocol::ResponsePayload::LifecycleFault { failure, .. } => {
            Some(format!("{}: {}", failure.code, failure.message))
        }
        _ => None,
    });
    let ticks = decoded
        .commands
        .iter()
        .map(|c| c.logical_tick)
        .max()
        .unwrap_or(0);

    let mut mismatches = Vec::new();
    if final_state != SequencerState::Active {
        mismatches.push(format!(
            "Final sequencer state is {final_state:?}, not Active."
        ));
    }
    if fault.is_some() {
        mismatches.push("The replay produced a fault.".to_string());
    }
    if let Some(expected) = options.expected_state {
        if expected != state_digest {
            mismatches.push(format!(
                "State digest mismatch: expected {expected}, got {state_digest}."
            ));
        }
    }
    if let Some(expected) = options.expected_transcript {
        if expected != transcript_digest {
            mismatches.push(format!(
                "Transcript digest mismatch: expected {expected}, got {transcript_digest}."
            ));
        }
    }

    let ok = mismatches.is_empty();
    Ok(ValidationReport {
        ok,
        game_id: catalog.inner.game_id.clone(),
        artifacts: artifacts_dir.display().to_string(),
        upload: options.upload_path.display().to_string(),
        upload_bytes: upload.len(),
        bundled_artifacts: decoded.bundled_artifacts.len(),
        commands: decoded.commands.len(),
        ticks,
        event_steps,
        autonomous_events,
        rejected_commands,
        replay_ms,
        logic_digest: catalog.inner.logic.digest.to_hex(),
        state_digest: state_digest.to_hex(),
        transcript_digest: transcript_digest.to_hex(),
        expected_state: options.expected_state.map(|d| d.to_hex()),
        expected_transcript: options.expected_transcript.map(|d| d.to_hex()),
        final_sequencer_state: format!("{final_state:?}"),
        fault,
        mismatches,
    })
}
