use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use web_time::Instant;

use wasm_game_queue_runtime::protocol::{
    BundledArtifact, CommandEnvelope, ComponentDescriptor, ExecutionProfile, OutcomeStatus,
    QueueCommandPayload, ResponseEnvelope, ResponsePayload, Sha256Digest, StructuredValue,
    WireCodec,
};
use wasm_game_queue_runtime::{
    ArtifactCatalog, CatalogError, CatalogStaticDataPack, ContentAddressedArtifactStore, QueueSequencer,
    GameComponentSandboxFactory, QueueSequencerOptions, SequencerState,
};
#[cfg(feature = "wasmtime")]
use wasm_game_queue_runtime::WasmtimeComponentSandboxFactory;

use crate::model::{Command, Event, FarmHarvest, FarmPlant, FarmView, InventorySell, MarketBuy};
use crate::models::{QueueActivityEntry, ServerValidationReport};

/// The sandbox the controller runs the game logic in: Wasmtime natively, the browser's engine on the web.
pub type SharedSandboxFactory = Rc<dyn GameComponentSandboxFactory>;

type Sequencer = QueueSequencer<ContentAddressedArtifactStore, SharedSandboxFactory>;

pub const ACTOR_ID: &str = "farmer";
pub const MAX_ARENA_NODES: u32 = 65_536;

/// Default execution profile, matching the .NET `TermFarmSessionController` so that `.wgqi`
/// archives replay identically across front-ends.
pub fn execution_profile() -> ExecutionProfile {
    ExecutionProfile::default()
}

/// Presentation-friendly view over a catalog static data pack carrying optional host UI metadata
/// (`title`, `icon`, `appliedMessage`) authored in the Rust `gamelogic/data` crate.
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

/// Thin wrapper over the game-agnostic `ArtifactCatalog` loader, resolving the default
/// `examples/termfarm/artifacts/` directory.
#[derive(Clone, Debug)]
pub struct TermFarmCatalog {
    pub inner: ArtifactCatalog,
    pub artifacts_dir: PathBuf,
}

impl TermFarmCatalog {
    pub const ARTIFACTS_ENV: &'static str = "TERMFARM_ARTIFACTS";

    pub fn load(artifacts_dir: impl AsRef<Path>) -> Result<Self, String> {
        let dir = artifacts_dir.as_ref().to_path_buf();
        let inner = ArtifactCatalog::load_from_directory(&dir)
            .map_err(|e| format!("Failed to load artifact catalog from '{}': {e}", dir.display()))?;
        Ok(Self {
            inner,
            artifacts_dir: dir,
        })
    }

    /// Loads the catalog through etch_bytes(relative_path), for hosts without a file system.
    pub fn load_with<F>(fetch_bytes: F) -> Result<Self, String>
    where
        F: FnMut(&str) -> Result<Vec<u8>, CatalogError>,
    {
        let inner = ArtifactCatalog::load(fetch_bytes, ArtifactCatalog::DEFAULT_MANIFEST_FILE, MAX_ARENA_NODES)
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
                candidates.push(ancestor.join("examples").join("termfarm").join("artifacts"));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            for ancestor in cwd.ancestors() {
                candidates.push(ancestor.join("artifacts"));
                candidates.push(ancestor.join("examples").join("termfarm").join("artifacts"));
            }
        }
        // Compile-time fallback: <repo>/examples/termfarm/frontend/rust/crates/client -> <repo>/examples/termfarm/artifacts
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
        self.inner
            .find_overlay_by_id(id)
            .map(StaticDataPackArtifact::from_pack)
    }

    pub fn create_trusted_artifact_store(&self) -> ContentAddressedArtifactStore {
        self.inner.create_artifact_store(true, true)
    }
}

/// Thin game-data-free session controller connecting any Rust front-end to `QueueSequencer`
/// and the Rust-built `termfarm` catalog artifacts. Contains zero game balance data or rules.
pub struct SessionController {
    catalog: TermFarmCatalog,
    sandbox_factory: SharedSandboxFactory,
    recorded_commands: Vec<CommandEnvelope>,
    recorded_responses: Vec<ResponseEnvelope>,
    activity_log: Vec<QueueActivityEntry>,
    active_overlay_ids: BTreeSet<String>,
    imported_artifacts: BTreeMap<Sha256Digest, BundledArtifact>,
    sequencer: Sequencer,

