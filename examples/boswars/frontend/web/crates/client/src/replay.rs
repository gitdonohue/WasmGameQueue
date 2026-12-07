// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Read-only replay timeline for the web UI.
//!
//! Forward seeking processes the original command stream on one long-lived sequencer, so playback
//! needs no component re-instantiation. Backward seeking resumes from a checkpoint captured during
//! the forward pass, or replays from the start when no checkpoint exists yet. Replay commands are
//! never added to the recording session's queue.

use boswars_model::GameView;
use wasm_game_queue_runtime::protocol::{
    BundledArtifact, CommandEnvelope, ResponsePayload, SnapshotEnvelope, WireCodec,
};
use wasm_game_queue_runtime::{
    ContentAddressedArtifactStore, QueueSequencer, QueueSequencerOptions, SequencerState,
};

use crate::controller::{BosWarsCatalog, MAX_ARENA_NODES, SharedSandboxFactory};

type ReplaySequencer = QueueSequencer<ContentAddressedArtifactStore, SharedSandboxFactory>;

const CHECKPOINT_INTERVAL_TICKS: u64 = 500;

#[derive(Clone)]
struct ReplayCheckpoint {
    tick: u64,
    command_index: usize,
    view_tick: u64,
    view: GameView,
    snapshot: SnapshotEnvelope,
}

struct Viewer {
    sequencer: ReplaySequencer,
    command_index: usize,
    view: GameView,
    view_tick: u64,
}

pub struct ReplayTimeline {
    catalog: BosWarsCatalog,
    sandbox_factory: SharedSandboxFactory,
    commands: Vec<CommandEnvelope>,
    bundled_artifacts: Vec<BundledArtifact>,
    max_tick: u64,
    current_tick: u64,
    next_checkpoint_tick: u64,
    checkpoints: Vec<ReplayCheckpoint>,
    viewer: Option<Viewer>,
}

impl ReplayTimeline {
    pub fn load(
        catalog: BosWarsCatalog,
        sandbox_factory: SharedSandboxFactory,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let decoded = WireCodec::decode_command_queue(bytes, MAX_ARENA_NODES)
            .map_err(|e| format!("Invalid replay: {e}"))?;
        if decoded.commands.is_empty() {
            return Err("The replay contains no commands.".to_string());
        }
        let max_tick = decoded
            .commands
            .iter()
            .map(|cmd| cmd.logical_tick)
            .max()
            .unwrap_or(0);

        let mut timeline = Self {
            catalog,
            sandbox_factory,
            commands: decoded.commands,
            bundled_artifacts: decoded.bundled_artifacts,
            max_tick,
            current_tick: 0,
            next_checkpoint_tick: 0,
            checkpoints: Vec::new(),
            viewer: None,
        };
        timeline.viewer = Some(timeline.new_viewer(None)?);
        timeline.advance_viewer_to(0)?;
        timeline.current_tick = 0;
        let sequencer_state = timeline.viewer.as_ref().unwrap().sequencer.state();
        if sequencer_state != SequencerState::Active {
            return Err(format!(
                "Replay did not become Active (state={sequencer_state:?})."
            ));
        }
        Ok(timeline)
    }

    pub fn command_count(&self) -> usize {
        self.commands.len()
    }

    pub fn max_tick(&self) -> u64 {
        self.max_tick
    }

    pub fn checkpoint_count(&self) -> usize {
        self.checkpoints.len()
    }

    pub fn tick(&self) -> u64 {
        self.current_tick
    }

    pub fn view(&self) -> &GameView {
        &self
            .viewer
            .as_ref()
            .expect("replay viewer initialized")
            .view
    }

    pub fn seek(&mut self, target_tick: u64) -> Result<(), String> {
        let target = target_tick.min(self.max_tick);
        if target >= self.current_tick {
            self.advance_viewer_to(target)?;
            self.current_tick = target;
            return Ok(());
        }

        // Backward seek: resume the newest checkpoint at or before the target, or start over.
        // Checkpoints past the target are dropped so the forward pass recreates them once.
        self.checkpoints.retain(|cp| cp.tick <= target);
        let checkpoint = self
            .checkpoints
            .iter()
            .max_by_key(|cp| (cp.tick, cp.command_index))
            .cloned();
        self.viewer = Some(self.new_viewer(checkpoint.as_ref())?);
        self.next_checkpoint_tick = checkpoint
            .as_ref()
            .map(|cp| cp.tick.saturating_add(CHECKPOINT_INTERVAL_TICKS))
            .unwrap_or(0)
            .max(CHECKPOINT_INTERVAL_TICKS);
        self.advance_viewer_to(target)?;
        self.current_tick = target;
        Ok(())
    }

