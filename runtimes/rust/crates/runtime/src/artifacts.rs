use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;
use wasm_game_queue_protocol::{
    BundledArtifact, BundledArtifactKind, CanonicalHasher, CatalogSignature, DataLoadMode,
    HmacKeyRing, LifecycleFailure, QueueCommandPayload, SemVer, Sha256Digest, SignatureError,
    SnapshotEnvelope, StaticDataPack, StructuredValue, WireCodec, WireFormatError,
};

/// Content-addressed artifact resolver and catalog policy verifier for WASM logic components,
/// static data packs, and checkpoint snapshots.
pub trait ArtifactStore {
    fn resolve_logic_component(&self, digest: Sha256Digest) -> Result<Vec<u8>, LifecycleFailure>;
    fn resolve_static_data(
        &self,
        digest: Sha256Digest,
    ) -> Result<StructuredValue, LifecycleFailure>;
    fn resolve_snapshot(&self, digest: Sha256Digest) -> Result<SnapshotEnvelope, LifecycleFailure>;
    fn store_snapshot(&mut self, snapshot: SnapshotEnvelope) -> Result<(), String>;
}

/// In-memory content-addressed store (`SHA-256`) supporting both server-enforced GaaS catalog
/// allowlists and self-contained replay archive bundles.
#[derive(Clone, Debug, Default)]
pub struct ContentAddressedArtifactStore {
    components: HashMap<Sha256Digest, Vec<u8>>,
    static_data: HashMap<Sha256Digest, StructuredValue>,
    snapshots: HashMap<Sha256Digest, SnapshotEnvelope>,
    trusted_catalog: HashSet<Sha256Digest>,
    enforce_trusted_catalog: bool,
}

impl ContentAddressedArtifactStore {
    pub fn new(enforce_trusted_catalog: bool) -> Self {
        Self {
            enforce_trusted_catalog,
            ..Self::default()
        }
    }

    pub fn enforce_trusted_catalog(&self) -> bool {
        self.enforce_trusted_catalog
    }

    pub fn register_logic_component(
        &mut self,
        wasm_bytes: Vec<u8>,
        mark_trusted: bool,
    ) -> Sha256Digest {
        let digest = CanonicalHasher::hash_wasm_bytes(&wasm_bytes);
        self.components.insert(digest, wasm_bytes);
        if mark_trusted {
            self.trusted_catalog.insert(digest);
        }
        digest
    }

    pub fn register_static_data(
        &mut self,
        payload: StructuredValue,
        mark_trusted: bool,
    ) -> Result<Sha256Digest, String> {
        payload
            .validate_canonical(65_536)
            .map_err(|e| e.to_string())?;
        let digest = CanonicalHasher::hash_structured_value(&payload);
        self.static_data.insert(digest, payload);
        if mark_trusted {
            self.trusted_catalog.insert(digest);
        }
        Ok(digest)
    }

    pub fn allowlist_digest(&mut self, digest: Sha256Digest) {
        self.trusted_catalog.insert(digest);
    }

    pub fn import_bundled_artifacts(
        &mut self,
        artifacts: &[BundledArtifact],
        mark_trusted: bool,
    ) -> Result<(), WireFormatError> {
        for artifact in artifacts {
            match artifact.kind {
                BundledArtifactKind::WasmComponent => {
                    let actual = CanonicalHasher::hash_wasm_bytes(&artifact.payload_bytes);
                    if actual != artifact.digest {
                        return Err(WireFormatError(format!(
                            "Bundled WASM component digest mismatch: expected {}, computed {actual}.",
                            artifact.digest
                        )));
                    }
                    self.components
                        .insert(actual, artifact.payload_bytes.clone());
                    if mark_trusted {
                        self.trusted_catalog.insert(actual);
                    }
                }
                BundledArtifactKind::StaticDataValue => {
                    let val = WireCodec::decode_structured_value_payload(
                        &artifact.payload_bytes,
                        65_536,
                    )?;
                    let actual = CanonicalHasher::hash_structured_value(&val);
                    if actual != artifact.digest {
                        return Err(WireFormatError(format!(
                            "Bundled static data digest mismatch: expected {}, computed {actual}.",
                            artifact.digest
                        )));
                    }
                    self.static_data.insert(actual, val);
                    if mark_trusted {
                        self.trusted_catalog.insert(actual);
                    }
                }
                BundledArtifactKind::Snapshot => {
                    let snap = WireCodec::decode_snapshot(&artifact.payload_bytes)?;
                    if snap.snapshot_digest != artifact.digest {
                        return Err(WireFormatError(format!(
                            "Bundled snapshot digest mismatch: expected {}, computed {}.",
                            artifact.digest, snap.snapshot_digest
                        )));
                    }
                    self.snapshots.insert(snap.snapshot_digest, snap);
                }
            }
        }
        Ok(())
    }
}