    pub current_farm: FarmView,
    pub display_tick: u64,
    pub total_autonomous_event_steps: usize,
    /// Set when the guest returned a farm view that does not match the model (a guest built for a
    /// different model version); the session cannot continue until it is reset.
    model_error: Option<String>,
    pub last_snapshot_digest: Option<Sha256Digest>,
}

fn sequencer_options() -> QueueSequencerOptions {
    QueueSequencerOptions {
        emit_state_hash_every_command: true,
        atomic_upgrade_rollback: true,
    }
}

impl SessionController {
    /// Creates a controller running the game logic in the native Wasmtime sandbox.
    #[cfg(feature = "wasmtime")]
    pub fn new(catalog: TermFarmCatalog) -> Self {
        Self::with_sandbox_factory(catalog, Rc::new(WasmtimeComponentSandboxFactory::new()))
    }

    pub fn with_sandbox_factory(catalog: TermFarmCatalog, sandbox_factory: SharedSandboxFactory) -> Self {
        let sequencer = Sequencer::new(
            catalog.create_trusted_artifact_store(),
            sandbox_factory.clone(),
            sequencer_options(),
        );
        Self {
            catalog,
            sandbox_factory,
            recorded_commands: Vec::new(),
            recorded_responses: Vec::new(),
            activity_log: Vec::new(),
            active_overlay_ids: BTreeSet::new(),
            imported_artifacts: BTreeMap::new(),
            sequencer,
            current_farm: FarmView::default(),
            display_tick: 0,
            total_autonomous_event_steps: 0,
            model_error: None,
            last_snapshot_digest: None,
        }
    }

    #[cfg(feature = "wasmtime")]
    pub fn create_default() -> Result<Self, String> {
        Ok(Self::new(TermFarmCatalog::load_default()?))
    }

    pub fn catalog(&self) -> &TermFarmCatalog {
        &self.catalog
    }

    pub fn recorded_commands(&self) -> &[CommandEnvelope] {
        &self.recorded_commands
    }

    pub fn recorded_responses(&self) -> &[ResponseEnvelope] {
        &self.recorded_responses
    }

