use std::{env, fs, path::PathBuf};
use termfarm_data::{
    BuiltDataPack, GAME_ID, build_bootstrap_packs, build_live_ops_overlays, wire::hash_raw_bytes,
};
use wit_component::ComponentEncoder;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 {
        eprintln!("Usage: termfarm-packager <input-core.wasm> <output-artifacts-dir>");
        std::process::exit(1);
    }

    let input_core_wasm = PathBuf::from(&args[1]);
    let artifacts_dir = PathBuf::from(&args[2]);
    let output_wasm_file = "termfarm_logic.wasm";
    let output_wasm_path = artifacts_dir.join(output_wasm_file);

    let core_wasm = fs::read(&input_core_wasm)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", input_core_wasm.display()));

    let component_bytes = ComponentEncoder::default()
        .module(&core_wasm)
        .unwrap_or_else(|e| panic!("Failed to load core module {}: {e}", input_core_wasm.display()))
        .validate(true)
        .encode()
        .unwrap_or_else(|e| panic!("Failed to encode WebAssembly Component: {e}"));

    fs::create_dir_all(&artifacts_dir).expect("Failed to create artifacts directory");
    fs::write(&output_wasm_path, &component_bytes)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", output_wasm_path.display()));
    let logic_sha256 = hash_raw_bytes(&component_bytes);

    println!(
        "Encoded validated WebAssembly Component: {} ({} bytes, sha256={}…)",
        output_wasm_path.display(),
        component_bytes.len(),
        &logic_sha256[..12]
    );

    let bootstrap_packs = build_bootstrap_packs();
    let live_ops_overlays = build_live_ops_overlays();

    for pack in bootstrap_packs.iter().chain(live_ops_overlays.iter()) {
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

    let catalog_json = render_catalog_json(
        output_wasm_file,
        &logic_sha256,
        &bootstrap_packs,
        &live_ops_overlays,
    );
    let catalog_path = artifacts_dir.join("catalog.json");
    fs::write(&catalog_path, catalog_json)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", catalog_path.display()));
    println!("Wrote catalog manifest: {}", catalog_path.display());
}

fn render_catalog_json(
    logic_file: &str,
    logic_sha256: &str,
    bootstrap_packs: &[BuiltDataPack],
    live_ops_overlays: &[BuiltDataPack],
) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"gameId\": \"{}\",\n", json_escape(GAME_ID)));
    out.push_str("  \"logic\": {\n");
    out.push_str(&format!("    \"file\": \"{}\",\n", json_escape(logic_file)));
    out.push_str(&format!("    \"sha256\": \"{}\"\n", json_escape(logic_sha256)));
    out.push_str("  },\n");

    out.push_str("  \"bootstrapPacks\": [\n");
    write_pack_array(&mut out, bootstrap_packs);
    out.push_str("  ],\n");

    out.push_str("  \"liveOpsOverlays\": [\n");
    write_pack_array(&mut out, live_ops_overlays);
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}

fn write_pack_array(out: &mut String, packs: &[BuiltDataPack]) {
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