impl ArtifactStore for ContentAddressedArtifactStore {
    fn resolve_logic_component(&self, digest: Sha256Digest) -> Result<Vec<u8>, LifecycleFailure> {
        if self.enforce_trusted_catalog && !self.trusted_catalog.contains(&digest) {
            return Err(LifecycleFailure::new(
                "UntrustedLogicDigest",
                format!("Logic digest {digest} is not in the trusted catalog."),
            ));
        }
        self.components.get(&digest).cloned().ok_or_else(|| {
            LifecycleFailure::new(
                "MissingLogicArtifact",
                format!("Logic component {digest} was not found."),
            )
        })
    }

    fn resolve_static_data(
        &self,
        digest: Sha256Digest,
    ) -> Result<StructuredValue, LifecycleFailure> {
        if self.enforce_trusted_catalog && !self.trusted_catalog.contains(&digest) {
            return Err(LifecycleFailure::new(
                "UntrustedStaticDataDigest",
                format!("Static data digest {digest} is not in the trusted catalog."),
            ));
        }
        self.static_data.get(&digest).cloned().ok_or_else(|| {
            LifecycleFailure::new(
                "MissingStaticDataArtifact",
                format!("Static data pack {digest} was not found."),
            )
        })
    }

    fn resolve_snapshot(&self, digest: Sha256Digest) -> Result<SnapshotEnvelope, LifecycleFailure> {
        self.snapshots.get(&digest).cloned().ok_or_else(|| {
            LifecycleFailure::new(
                "MissingSnapshotArtifact",
                format!("Snapshot {digest} was not found."),
            )
        })
    }

