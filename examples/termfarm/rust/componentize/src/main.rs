use std::{env, fs, path::PathBuf};
use wit_component::ComponentEncoder;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() != 3 {
        eprintln!("Usage: termfarm-componentize <input-core.wasm> <output-component.wasm>");
        std::process::exit(1);
    }

    let input_path = PathBuf::from(&args[1]);
    let output_path = PathBuf::from(&args[2]);

    let core_wasm = fs::read(&input_path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {e}", input_path.display()));

    let component_bytes = ComponentEncoder::default()
        .module(&core_wasm)
        .unwrap_or_else(|e| panic!("Failed to load core module {}: {e}", input_path.display()))
        .validate(true)
        .encode()
        .unwrap_or_else(|e| panic!("Failed to encode WebAssembly Component: {e}"));

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).expect("Failed to create output directory");
    }

    fs::write(&output_path, &component_bytes)
        .unwrap_or_else(|e| panic!("Failed to write {}: {e}", output_path.display()));

    println!(
        "Encoded validated WebAssembly Component: {} ({} bytes)",
        output_path.display(),
        component_bytes.len()
    );
}
