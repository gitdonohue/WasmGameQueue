// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use boswars_model::{
    AttackMoveOrder, AttackOrder, BuildOrder, CancelProduction, Command, Event, GameView,
    HarvestOrder, MoveOrder, RallyOrder, StopOrder, TrainOrder,
};
use wasm_game_queue_runtime::protocol::{
    BundledArtifact, CommandEnvelope, ComponentDescriptor, ExecutionProfile, OutcomeStatus,
    QueueCommandPayload, ResponseEnvelope, ResponsePayload, Sha256Digest, StructuredValue,
    WireCodec,
};
use wasm_game_queue_runtime::{
    ArtifactCatalog, CatalogError, CatalogStaticDataPack, ContentAddressedArtifactStore,
    QueueSequencer, QueueSequencerOptions, SequencerState,
};
use web_time::Instant;

use crate::models::{QueueActivityEntry, ServerValidationReport};

#[cfg(feature = "wasmtime")]
use wasm_game_queue_runtime::WasmtimeComponentSandboxFactory;

/// The sandbox the controller runs the game logic in: Wasmtime natively, the browser's engine on the web.
pub type SharedSandboxFactory = Rc<dyn wasm_game_queue_runtime::GameComponentSandboxFactory>;

type Sequencer = QueueSequencer<ContentAddressedArtifactStore, SharedSandboxFactory>;

pub const ACTOR_ID: &str = "commander";
pub const MAX_ARENA_NODES: u32 = 262_144;
pub const TICKS_PER_SECOND: u64 = 10;

pub const FUEL_PER_CALL: u64 = 200_000_000;

pub fn execution_profile() -> ExecutionProfile {
    ExecutionProfile {
        // Long RTS sessions produce large views and state hashes. The profile is recorded in the
        // InitSession command, so native validation and browser replay use the same budget.
        fuel_per_call: Some(FUEL_PER_CALL),
        ..ExecutionProfile::default()
    }
}

#[derive(Clone, Debug)]
pub struct StaticDataPackArtifact {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub applied_message: String,
    pub digest: Sha256Digest,
}