    fn store_snapshot(&mut self, snapshot: SnapshotEnvelope) -> Result<(), String> {
        let computed = CanonicalHasher::compute_snapshot_digest(
            &snapshot.session_id,
            snapshot.sequence,
            snapshot.logical_tick,
            snapshot.next_event_tick,
            &snapshot.execution_profile,
            snapshot.rolling_transcript_digest,
            snapshot.logic_digest,
            snapshot.logic_version,
            &snapshot.static_data_manifest,
            &snapshot.guest_snapshot,
        );
        if computed != snapshot.snapshot_digest {
            return Err(format!(
                "Snapshot digest mismatch: expected {computed}, got {}.",
                snapshot.snapshot_digest
            ));
        }
        self.snapshots.insert(snapshot.snapshot_digest, snapshot);
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum CatalogError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Wire format error: {0}")]
    Wire(#[from] WireFormatError),
    #[error("{0}")]
    InvalidData(String),
    #[error("Catalog signature rejected: {0}")]
    Signature(#[from] SignatureError),
}

/// Verified WebAssembly logic component artifact loaded from an `ArtifactCatalog`.
#[derive(Clone, Debug)]
pub struct CatalogLogicArtifact {
    pub relative_file: String,
    pub digest: Sha256Digest,
    pub wasm_bytes: Vec<u8>,
}

/// Verified canonical `StructuredValue` static data pack loaded from an `ArtifactCatalog`.
#[derive(Clone, Debug)]
pub struct CatalogStaticDataPack {
    pub id: String,
    pub namespace: String,
    pub schema_version: SemVer,
    pub mode: DataLoadMode,
    pub relative_file: String,
    pub digest: Sha256Digest,
    pub encoded_payload_bytes: Vec<u8>,
    pub payload: StructuredValue,
    pub metadata: BTreeMap<String, String>,
}

impl CatalogStaticDataPack {
    pub fn metadata_or<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.metadata
            .get(key)
            .map(|s| s.as_str())
            .unwrap_or(fallback)
    }

    pub fn to_load_command(&self) -> QueueCommandPayload {
        QueueCommandPayload::LoadStaticData {
            namespace: self.namespace.clone(),
            schema_version: self.schema_version,
            content_digest: self.digest,
            mode: self.mode,
        }
    }

    pub fn to_static_data_pack(&self) -> StaticDataPack {
        StaticDataPack {
            namespace: self.namespace.clone(),
            schema_version: self.schema_version,
            content_digest: self.digest,
            mode: self.mode,
            payload: self.payload.clone(),
        }
    }
}

/// Game-agnostic host catalog loader that reads `catalog.json` together with its referenced
/// `.wasm` component and canonical `.wgqv` static data packs, verifying every SHA-256 digest
/// and canonical `StructuredValue` invariant.
#[derive(Clone, Debug)]
pub struct ArtifactCatalog {
    pub game_id: String,
    pub logic: CatalogLogicArtifact,
    pub bootstrap_packs: Vec<CatalogStaticDataPack>,
    pub live_ops_overlays: Vec<CatalogStaticDataPack>,
    all_packs: Vec<CatalogStaticDataPack>,
    packs_by_id: HashMap<String, usize>,
    packs_by_digest: HashMap<Sha256Digest, usize>,
    packs_by_namespace: BTreeMap<String, Vec<usize>>,
}

impl ArtifactCatalog {
    pub const DEFAULT_MANIFEST_FILE: &'static str = "catalog.json";
    /// Suffix of the detached signature next to a manifest (catalog.json.sig).
    pub const SIGNATURE_SUFFIX: &'static str = ".sig";

    /// Signs the exact bytes of a catalog manifest; write the result to
    /// <manifest> + [Self::SIGNATURE_SUFFIX].
    pub fn sign_manifest(
        keys: &HmacKeyRing,
        manifest_bytes: &[u8],
        issued_at_unix_ms: u64,
    ) -> Result<Vec<u8>, CatalogError> {
        let root: serde_json::Value = serde_json::from_slice(manifest_bytes)?;
        let game_id = root.get("gameId").and_then(|v| v.as_str()).ok_or_else(|| {
            CatalogError::InvalidData("Catalog manifest missing 'gameId'.".into())
        })?;
        Ok(keys.sign_catalog(&CatalogSignature::for_manifest(
            game_id,
            manifest_bytes,
            issued_at_unix_ms,
        )))
    }

    /// Like [Self::load], but first checks the manifest against its HMAC signature
    /// (<manifest_file>.sig), so only catalogs published by a holder of the key are trusted.
    pub fn load_signed<F>(
        mut fetch_bytes: F,
        manifest_file: &str,
        max_arena_nodes: u32,
        keys: &HmacKeyRing,
    ) -> Result<Self, CatalogError>
    where
        F: FnMut(&str) -> Result<Vec<u8>, CatalogError>,
    {
        let manifest_bytes = fetch_bytes(manifest_file)?;
        let signature_record = fetch_bytes(&format!("{manifest_file}{}", Self::SIGNATURE_SUFFIX))?;
        let signature = keys.verify_catalog(&signature_record)?;
        if signature.manifest_digest != Sha256Digest::compute(&manifest_bytes) {
            return Err(CatalogError::InvalidData(format!(
                "Catalog manifest '{manifest_file}' does not match its signature."
            )));
        }
        let catalog = Self::load(
            |path| {
                if path == manifest_file {
                    Ok(manifest_bytes.clone())
                } else {
                    fetch_bytes(path)
                }
            },
            manifest_file,
            max_arena_nodes,
        )?;
        if catalog.game_id != signature.game_id {
            return Err(CatalogError::InvalidData(format!(
                "Catalog game id '{}' does not match its signature ('{}').",
                catalog.game_id, signature.game_id
            )));
        }
        Ok(catalog)
    }

    pub fn load_from_directory_signed(
        artifacts_dir: impl AsRef<Path>,
        keys: &HmacKeyRing,
    ) -> Result<Self, CatalogError> {
        let root = fs::canonicalize(artifacts_dir.as_ref())?;
        Self::load_signed(
            |rel_path| read_safe_relative_file(&root, rel_path),
            Self::DEFAULT_MANIFEST_FILE,
            65_536,
            keys,
        )
    }

    pub fn load_from_directory(artifacts_dir: impl AsRef<Path>) -> Result<Self, CatalogError> {
        Self::load_from_directory_with_manifest(artifacts_dir, Self::DEFAULT_MANIFEST_FILE, 65_536)
    }

    pub fn load_from_directory_with_manifest(
        artifacts_dir: impl AsRef<Path>,
        manifest_file: &str,
        max_arena_nodes: u32,
    ) -> Result<Self, CatalogError> {
        let root = fs::canonicalize(artifacts_dir.as_ref())?;
        if !root.is_dir() {
            return Err(CatalogError::InvalidData(format!(
                "Artifact catalog path '{}' is not a directory.",
                root.display()
            )));
        }

        Self::load(
            |rel_path| read_safe_relative_file(&root, rel_path),
            manifest_file,
            max_arena_nodes,
        )
    }

    pub fn load<F>(
        mut fetch_bytes: F,
        manifest_file: &str,
        max_arena_nodes: u32,
    ) -> Result<Self, CatalogError>
    where
        F: FnMut(&str) -> Result<Vec<u8>, CatalogError>,
    {
        let manifest_bytes = fetch_bytes(manifest_file)?;
        let root: serde_json::Value = serde_json::from_slice(&manifest_bytes)?;
        let obj = root.as_object().ok_or_else(|| {
            CatalogError::InvalidData("Catalog manifest root must be a JSON object.".into())
        })?;

        let game_id = require_str(obj, "gameId", "catalog manifest")?;

        let logic_obj = obj
            .get("logic")
            .and_then(|v| v.as_object())
            .ok_or_else(|| {
                CatalogError::InvalidData("Catalog manifest missing 'logic' object.".into())
            })?;
        let logic_file = require_str(logic_obj, "file", "logic")?;
        let expected_logic_digest =
            parse_digest(&require_str(logic_obj, "sha256", "logic")?, "logic.sha256")?;
        let wasm_bytes = fetch_bytes(&logic_file)?;
        let actual_logic_digest = CanonicalHasher::hash_wasm_bytes(&wasm_bytes);
        if actual_logic_digest != expected_logic_digest {
            return Err(CatalogError::InvalidData(format!(
                "WASM logic digest mismatch for '{logic_file}': catalog expected {expected_logic_digest}, computed {actual_logic_digest}."
            )));
        }

        let logic = CatalogLogicArtifact {
            relative_file: logic_file,
            digest: actual_logic_digest,
            wasm_bytes,
        };

        let bootstrap_packs = match obj.get("bootstrapPacks") {
            Some(val) => {
                parse_pack_array(val, "bootstrapPacks", &mut fetch_bytes, max_arena_nodes)?
            }
            None => Vec::new(),
        };

        let live_ops_overlays = match obj.get("liveOpsOverlays") {
            Some(val) => {
                parse_pack_array(val, "liveOpsOverlays", &mut fetch_bytes, max_arena_nodes)?
            }
            None => Vec::new(),
        };

        let mut all_packs = Vec::with_capacity(bootstrap_packs.len() + live_ops_overlays.len());
        all_packs.extend(bootstrap_packs.iter().cloned());
        all_packs.extend(live_ops_overlays.iter().cloned());

        let mut packs_by_id = HashMap::with_capacity(all_packs.len());
        let mut packs_by_digest = HashMap::with_capacity(all_packs.len());
        let mut packs_by_namespace: BTreeMap<String, Vec<usize>> = BTreeMap::new();

        for (idx, pack) in all_packs.iter().enumerate() {
            if packs_by_id.insert(pack.id.clone(), idx).is_some() {
                return Err(CatalogError::InvalidData(format!(
                    "Duplicate static data pack id '{}' in catalog manifest.",
                    pack.id
                )));
            }
            packs_by_digest.insert(pack.digest, idx);
            packs_by_namespace
                .entry(pack.namespace.clone())
                .or_default()
                .push(idx);
        }

        Ok(Self {
            game_id,
            logic,
            bootstrap_packs,
            live_ops_overlays,
            all_packs,
            packs_by_id,
            packs_by_digest,
            packs_by_namespace,
        })
    }

    pub fn all_static_data_packs(&self) -> &[CatalogStaticDataPack] {
        &self.all_packs
    }

    pub fn namespaces(&self) -> Vec<String> {
        self.packs_by_namespace.keys().cloned().collect()
    }

    pub fn has_namespace(&self, namespace: &str) -> bool {
        self.packs_by_namespace.contains_key(namespace)
    }

    pub fn static_data_packs(&self, namespace: &str) -> Vec<&CatalogStaticDataPack> {
        self.packs_by_namespace
            .get(namespace)
            .map(|indices| indices.iter().map(|&i| &self.all_packs[i]).collect())
            .unwrap_or_default()
    }

    pub fn bootstrap_packs_for(&self, namespace: &str) -> Vec<&CatalogStaticDataPack> {
        self.bootstrap_packs
            .iter()
            .filter(|p| p.namespace == namespace)
            .collect()
    }

    pub fn live_ops_overlays_for(&self, namespace: &str) -> Vec<&CatalogStaticDataPack> {
        self.live_ops_overlays
            .iter()
            .filter(|p| p.namespace == namespace)
            .collect()
    }

    pub fn find_pack_by_id(&self, pack_id: &str) -> Option<&CatalogStaticDataPack> {
        self.packs_by_id.get(pack_id).map(|&i| &self.all_packs[i])
    }

    pub fn find_overlay_by_id(&self, overlay_id: &str) -> Option<&CatalogStaticDataPack> {
        self.live_ops_overlays.iter().find(|o| o.id == overlay_id)
    }

    pub fn find_pack_by_digest(&self, digest: Sha256Digest) -> Option<&CatalogStaticDataPack> {
        self.packs_by_digest
            .get(&digest)
            .map(|&i| &self.all_packs[i])
    }

    pub fn find_overlay_by_digest(&self, digest: Sha256Digest) -> Option<&CatalogStaticDataPack> {
        self.live_ops_overlays.iter().find(|o| o.digest == digest)
    }

    pub fn create_artifact_store(
        &self,
        enforce_trusted_catalog: bool,
        mark_trusted: bool,
    ) -> ContentAddressedArtifactStore {
        let mut store = ContentAddressedArtifactStore::new(enforce_trusted_catalog);
        self.register_into(&mut store, mark_trusted);
        store
    }

    pub fn register_into(&self, store: &mut ContentAddressedArtifactStore, mark_trusted: bool) {
        let reg_logic = store.register_logic_component(self.logic.wasm_bytes.clone(), mark_trusted);
        assert_eq!(reg_logic, self.logic.digest);

        for pack in &self.all_packs {
            let reg_pack = store
                .register_static_data(pack.payload.clone(), mark_trusted)
                .expect("Verified catalog pack must be canonical");
            assert_eq!(reg_pack, pack.digest);
        }
    }

    pub fn create_bootstrap_static_data_commands(&self) -> Vec<QueueCommandPayload> {
        self.bootstrap_packs
            .iter()
            .map(|p| p.to_load_command())
            .collect()
    }

    pub fn build_bundled_artifacts(&self) -> Vec<BundledArtifact> {
        let mut out = Vec::with_capacity(1 + self.all_packs.len());
        out.push(BundledArtifact {
            kind: BundledArtifactKind::WasmComponent,
            digest: self.logic.digest,
            payload_bytes: self.logic.wasm_bytes.clone(),
        });
        for pack in &self.all_packs {
            out.push(BundledArtifact {
                kind: BundledArtifactKind::StaticDataValue,
                digest: pack.digest,
                payload_bytes: pack.encoded_payload_bytes.clone(),
            });
        }
        out
    }
}

fn parse_pack_array<F>(
    val: &serde_json::Value,
    section_name: &str,
    fetch_bytes: &mut F,
    max_arena_nodes: u32,
) -> Result<Vec<CatalogStaticDataPack>, CatalogError>
where
    F: FnMut(&str) -> Result<Vec<u8>, CatalogError>,
{
    let arr = val.as_array().ok_or_else(|| {
        CatalogError::InvalidData(format!(
            "Catalog section '{section_name}' must be a JSON array."
        ))
    })?;

    let reserved = [
        "id",
        "namespace",
        "schemaVersion",
        "mode",
        "file",
        "sha256",
        "metadata",
    ];

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object().ok_or_else(|| {
            CatalogError::InvalidData(format!(
                "Catalog section '{section_name}' entries must be JSON objects."
            ))
        })?;

        let id = require_str(obj, "id", section_name)?;
        let namespace = require_str(obj, "namespace", &id)?;
        let schema_version = SemVer::parse(&require_str(obj, "schemaVersion", &id)?)
            .map_err(CatalogError::InvalidData)?;
        let mode = DataLoadMode::parse(&require_str(obj, "mode", &id)?)
            .map_err(CatalogError::InvalidData)?;
        let relative_file = require_str(obj, "file", &id)?;
        let expected_digest =
            parse_digest(&require_str(obj, "sha256", &id)?, &format!("{id}.sha256"))?;

        let mut metadata = BTreeMap::new();
        for (k, v) in obj {
            if k == "metadata" {
                if let Some(meta_obj) = v.as_object() {
                    for (mk, mv) in meta_obj {
                        if let Some(ms) = mv.as_str() {
                            metadata.insert(mk.clone(), ms.to_string());
                        }
                    }
                }
            } else if !reserved.contains(&k.as_str()) {
                if let Some(s) = v.as_str() {
                    metadata.insert(k.clone(), s.to_string());
                }
            }
        }

        let encoded_payload_bytes = fetch_bytes(&relative_file)?;
        let payload =
            WireCodec::decode_structured_value_payload(&encoded_payload_bytes, max_arena_nodes)?;
        let actual_digest = CanonicalHasher::hash_structured_value(&payload);
        if actual_digest != expected_digest {
            return Err(CatalogError::InvalidData(format!(
                "Static data pack '{id}' digest mismatch for '{relative_file}': catalog expected {expected_digest}, computed {actual_digest}."
            )));
        }

        out.push(CatalogStaticDataPack {
            id,
            namespace,
            schema_version,
            mode,
            relative_file,
            digest: actual_digest,
            encoded_payload_bytes,
            payload,
            metadata,
        });
    }

    Ok(out)
}

fn read_safe_relative_file(root: &Path, relative_path: &str) -> Result<Vec<u8>, CatalogError> {
    if relative_path.trim().is_empty() {
        return Err(CatalogError::InvalidData(
            "Catalog artifact path must not be empty.".into(),
        ));
    }

    let rel = Path::new(relative_path);
    if rel.is_absolute() {
        return Err(CatalogError::InvalidData(format!(
            "Catalog artifact path '{relative_path}' must be relative."
        )));
    }

    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CatalogError::InvalidData(format!(
                    "Catalog artifact path '{relative_path}' escapes root directory '{}'.",
                    root.display()
                )));
            }
        }
    }

    let full = root.join(clean);
    let canonical = fs::canonicalize(&full).map_err(|e| {
        CatalogError::InvalidData(format!(
            "Catalog artifact file '{relative_path}' could not be opened: {e}"
        ))
    })?;
    if !canonical.starts_with(root) {
        return Err(CatalogError::InvalidData(format!(
            "Catalog artifact path '{relative_path}' escapes root directory '{}'.",
            root.display()
        )));
    }
    Ok(fs::read(canonical)?)
}

fn require_str(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    context: &str,
) -> Result<String, CatalogError> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .ok_or_else(|| {
            CatalogError::InvalidData(format!(
                "Missing required string property '{key}' in {context}."
            ))
        })
}

fn parse_digest(hex: &str, context: &str) -> Result<Sha256Digest, CatalogError> {
    Sha256Digest::parse_hex(hex).map_err(|e| {
        CatalogError::InvalidData(format!("Invalid SHA-256 digest in '{context}': {e}"))
    })
}
