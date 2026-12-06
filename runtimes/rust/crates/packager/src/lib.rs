//! Packages a WasmGameQueue game into an artifacts directory:
//! the logic WebAssembly Component, canonical static data packs (`.wgqv`), and `catalog.json`.
//!
//! A game's packager binary only supplies its id and packs:
//!
//! ```ignore
//! fn main() {
//!     wasm_game_queue_packager::run_from_args(&Catalog {
//!         game_id: "mygame",
//!         logic_file: "mygame_logic.wasm",
//!         bootstrap_packs: build_bootstrap_packs(),
//!         live_ops_overlays: build_live_ops_overlays(),
//!     });
//! }
//! ```

use std::{env, fs, path::Path};

use wasm_game_queue_protocol::{CanonicalHasher, StructuredValue, ValueTree, WireCodec};
use wit_component::ComponentEncoder;

pub use wasm_game_queue_protocol::DataLoadMode;

/// A static data pack with its canonical encoded payload.
pub struct DataPack {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub applied_message: &'static str,
    pub namespace: &'static str,
    pub schema_version: (u32, u32, u32),
    pub mode: DataLoadMode,
    /// Path inside the artifacts directory, using `/` separators.
    pub relative_file: &'static str,
    pub payload_bytes: Vec<u8>,
    pub sha256_hex: String,
}

/// Encodes a tree as a canonical `WGQV` payload and returns it with its `WGQ-VAL` digest (hex).
pub fn encode_payload(tree: ValueTree) -> (Vec<u8>, String) {
    encode_value(&tree.build())
}

/// Encodes a structured value as a canonical `WGQV` payload and returns it with its `WGQ-VAL` digest (hex).
pub fn encode_value(value: &StructuredValue) -> (Vec<u8>, String) {
    (
        WireCodec::encode_structured_value_payload(value),
        CanonicalHasher::hash_structured_value(value).to_hex(),
    )
}

/// Everything a game contributes to its artifacts directory.
pub struct Catalog {
    pub game_id: &'static str,
    /// File name of the logic component inside the artifacts directory.
    pub logic_file: &'static str,
    pub bootstrap_packs: Vec<DataPack>,
    pub live_ops_overlays: Vec<DataPack>,
}

/// CLI entry point: `<packager> <input-core.wasm> <output-artifacts-dir>`.
pub fn run_from_args(catalog: &Catalog) {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 {
        eprintln!("Usage: {} <input-core.wasm> <output-artifacts-dir>", args[0]);
        std::process::exit(1);
    }
    package(catalog, Path::new(&args[1]), Path::new(&args[2]));
}

/// Encodes `input_core_wasm` as a validated component and writes it, the data packs, and
/// `catalog.json` into `artifacts_dir`.
pub fn package(catalog: &Catalog, input_core_wasm: &Path, artifacts_dir: &Path) {
    let output_wasm_path = artifacts_dir.join(catalog.logic_file);

    let core_wasm = fs::read(input_core_wasm)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", input_core_wasm.display()));

    let component_bytes = ComponentEncoder::default()
        .module(&core_wasm)
        .unwrap_or_else(|e| panic!("Failed to load core module {}: {e}", input_core_wasm.display()))
        .validate(true)
        .encode()
        .unwrap_or_else(|e| panic!("Failed to encode WebAssembly Component: {e}"));

    fs::create_dir_all(artifacts_dir).expect("Failed to create artifacts directory");
    fs::write(&output_wasm_path, &component_bytes)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", output_wasm_path.display()));
    let logic_sha256 = CanonicalHasher::hash_wasm_bytes(&component_bytes).to_hex();

    println!(
        "Encoded validated WebAssembly Component: {} ({} bytes, sha256={}…)",
        output_wasm_path.display(),
        component_bytes.len(),
        &logic_sha256[..12]
    );

    for pack in catalog.bootstrap_packs.iter().chain(&catalog.live_ops_overlays) {
        let pack_path = artifacts_dir.join(pack.relative_file);
        if let Some(parent) = pack_path.parent() {
            fs::create_dir_all(parent).expect("Failed to create data artifacts directory");
        }
        fs::write(&pack_path, &pack.payload_bytes)
            .unwrap_or_else(|e| panic!("Failed to write {}: {e}", pack_path.display()));
        println!(
            "Wrote canonical static data pack: {} ({} bytes, sha256={}…)",
            pack_path.display(),
            pack.payload_bytes.len(),
            &pack.sha256_hex[..12]
        );
    }

    let catalog_path = artifacts_dir.join("catalog.json");
    fs::write(&catalog_path, render_catalog_json(catalog, &logic_sha256))
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", catalog_path.display()));
    println!("Wrote catalog manifest: {}", catalog_path.display());
}

fn render_catalog_json(catalog: &Catalog, logic_sha256: &str) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"gameId\": \"{}\",\n", json_escape(catalog.game_id)));
    out.push_str("  \"logic\": {\n");
    out.push_str(&format!("    \"file\": \"{}\",\n", json_escape(catalog.logic_file)));
    out.push_str(&format!("    \"sha256\": \"{}\"\n", json_escape(logic_sha256)));
    out.push_str("  },\n");

    out.push_str("  \"bootstrapPacks\": [\n");
    write_pack_array(&mut out, &catalog.bootstrap_packs);
    out.push_str("  ],\n");

    out.push_str("  \"liveOpsOverlays\": [\n");
    write_pack_array(&mut out, &catalog.live_ops_overlays);
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}

fn write_pack_array(out: &mut String, packs: &[DataPack]) {
    for (idx, p) in packs.iter().enumerate() {
        let (maj, min, pat) = p.schema_version;
        out.push_str("    {\n");
        out.push_str(&format!("      \"id\": \"{}\",\n", json_escape(p.id)));
        out.push_str(&format!("      \"title\": \"{}\",\n", json_escape(p.title)));
        out.push_str(&format!("      \"icon\": \"{}\",\n", json_escape(p.icon)));
        out.push_str(&format!(
            "      \"appliedMessage\": \"{}\",\n",
            json_escape(p.applied_message)
        ));
        out.push_str(&format!(
            "      \"namespace\": \"{}\",\n",
            json_escape(p.namespace)
        ));
        out.push_str(&format!("      \"schemaVersion\": \"{maj}.{min}.{pat}\",\n"));
        out.push_str(&format!("      \"mode\": \"{}\",\n", p.mode.as_str()));
        out.push_str(&format!(
            "      \"file\": \"{}\",\n",
            json_escape(p.relative_file)
        ));
        out.push_str(&format!("      \"sha256\": \"{}\"\n", json_escape(&p.sha256_hex)));
        if idx + 1 < packs.len() {
            out.push_str("    },\n");
        } else {
            out.push_str("    }\n");
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut escaped = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            c if (c as u32) < 0x20 => escaped.push_str(&format!("\\u{:04x}", c as u32)),
            c => escaped.push(c),
        }
    }
    escaped
}