    fn new_viewer(&self, checkpoint: Option<&ReplayCheckpoint>) -> Result<Viewer, String> {
        let mut store = self.catalog.create_trusted_artifact_store();
        if !self.bundled_artifacts.is_empty() {
            store
                .import_bundled_artifacts(&self.bundled_artifacts, true)
                .map_err(|e| format!("Could not import replay artifacts: {e}"))?;
        }
        let mut sequencer = ReplaySequencer::new(
            store,
            self.sandbox_factory.clone(),
            QueueSequencerOptions {
                emit_state_hash_every_command: false,
                atomic_upgrade_rollback: true,
            },
        );
        if let Some(cp) = checkpoint {
            sequencer
                .resume_from_snapshot(&cp.snapshot)
                .map_err(|e| format!("Could not restore replay checkpoint: {}", e.message))?;
            Ok(Viewer {
                sequencer,
                command_index: cp.command_index,
                view: cp.view.clone(),
                view_tick: cp.view_tick,
            })
        } else {
            Ok(Viewer {
                sequencer,
                command_index: 0,
                view: GameView::default(),
                view_tick: 0,
            })
        }
    }

    fn advance_viewer_to(&mut self, target_tick: u64) -> Result<(), String> {
        let Some(mut viewer) = self.viewer.take() else {
            return Err("Replay viewer is not initialized.".to_string());
        };
        let result = (|| -> Result<(), String> {
            while viewer.command_index < self.commands.len() {
                let command = &self.commands[viewer.command_index];
                if command.logical_tick > target_tick {
                    break;
                }
                let response = viewer.sequencer.process_command(command);
                viewer.command_index += 1;
                if viewer.sequencer.state() == SequencerState::Faulted {
                    return Err(format!(
                        "Replay faulted at command #{}: {:?}",
                        command.sequence, response.status
                    ));
                }
                if let ResponsePayload::DomainApplied { response: view, .. } = &response.payload {
                    if let Ok(game_view) = GameView::decode(view) {
                        viewer.view_tick = command.logical_tick;
                        viewer.view = game_view;
                    }
                }
                self.capture_checkpoint(&mut viewer)?;
            }
            Ok(())
        })();
        self.viewer = Some(viewer);
        result
    }

    fn capture_checkpoint(&mut self, viewer: &mut Viewer) -> Result<(), String> {
        // Before the first domain command the guest has no map, and such a snapshot cannot be
        // restored. Keep waiting until a decoded view proves the simulation is initialized.
        if viewer.view.map_width == 0 || viewer.sequencer.state() != SequencerState::Active {
            return Ok(());
        }
        let tick = viewer.sequencer.current_tick();
        if tick < self.next_checkpoint_tick {
            return Ok(());
        }
        if self
            .checkpoints
            .last()
            .is_some_and(|cp| cp.tick == tick && cp.command_index == viewer.command_index)
        {
            self.next_checkpoint_tick = tick.saturating_add(CHECKPOINT_INTERVAL_TICKS);
            return Ok(());
        }
        let snapshot = viewer
            .sequencer
            .capture_snapshot()
            .map_err(|e| format!("Could not capture replay checkpoint: {}", e.message))?;
        self.checkpoints.push(ReplayCheckpoint {
            tick,
            command_index: viewer.command_index,
            view_tick: viewer.view_tick,
            view: viewer.view.clone(),
            snapshot,
        });
        self.next_checkpoint_tick = tick.saturating_add(CHECKPOINT_INTERVAL_TICKS);
        Ok(())
    }

    pub fn summary_json(&self) -> String {
        let viewer = self.viewer.as_ref().expect("replay viewer initialized");
        serde_json::json!({
            "loaded": true,
            "tick": self.current_tick,
            "maxTick": self.max_tick,
            "commands": self.commands.len(),
            "checkpoints": self.checkpoints.len(),
            "phase": viewer.view.phase,
            "viewTick": viewer.view_tick,
            "archive": !self.bundled_artifacts.is_empty(),
        })
        .to_string()
    }
}