impl StaticDataPackArtifact {
    fn from_pack(pack: &CatalogStaticDataPack) -> Self {
        Self {
            id: pack.id.clone(),
            title: pack.metadata_or("title", &pack.id).to_string(),
            icon: pack.metadata_or("icon", "").to_string(),
            applied_message: pack
                .metadata_or("appliedMessage", &format!("Applied static data pack '{}'.", pack.id))
                .to_string(),
            digest: pack.digest,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BosWarsCatalog {
    pub inner: ArtifactCatalog,
    pub artifacts_dir: PathBuf,
}

impl BosWarsCatalog {
    pub const ARTIFACTS_ENV: &'static str = "BOSWARS_ARTIFACTS";

    pub fn load(artifacts_dir: impl AsRef<Path>) -> Result<Self, String> {
        let dir = artifacts_dir.as_ref().to_path_buf();
        let inner = ArtifactCatalog::load_from_directory(&dir)
            .map_err(|e| format!("Failed to load artifact catalog from '{}': {e}", dir.display()))?;
        Ok(Self {
            inner,
            artifacts_dir: dir,
        })
    }

    /// Loads the catalog through `fetch_bytes(relative_path)`, for hosts without a file system.
    pub fn load_with<F>(fetch_bytes: F) -> Result<Self, String>
    where
        F: FnMut(&str) -> Result<Vec<u8>, CatalogError>,
    {
        let inner = ArtifactCatalog::load(
            fetch_bytes,
            ArtifactCatalog::DEFAULT_MANIFEST_FILE,
            MAX_ARENA_NODES,
        )
        .map_err(|e| format!("Failed to load artifact catalog: {e}"))?;
        Ok(Self {
            inner,
            artifacts_dir: PathBuf::new(),
        })
    }

    pub fn default_artifacts_dir() -> PathBuf {
        if let Ok(dir) = std::env::var(Self::ARTIFACTS_ENV) {
            return PathBuf::from(dir);
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            for ancestor in exe.ancestors().skip(1) {
                candidates.push(ancestor.join("artifacts"));
                candidates.push(ancestor.join("examples").join("boswars").join("artifacts"));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            for ancestor in cwd.ancestors() {
                candidates.push(ancestor.join("artifacts"));
                candidates.push(ancestor.join("examples").join("boswars").join("artifacts"));
            }
        }
        candidates.push(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("..")
                .join("..")
                .join("artifacts"),
        );
        candidates
            .into_iter()
            .find(|c| c.join(ArtifactCatalog::DEFAULT_MANIFEST_FILE).is_file())
            .unwrap_or_else(|| PathBuf::from("artifacts"))
    }

    pub fn load_default() -> Result<Self, String> {
        Self::load(Self::default_artifacts_dir())
    }

    pub fn logic_digest(&self) -> Sha256Digest {
        self.inner.logic.digest
    }

    pub fn live_ops_overlays(&self) -> Vec<StaticDataPackArtifact> {
        self.inner
            .live_ops_overlays
            .iter()
            .map(StaticDataPackArtifact::from_pack)
            .collect()
    }

    pub fn find_overlay_by_id(&self, id: &str) -> Option<StaticDataPackArtifact> {
        self.inner.find_overlay_by_id(id).map(StaticDataPackArtifact::from_pack)
    }

    pub fn create_trusted_artifact_store(&self) -> ContentAddressedArtifactStore {
        self.inner.create_artifact_store(true, true)
    }
}

pub struct SessionController {
    catalog: BosWarsCatalog,
    recorded_commands: Vec<CommandEnvelope>,
    recorded_responses: Vec<ResponseEnvelope>,
    activity_log: Vec<QueueActivityEntry>,
    event_log: Vec<String>,
    active_overlay_ids: BTreeSet<String>,
    imported_artifacts: BTreeMap<Sha256Digest, BundledArtifact>,

    pub current_view: GameView,
    pub display_tick: u64,
    pub total_autonomous_event_steps: usize,
    pub last_snapshot_digest: Option<Sha256Digest>,
    model_error: Option<String>,

    sandbox_factory: SharedSandboxFactory,
    sequencer: Sequencer,
}

fn sequencer_options() -> QueueSequencerOptions {
    QueueSequencerOptions {
        emit_state_hash_every_command: true,
        atomic_upgrade_rollback: true,
    }
}

impl SessionController {
    pub fn with_sandbox_factory(catalog: BosWarsCatalog, sandbox_factory: SharedSandboxFactory) -> Self {
        let sequencer = Sequencer::new(
            catalog.create_trusted_artifact_store(),
            sandbox_factory.clone(),
            sequencer_options(),
        );
        Self {
            catalog,
            recorded_commands: Vec::new(),
            recorded_responses: Vec::new(),
            activity_log: Vec::new(),
            event_log: Vec::new(),
            active_overlay_ids: BTreeSet::new(),
            imported_artifacts: BTreeMap::new(),
            current_view: GameView::default(),
            display_tick: 0,
            total_autonomous_event_steps: 0,
            last_snapshot_digest: None,
            model_error: None,
            sandbox_factory,
            sequencer,
        }
    }

    #[cfg(feature = "wasmtime")]
    pub fn new(catalog: BosWarsCatalog) -> Self {
        Self::with_sandbox_factory(catalog, Rc::new(WasmtimeComponentSandboxFactory::new()))
    }

    #[cfg(feature = "wasmtime")]
    pub fn create_default() -> Result<Self, String> {
        Ok(Self::new(BosWarsCatalog::load_default()?))
    }

    pub fn catalog(&self) -> &BosWarsCatalog {
        &self.catalog
    }

    pub fn recorded_commands(&self) -> &[CommandEnvelope] {
        &self.recorded_commands
    }

    pub fn command_count(&self) -> usize {
        self.recorded_commands.len()
    }

    /// The digest of the latest post-command state reported by the sequencer.
    pub fn current_state_digest(&self) -> Sha256Digest {
        self.recorded_responses
            .iter()
            .rev()
            .find_map(|r| r.post_state_digest)
            .unwrap_or(Sha256Digest::ZERO)
    }

    /// Compact server upload: command envelopes only, with no bundled artifacts. The validator
    /// must resolve every logic and static-data digest against its own trusted catalog.
    pub fn export_server_upload(&self) -> Vec<u8> {
        WireCodec::encode_command_queue(&self.recorded_commands, None)
    }

    pub fn recorded_responses(&self) -> &[ResponseEnvelope] {
        &self.recorded_responses
    }

    pub fn activity_log(&self) -> &[QueueActivityEntry] {
        &self.activity_log
    }

    pub fn event_log(&self) -> &[String] {
        &self.event_log
    }

    pub fn is_overlay_active(&self, overlay_id: &str) -> bool {
        self.active_overlay_ids.contains(overlay_id)
    }

    pub fn logic_digest(&self) -> Sha256Digest {
        self.catalog.logic_digest()
    }

    pub fn next_event_tick(&self) -> Option<u64> {
        self.sequencer.next_event_tick()
    }

    pub fn rolling_transcript_digest(&self) -> Sha256Digest {
        self.sequencer.rolling_transcript_digest()
    }

    pub fn component_info(&self) -> Option<&ComponentDescriptor> {
        self.sequencer.active_component_descriptor()
    }

    pub fn sequencer_state(&self) -> SequencerState {
        self.sequencer.state()
    }

    pub fn active_static_data_namespaces(&self) -> Vec<String> {
        self.sequencer.active_static_data_namespaces()
    }

    pub fn start_new_session(&mut self, seed: u64, session_id: &str) {
        self.reset_sequencer();
        self.dispatch(
            0,
            QueueCommandPayload::InitSession {
                session_id: session_id.to_string(),
                initial_seed: seed.max(1),
                profile: execution_profile(),
                params: StructuredValue::empty(),
            },
        );
        self.dispatch(
            0,
            QueueCommandPayload::LoadLogic {
                logic_digest: self.catalog.logic_digest(),
            },
        );
        for cmd in self.catalog.inner.create_bootstrap_static_data_commands() {
            self.dispatch(0, cmd);
        }
        self.inspect(0);
    }

    /// Advances the logical clock by exactly one tick and always records one `AdvanceClock`
    /// command. The guest is still called only when its event horizon is due.
    pub fn advance_tick(&mut self) -> Vec<String> {
        self.display_tick = self.display_tick.saturating_add(1);
        let tick = self.display_tick;
        let advance = self.dispatch(tick, QueueCommandPayload::AdvanceClock);
        let notes = extract_notes(&advance);
        if !advance.scheduled_steps.is_empty() {
            // Refresh the presentation view only when the guest actually stepped events.
            self.inspect(tick);
        }
        notes
    }

    /// Advances one tick at a time so every simulation tick remains in the queue.
    pub fn tick_real_time(&mut self, delta_ticks: u64) -> Vec<String> {
        let mut notes = Vec::new();
        for _ in 0..delta_ticks {
            notes.extend(self.advance_tick());
        }
        notes
    }

    pub fn fast_forward(&mut self, delta_ticks: u64) -> Vec<String> {
        self.tick_real_time(delta_ticks)
    }

    pub fn move_units(&mut self, ids: Vec<u32>, x: u32, y: u32) -> (bool, String) {
        self.domain(Command::MoveUnits(MoveOrder { unit_ids: ids, x, y }))
    }

    pub fn attack_units(&mut self, ids: Vec<u32>, target_id: u32) -> (bool, String) {
        self.domain(Command::AttackUnits(AttackOrder {
            unit_ids: ids,
            target_id,
        }))
    }

    pub fn attack_move_units(&mut self, ids: Vec<u32>, x: u32, y: u32) -> (bool, String) {
        self.domain(Command::AttackMoveUnits(AttackMoveOrder {
            unit_ids: ids,
            x,
            y,
        }))
    }

    pub fn harvest_resources(&mut self, ids: Vec<u32>, resource_id: u32) -> (bool, String) {
        self.domain(Command::HarvestResources(HarvestOrder {
            unit_ids: ids,
            resource_id,
        }))
    }

    pub fn build_building(&mut self, worker_id: u32, building_id: &str, x: u32, y: u32) -> (bool, String) {
        self.domain(Command::BuildBuilding(BuildOrder {
            worker_id,
            building_id: building_id.to_string(),
            x,
            y,
        }))
    }

    pub fn train_units(&mut self, building_id: u32, unit_id: &str, count: u32) -> (bool, String) {
        self.domain(Command::TrainUnits(TrainOrder {
            building_id,
            unit_id: unit_id.to_string(),
            count: Some(count.max(1)),
        }))
    }

    pub fn cancel_production(&mut self, building_id: u32, slot: Option<u32>) -> (bool, String) {
        self.domain(Command::CancelProduction(CancelProduction {
            building_id,
            slot,
        }))
    }

    pub fn stop_units(&mut self, ids: Vec<u32>) -> (bool, String) {
        self.domain(Command::StopUnits(StopOrder { unit_ids: ids }))
    }

    pub fn set_rally(&mut self, building_id: u32, x: u32, y: u32) -> (bool, String) {
        self.domain(Command::SetRally(RallyOrder {
            building_id,
            x,
            y,
        }))
    }

    pub fn apply_live_ops_overlay(&mut self, overlay_id: &str) -> (bool, String) {
        let Some(overlay) = self.catalog.inner.find_overlay_by_id(overlay_id).cloned() else {
            return (false, format!("Unknown live-ops overlay '{overlay_id}'."));
        };
        let tick = self.display_tick;
        let resp = self.dispatch(tick, overlay.to_load_command());
        if resp.status != OutcomeStatus::Applied {
            return (
                false,
                format!(
                    "Failed to apply live-ops overlay '{}'.",
                    overlay.metadata_or("title", &overlay.id)
                ),
            );
        }
        self.active_overlay_ids.insert(overlay.id.clone());
        self.inspect(tick);
        (
            true,
            overlay
                .metadata_or("appliedMessage", "Live-ops overlay applied.")
                .to_string(),
        )
    }

    pub fn create_checkpoint_snapshot(&mut self) -> Result<Sha256Digest, String> {
        let tick = self.display_tick;
        let resp = self.dispatch(tick, QueueCommandPayload::CreateSnapshot);
        match resp.payload {
            ResponsePayload::ControlAck {
                snapshot_digest: Some(digest),
                ..
            } if resp.status == OutcomeStatus::Applied => {
                self.last_snapshot_digest = Some(digest);
                Ok(digest)
            }
            _ => Err("Failed to create snapshot.".to_string()),
        }
    }

    pub fn export_portable_replay_archive(&self) -> Vec<u8> {
        let mut by_digest: BTreeMap<Sha256Digest, BundledArtifact> = self.imported_artifacts.clone();
        for artifact in self.catalog.inner.build_bundled_artifacts() {
            by_digest.insert(artifact.digest, artifact);
        }
        let artifacts: Vec<BundledArtifact> = by_digest.into_values().collect();
        WireCodec::encode_command_queue(&self.recorded_commands, Some(&artifacts))
    }

    pub fn load_portable_replay_archive(&mut self, archive_bytes: &[u8]) -> Result<(), String> {
        let decoded = WireCodec::decode_command_queue(archive_bytes, MAX_ARENA_NODES)
            .map_err(|e| format!("Invalid replay archive: {e}"))?;
        self.reset_sequencer();

        for artifact in &decoded.bundled_artifacts {
            self.imported_artifacts.insert(artifact.digest, artifact.clone());
        }
        self.sequencer
            .artifact_store_mut()
            .import_bundled_artifacts(&decoded.bundled_artifacts, true)
            .map_err(|e| format!("Failed to import bundled artifacts: {e}"))?;

        for cmd in &decoded.commands {
            self.display_tick = cmd.logical_tick;
            let resp = self.execute_and_record(cmd.clone());
            if let Some(error) = self.model_error.take() {
                self.reset_sequencer();
                return Err(format!(
                    "Failed to replay saved command #{} ({}): {error}",
                    cmd.sequence,
                    describe_command(&cmd.command)
                ));
            }
            if self.sequencer.state() == SequencerState::Faulted {
                let detail = describe_response(&resp);
                self.reset_sequencer();
                return Err(format!(
                    "Failed to replay saved command #{} ({}): {detail}",
                    cmd.sequence,
                    describe_command(&cmd.command)
                ));
            }
        }

        if self.sequencer.state() != SequencerState::Active {
            let state = self.sequencer.state();
            self.reset_sequencer();
            return Err(format!(
                "Replayed archive did not reach Active sequencer state (state={state:?})."
            ));
        }

        if let Some(active) = self.sequencer.active_logic_digest() {
            if active != self.catalog.logic_digest() {
                let tick = self.display_tick;
                let resp = self.dispatch(
                    tick,
                    QueueCommandPayload::UpgradeLogic {
                        target_logic_digest: self.catalog.logic_digest(),
                        migration_params: StructuredValue::empty(),
                    },
                );
                if resp.status != OutcomeStatus::Applied {
                    let detail = describe_response(&resp);
                    self.reset_sequencer();
                    return Err(format!("Failed to migrate saved session to current game logic: {detail}"));
                }
                // The upgrade is an in-band command and returns only an ack; refresh the view.
                self.inspect(tick);
            }
        }

        // Do not append a GameInspect here: the archive already ends with the command whose
        // response held the recorded view, and replaying the exact command stream must reproduce
        // the original transcript digest.
        Ok(())
    }

    /// Replays a compact server upload against this session's trusted catalog. Bundled artifacts
    /// are rejected: the server must resolve every digest from its own catalog.
    pub fn load_server_upload(&mut self, upload: &[u8]) -> Result<(), String> {
        let decoded = WireCodec::decode_command_queue(upload, MAX_ARENA_NODES)
            .map_err(|e| format!("Invalid server upload: {e}"))?;
        if !decoded.bundled_artifacts.is_empty() {
            return Err(format!(
                "A server upload must not bundle artifacts (found {}).",
                decoded.bundled_artifacts.len()
            ));
        }
        self.reset_sequencer();
        for cmd in &decoded.commands {
            self.display_tick = cmd.logical_tick;
            let resp = self.execute_and_record(cmd.clone());
            if let Some(error) = self.model_error.take() {
                self.reset_sequencer();
                return Err(format!(
                    "Failed to replay upload command #{} ({}): {error}",
                    cmd.sequence,
                    describe_command(&cmd.command)
                ));
            }
            if self.sequencer.state() == SequencerState::Faulted {
                let detail = describe_response(&resp);
                self.reset_sequencer();
                return Err(format!(
                    "Failed to replay upload command #{} ({}): {detail}",
                    cmd.sequence,
                    describe_command(&cmd.command)
                ));
            }
        }
        if self.sequencer.state() != SequencerState::Active {
            let state = self.sequencer.state();
            self.reset_sequencer();
            return Err(format!(
                "Upload did not reach Active sequencer state (state={state:?})."
            ));
        }
        Ok(())
    }

    pub fn validate_session_on_authoritative_server(&self) -> Result<ServerValidationReport, String> {
        let upload = self.export_server_upload();
        let decoded = WireCodec::decode_command_queue(&upload, MAX_ARENA_NODES)
            .map_err(|e| format!("Server could not decode upload: {e}"))?;

        let mut server_store = self.catalog.create_trusted_artifact_store();
        if !self.imported_artifacts.is_empty() {
            let imported: Vec<BundledArtifact> = self.imported_artifacts.values().cloned().collect();
            server_store
                .import_bundled_artifacts(&imported, true)
                .map_err(|e| format!("Server failed to import archived artifacts: {e}"))?;
        }
        let mut server = Sequencer::new(
            server_store,
            self.sandbox_factory.clone(),
            sequencer_options(),
        );

        let started = Instant::now();
        let server_responses = server.process_queue(&decoded.commands);
        let elapsed = started.elapsed();
        let server_steps: usize = server_responses.iter().map(|r| r.scheduled_steps.len()).sum();
        let autonomous_events: usize = server_responses
            .iter()
            .map(|r| r.scheduled_steps.iter().map(|s| s.events.len()).sum::<usize>())
            .sum();
        let client_transcript = self.rolling_transcript_digest();
        let server_transcript = server.rolling_transcript_digest();
        let last_state = |responses: &[ResponseEnvelope]| {
            responses
                .iter()
                .rev()
                .find_map(|r| r.post_state_digest)
                .unwrap_or(Sha256Digest::ZERO)
        };
        let client_state = last_state(&self.recorded_responses);
        let server_state = last_state(&server_responses);
        let valid = server.state() == SequencerState::Active
            && client_transcript == server_transcript
            && client_state == server_state;
        let summary = if valid {
            format!(
                "VERIFIED: {} commands across {} ticks replayed in {} event jump(s) ({:.1} ms). State and transcript SHA-256 match bit-for-bit.",
                server_responses.len(),
                self.display_tick,
                server_steps,
                elapsed.as_secs_f64() * 1000.0
            )
        } else {
            format!(
                "DIVERGENCE DETECTED: Client ({}...) != Server ({}...).",
                &client_transcript.to_hex()[..12],
                &server_transcript.to_hex()[..12]
            )
        };
        Ok(ServerValidationReport {
            is_valid: valid,
            upload_bytes: upload.len(),
            commands_replayed: server_responses.len(),
            elapsed_logical_ticks: self.display_tick,
            server_event_steps: server_steps,
            autonomous_events,
            client_state_digest: client_state,
            server_state_digest: server_state,
            client_transcript_digest: client_transcript,
            server_transcript_digest: server_transcript,
            replay_duration: elapsed,
            summary,
        })
    }

    pub fn refresh(&mut self) {
        let tick = self.display_tick;
        self.inspect(tick);
    }

    fn reset_sequencer(&mut self) {
        self.recorded_commands.clear();
        self.recorded_responses.clear();
        self.activity_log.clear();
        self.event_log.clear();
        self.active_overlay_ids.clear();
        self.imported_artifacts.clear();
        self.current_view = GameView::default();
        self.total_autonomous_event_steps = 0;
        self.model_error = None;
        self.display_tick = 0;
        self.last_snapshot_digest = None;
        self.sequencer = Sequencer::new(
            self.catalog.create_trusted_artifact_store(),
            self.sandbox_factory.clone(),
            sequencer_options(),
        );
    }

    fn inspect(&mut self, tick: u64) {
        self.dispatch(tick, domain_command(&Command::GameInspect));
    }

    fn domain(&mut self, command: Command) -> (bool, String) {
        let tick = self.display_tick;
        let resp = self.dispatch(tick, domain_command(&command));
        if let Some(error) = &self.model_error {
            return (false, error.clone());
        }
        if resp.status == OutcomeStatus::Applied {
            let message = if self.current_view.action_message.is_empty() {
                "Order acknowledged.".to_string()
            } else {
                self.current_view.action_message.clone()
            };
            (true, message)
        } else {
            match &resp.payload {
                ResponsePayload::DomainRejected { rejection } => {
                    (false, format!("{} ({})", rejection.message, rejection.code))
                }
                ResponsePayload::LifecycleFault { failure, .. } => {
                    (false, format!("Lifecycle fault: {}", failure.message))
                }
                _ => (false, format!("Execution fault: {:?}", resp.status)),
            }
        }
    }

    fn dispatch(&mut self, tick: u64, payload: QueueCommandPayload) -> ResponseEnvelope {
        let envelope = CommandEnvelope {
            sequence: self.sequencer.expected_sequence(),
            logical_tick: tick,
            command: payload,
        };
        self.execute_and_record(envelope)
    }

    fn execute_and_record(&mut self, envelope: CommandEnvelope) -> ResponseEnvelope {
        let response = self.sequencer.process_command(&envelope);
        self.total_autonomous_event_steps += response.scheduled_steps.len();

        if response.status == OutcomeStatus::Applied {
            if let ResponsePayload::DomainApplied { response: view, .. } = &response.payload {
                match GameView::decode(view) {
                    Ok(game) => self.current_view = game,
                    Err(err) => {
                        self.model_error = Some(format!(
                            "the guest returned a game view that does not match model/boswars.wit: {err}"
                        ));
                    }
                }
            }
        }

        if let QueueCommandPayload::LoadStaticData { content_digest, .. } = &envelope.command {
            if let Some(overlay) = self.catalog.inner.find_overlay_by_digest(*content_digest) {
                self.active_overlay_ids.insert(overlay.id.clone());
            }
        }

        self.collect_events(&response);
        self.activity_log.push(QueueActivityEntry {
            sequence: envelope.sequence,
            tick: envelope.logical_tick,
            command_summary: describe_command(&envelope.command),
            status: response.status,
            detail: describe_response(&response),
            stepped_events: response.scheduled_steps.len(),
            next_event_tick: response.next_event_tick,
        });
        if self.activity_log.len() > 2_000 {
            let excess = self.activity_log.len() - 2_000;
            self.activity_log.drain(0..excess);
        }
        self.recorded_commands.push(envelope);
        self.recorded_responses.push(response.clone());
        response
    }

    fn collect_events(&mut self, response: &ResponseEnvelope) {
        let events = response
            .scheduled_steps
            .iter()
            .flat_map(|s| s.events.iter())
            .chain(event_list(response));
        for event in events {
            if let Ok(event) = Event::decode(&event.event_kind, &event.payload) {
                if let Some(message) = event_log_message(&event) {
                    self.event_log.push(message);
                }
            }
        }
        if self.event_log.len() > 120 {
            let excess = self.event_log.len() - 120;
            self.event_log.drain(0..excess);
        }
    }
}

fn event_list(response: &ResponseEnvelope) -> impl Iterator<Item = &wasm_game_queue_runtime::protocol::DomainEvent> {
    match &response.payload {
        ResponsePayload::DomainApplied { events, .. } => events.iter(),
        _ => [].iter(),
    }
}

fn event_log_message(event: &Event) -> Option<String> {
    Some(match event {
        Event::Notice(e) => e.message.clone(),
        Event::Combat(e) => {
            if e.killed {
                e.message.clone()
            } else {
                return None;
            }
        }
        Event::ConstructionComplete(e) => e.message.clone(),
        Event::UnitReady(e) => e.message.clone(),
        Event::Deposit(e) => e.message.clone(),
        Event::Wave(e) => e.message.clone(),
        Event::Destroyed(e) => e.message.clone(),
        Event::GameOver(e) => e.message.clone(),
    })
}

fn extract_notes(response: &ResponseEnvelope) -> Vec<String> {
    response
        .scheduled_steps
        .iter()
        .flat_map(|s| s.events.iter())
        .filter_map(|ev| Event::decode(&ev.event_kind, &ev.payload).ok())
        .filter_map(|event| match event {
            Event::Wave(e) => Some(e.message),
            Event::GameOver(e) => Some(e.message),
            Event::ConstructionComplete(e) => Some(e.message),
            Event::UnitReady(e) => Some(e.message),
            Event::Destroyed(e) if e.kind == "building" => Some(e.message),
            _ => None,
        })
        .filter(|m| !m.is_empty())
        .collect()
}

fn domain_command(command: &Command) -> QueueCommandPayload {
    QueueCommandPayload::DomainCommand {
        actor_id: Some(ACTOR_ID.to_string()),
        command_kind: command.kind().to_string(),
        payload: command.payload(),
    }
}

fn short_hex(digest: Sha256Digest, len: usize) -> String {
    digest.to_hex()[..len].to_string()
}

pub fn describe_command(cmd: &QueueCommandPayload) -> String {
    match cmd {
        QueueCommandPayload::InitSession {
            session_id,
            initial_seed,
            ..
        } => format!("InitSession(\"{session_id}\", seed={initial_seed})"),
        QueueCommandPayload::LoadLogic { logic_digest } => {
            format!("LoadLogic({}...)", short_hex(*logic_digest, 10))
        }
        QueueCommandPayload::LoadStaticData { namespace, mode, .. } => {
            format!("LoadStaticData(\"{namespace}\", {mode:?})")
        }
        QueueCommandPayload::RemoveStaticData { namespace } => {
            format!("RemoveStaticData(\"{namespace}\")")
        }
        QueueCommandPayload::DomainCommand { command_kind, .. } => format!("Domain(\"{command_kind}\")"),
        QueueCommandPayload::AdvanceClock => "AdvanceClock".to_string(),
        QueueCommandPayload::UpgradeLogic { target_logic_digest, .. } => {
            format!("UpgradeLogic({}...)", short_hex(*target_logic_digest, 10))
        }
        QueueCommandPayload::CreateSnapshot => "CreateSnapshot".to_string(),
        QueueCommandPayload::RestoreSnapshot { snapshot_digest } => {
            format!("RestoreSnapshot({}...)", short_hex(*snapshot_digest, 10))
        }
        QueueCommandPayload::AssertStateHash { .. } => "AssertStateHash".to_string(),
    }
}

pub fn describe_response(resp: &ResponseEnvelope) -> String {
    match &resp.payload {
        ResponsePayload::ControlAck {
            snapshot_digest: Some(snap),
            ..
        } => format!("Snapshot {}...", short_hex(*snap, 12)),
        ResponsePayload::ControlAck {
            acknowledged_command, ..
        } => format!("Ack {acknowledged_command:?}"),
        ResponsePayload::DomainApplied { events, .. } => format!("{} event(s)", events.len()),
        ResponsePayload::DomainRejected { rejection } => {
            format!("{}: {}", rejection.code, rejection.message)
        }
        ResponsePayload::LifecycleFault { failure, .. } => {
            format!("{}: {}", failure.code, failure.message)
        }
        ResponsePayload::TrapFault { trap_code, .. } => format!("Trap: {trap_code:?}"),
    }
}