    pub fn activity_log(&self) -> &[QueueActivityEntry] {
        &self.activity_log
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
                initial_seed: seed,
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

    /// Advances the display tick in real time. Calls into WASM `AdvanceClock` ONLY when
    /// `display_tick >= next_event_tick`, making zero WASM calls on idle frames.
    pub fn tick_real_time(&mut self, delta_seconds: u64) -> Vec<String> {
        self.display_tick += delta_seconds;
        match self.sequencer.next_event_tick() {
            Some(due) if self.display_tick >= due => {
                let tick = self.display_tick;
                let advance = self.dispatch(tick, QueueCommandPayload::AdvanceClock);
                self.inspect(tick);
                extract_event_messages(&advance)
            }
            _ => Vec::new(),
        }
    }

    /// Fast-forwards logical time by `delta_ticks` in O(events) WASM calls.
    pub fn fast_forward(&mut self, delta_ticks: u64) -> (ResponseEnvelope, Vec<String>) {
        self.display_tick += delta_ticks;
        let tick = self.display_tick;
        let advance = self.dispatch(tick, QueueCommandPayload::AdvanceClock);
        self.inspect(tick);
        let notes = extract_event_messages(&advance);
        (advance, notes)
    }

    pub fn buy_seed(&mut self, seed_id: &str, amount: u32) -> (bool, String) {
        self.domain(MarketBuy { seed_id: seed_id.to_string(), amount: Some(amount) }.into())
    }

    pub fn plant_seed(&mut self, seed_id: &str, plot_index: Option<u32>) -> (bool, String) {
        self.domain(FarmPlant { seed_id: seed_id.to_string(), plot_index }.into())
    }

    pub fn harvest(&mut self, plot_index: Option<u32>) -> (bool, String) {
        self.domain(FarmHarvest { plot_index }.into())
    }

    pub fn sell_crops(&mut self, crop_id: Option<&str>, amount: u32) -> (bool, String) {
        let sell = match crop_id {
            Some(id) => InventorySell { crop_id: Some(id.to_string()), amount: Some(amount) },
            None => InventorySell::default(),
        };
        self.domain(sell.into())
    }

    pub fn buy_plot(&mut self) -> (bool, String) {
        self.domain(Command::FarmBuyPlot)
    }

    pub fn rotate_market_now(&mut self) -> (bool, String) {
        self.domain(Command::MarketRotate)
    }

    /// Applies a catalog-published live-ops `LoadStaticData` overlay pack in-band.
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

    /// Encodes the session's command stream plus all required artifacts (current catalog and any
    /// historical artifacts imported from a replayed archive) into a portable `WGQI` archive.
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

        // If the archive was recorded with an older logic component, deterministically upgrade
        // in-band to the current catalog component via WasmGameQueue's UpgradeLogic protocol.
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
            }
        }

        let tick = self.display_tick;
        self.inspect(tick);
        Ok(())
    }

    /// Simulates uploading only the compact `WGQI` command envelopes (referencing 32-byte SHA-256
    /// digests) to an authoritative validation server enforcing a strict trusted artifact catalog.
    pub fn validate_session_on_authoritative_server(&self) -> Result<ServerValidationReport, String> {
        let upload = WireCodec::encode_command_queue(&self.recorded_commands, None);
        let decoded = WireCodec::decode_command_queue(&upload, MAX_ARENA_NODES)
            .map_err(|e| format!("Server could not decode upload: {e}"))?;

        let mut server_store = self.catalog.create_trusted_artifact_store();
        if !self.imported_artifacts.is_empty() {
            let imported: Vec<BundledArtifact> = self.imported_artifacts.values().cloned().collect();
            server_store
                .import_bundled_artifacts(&imported, true)
                .map_err(|e| format!("Server failed to import archived artifacts: {e}"))?;
        }
        let mut server = Sequencer::new(server_store, self.sandbox_factory.clone(), sequencer_options());

        let started = Instant::now();
        let server_responses = server.process_queue(&decoded.commands);
        let elapsed = started.elapsed();

        let server_steps: usize = server_responses.iter().map(|r| r.scheduled_steps.len()).sum();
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
                "VERIFIED: {} commands across {} ticks replayed in {} event jump(s) ({:.1} ms). State & transcript SHA-256 match bit-for-bit.",
                server_responses.len(),
                self.display_tick,
                server_steps,
                elapsed.as_secs_f64() * 1000.0
            )
        } else {
            format!(
                "DIVERGENCE DETECTED: Client ({}…) != Server ({}…).",
                &client_transcript.to_hex()[..12],
                &server_transcript.to_hex()[..12]
            )
        };

        Ok(ServerValidationReport {
            is_valid: valid,
            commands_replayed: server_responses.len(),
            elapsed_logical_ticks: self.display_tick,
            server_event_steps: server_steps,
            client_state_digest: client_state,
            server_state_digest: server_state,
            client_transcript_digest: client_transcript,
            server_transcript_digest: server_transcript,
            replay_duration: elapsed,
            summary,
        })
    }

    fn reset_sequencer(&mut self) {
        self.recorded_commands.clear();
        self.recorded_responses.clear();
        self.activity_log.clear();
        self.active_overlay_ids.clear();
        self.imported_artifacts.clear();
        self.current_farm = FarmView::default();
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

    /// Re-reads the current farm view from the guest at the current display tick.
    pub fn refresh(&mut self) {
        let tick = self.display_tick;
        self.inspect(tick);
    }

    fn inspect(&mut self, tick: u64) {
        self.dispatch(tick, domain_command(&Command::FarmInspect));
    }

    fn domain(&mut self, command: Command) -> (bool, String) {
        let tick = self.display_tick;
        let resp = self.dispatch(tick, domain_command(&command));
        self.summarize_domain_outcome(&resp)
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
                match FarmView::decode(view) {
                    Ok(farm) => self.current_farm = farm,
                    Err(err) => {
                        self.model_error = Some(format!(
                            "the guest returned a farm view that does not match model/termfarm.wit (is it from a different game version?): {err}"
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

        self.activity_log.push(QueueActivityEntry {
            sequence: envelope.sequence,
            tick: envelope.logical_tick,
            command_summary: describe_command(&envelope.command),
            status: response.status,
            detail: describe_response(&response),
            stepped_events: response.scheduled_steps.len(),
            next_event_tick: response.next_event_tick,
        });
        self.recorded_commands.push(envelope);
        self.recorded_responses.push(response.clone());
        response
    }

    fn summarize_domain_outcome(&self, resp: &ResponseEnvelope) -> (bool, String) {
        if let Some(error) = &self.model_error {
            return (false, error.clone());
        }
        if resp.status == OutcomeStatus::Applied {
            let msg = &self.current_farm.action_message;
            return (true, if msg.is_empty() { "Applied.".to_string() } else { msg.clone() });
        }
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

fn domain_command(command: &Command) -> QueueCommandPayload {
    QueueCommandPayload::DomainCommand {
        actor_id: Some(ACTOR_ID.to_string()),
        command_kind: command.kind().to_string(),
        payload: command.payload(),
    }
}

fn extract_event_messages(resp: &ResponseEnvelope) -> Vec<String> {
    resp.scheduled_steps
        .iter()
        .flat_map(|step| step.events.iter())
        .filter_map(|ev| Event::decode(&ev.event_kind, &ev.payload).ok())
        .map(|event| match event {
            Event::SeedBought(e) => e.message,
            Event::MarketRotated(e) => e.message,
            Event::CropPlanted(e) => e.message,
            Event::CropHarvested(e) => e.message,
            Event::CropSold(e) => e.message,
            Event::PlotPurchased(e) => e.message,
            Event::CropMatured(e) => e.message,
        })
        .filter(|m| !m.is_empty())
        .collect()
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
            format!("LoadLogic({}…)", short_hex(*logic_digest, 10))
        }
        QueueCommandPayload::LoadStaticData { namespace, mode, .. } => {
            format!("LoadStaticData(\"{namespace}\", {mode:?})")
        }
        QueueCommandPayload::RemoveStaticData { namespace } => {
            format!("RemoveStaticData(\"{namespace}\")")
        }
        QueueCommandPayload::DomainCommand { command_kind, .. } => format!("Domain(\"{command_kind}\")"),
        QueueCommandPayload::AdvanceClock => "AdvanceClock".to_string(),
        QueueCommandPayload::UpgradeLogic {
            target_logic_digest, ..
        } => format!("UpgradeLogic({}…)", short_hex(*target_logic_digest, 10)),
        QueueCommandPayload::CreateSnapshot => "CreateSnapshot".to_string(),
        QueueCommandPayload::RestoreSnapshot { snapshot_digest } => {
            format!("RestoreSnapshot({}…)", short_hex(*snapshot_digest, 10))
        }
        QueueCommandPayload::AssertStateHash { .. } => "AssertStateHash".to_string(),
    }
}

pub fn describe_response(resp: &ResponseEnvelope) -> String {
    match &resp.payload {
        ResponsePayload::ControlAck {
            snapshot_digest: Some(snap),
            ..
        } => format!("Snapshot {}…", short_hex(*snap, 12)),
        ResponsePayload::ControlAck {
            acknowledged_command, ..
        } => format!("Ack {acknowledged_command:?}"),
        ResponsePayload::DomainApplied { events, .. } => format!("{} domain event(s)", events.len()),
        ResponsePayload::DomainRejected { rejection } => {
            format!("{}: {}", rejection.code, rejection.message)
        }
        ResponsePayload::LifecycleFault { failure, .. } => {
            format!("{}: {}", failure.code, failure.message)
        }
        ResponsePayload::TrapFault { trap_code, .. } => format!("Trap: {trap_code:?}"),
    }
}




