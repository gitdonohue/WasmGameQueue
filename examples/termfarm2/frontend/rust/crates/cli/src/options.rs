use std::path::PathBuf;

pub const DEFAULT_SEED: u64 = 20_261_129;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliOptions {
    pub save_file_path: Option<PathBuf>,
    pub start_fresh: bool,
    pub initial_seed: u64,
    pub enable_live_clock: bool,
    pub artifacts_dir: Option<PathBuf>,
}

impl CliOptions {
    pub fn default_save_file_path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("WasmGameQueue")
            .join("TermFarm2")
            .join("termfarm2-session.wgqi")
    }

    pub fn is_help_requested(args: &[String]) -> bool {
        args.iter().any(|a| matches!(a.as_str(), "-h" | "--help" | "-?"))
    }

    pub fn parse(args: &[String]) -> Self {
        let mut options = Self {
            save_file_path: Some(Self::default_save_file_path()),
            start_fresh: false,
            initial_seed: DEFAULT_SEED,
            enable_live_clock: true,
            artifacts_dir: None,
        };

        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--new" => options.start_fresh = true,
                "--no-save" => options.save_file_path = None,
                "--paused" => options.enable_live_clock = false,
                "--save" if i + 1 < args.len() => {
                    i += 1;
                    options.save_file_path = Some(PathBuf::from(&args[i]));
                }
                "--artifacts" if i + 1 < args.len() => {
                    i += 1;
                    options.artifacts_dir = Some(PathBuf::from(&args[i]));
                }
                "--seed" if i + 1 < args.len() => {
                    if let Ok(seed) = args[i + 1].parse::<u64>() {
                        options.initial_seed = seed;
                        i += 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }

        options
    }

    pub const USAGE: &'static str = "\
TermFarm2 CLI - WasmGameQueue Edition (C# WASM Component + Rust ratatui TUI)

Usage:
  cargo run --release -p termfarm2-cli -- [options]

Options:
  --new              Start a fresh farm session instead of resuming the saved .wgqi queue
  --seed <u64>       Deterministic PRNG seed for a new session (default: 20261129)
  --save <path>      Custom .wgqi offline replay archive path
  --no-save          Run in memory without reading or writing a save file
  --paused           Start with the 1 Hz live clock paused
  --artifacts <dir>  Artifact catalog directory (default: examples/termfarm2/artifacts, or $TERMFARM2_ARTIFACTS)
  -h, --help         Show this help text";
}
