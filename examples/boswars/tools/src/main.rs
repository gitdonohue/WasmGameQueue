// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

use std::path::PathBuf;
use std::process::ExitCode;

use boswars_tools::bot::{
    run_matrix, run_soak, MatrixOptions, Scenario, SoakOptions,
};
use boswars_tools::validation::{validate_upload, ValidationOptions};
use clap::{Parser, Subcommand};
use serde_json::json;
use wasm_game_queue_protocol::Sha256Digest;

#[derive(Parser)]
#[command(
    name = "boswars-tools",
    version,
    about = "BosWars headless validator and deterministic soak runner"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Replay a compact server upload on a fresh sequencer using only a trusted catalog.
    Validate {
        /// Command-only .wgqi file exported by the BosWars browser client.
        upload: PathBuf,
        /// Trusted artifact catalog directory.
        #[arg(long)]
        artifacts: Option<PathBuf>,
        /// Print a machine-readable report.
        #[arg(long)]
        json: bool,
        /// Expected final state digest (64 hex characters).
        #[arg(long)]
        expect_state: Option<String>,
        /// Expected rolling transcript digest (64 hex characters).
        #[arg(long)]
        expect_transcript: Option<String>,
    },
    /// Run a deterministic bot session, write both export formats, then validate the upload in a
    /// separate process.
    Soak {
        /// Length of the run at 10 Hz.
        #[arg(long, default_value_t = 30)]
        minutes: u64,
        /// Deterministic bot seed.
        #[arg(long, default_value_t = 42)]
        seed: u64,
        /// Directory for session.archive.wgqi, session.upload.wgqi and report.json.
        #[arg(long, default_value = "soak-out")]
        out: PathBuf,
        /// Bot scenario: normal, swarm or idle.
        #[arg(long, default_value = "normal")]
        scenario: String,
        /// Trusted artifact catalog directory.
        #[arg(long)]
        artifacts: Option<PathBuf>,
        /// Print the full JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Run the planned soak matrix and write a matrix.json summary.
    Matrix {
        /// Output root; one subdirectory per run.
        #[arg(long, default_value = "soak-matrix")]
        out: PathBuf,
        /// Length of the normal runs.
        #[arg(long, default_value_t = 30)]
        minutes: u64,
        /// Length of the long run.
        #[arg(long, default_value_t = 120)]
        long_minutes: u64,
        /// Run a reduced matrix for CI/local smoke testing.
        #[arg(long)]
        quick: bool,
        /// Trusted artifact catalog directory.
        #[arg(long)]
        artifacts: Option<PathBuf>,
    },
}

fn parse_digest(name: &str, value: &Option<String>) -> Result<Option<Sha256Digest>, String> {
    value
        .as_ref()
        .map(|hex| Sha256Digest::parse_hex(hex).map_err(|e| format!("Invalid {name}: {e}")))
        .transpose()
}

fn validate_command(
    upload: PathBuf,
    artifacts: Option<PathBuf>,
    json_output: bool,
    expect_state: Option<String>,
    expect_transcript: Option<String>,
) -> ExitCode {
    let options = ValidationOptions {
        upload_path: upload.clone(),
        artifacts_dir: artifacts,
        expected_state: match parse_digest("expected state", &expect_state) {
            Ok(v) => v,
            Err(e) => {
                if json_output {
                    println!(
                        "{}",
                        json!({"ok": false, "error": e, "upload": upload.display().to_string()})
                    );
                } else {
                    eprintln!("{e}");
                }
                return ExitCode::from(2);
            }
        },
        expected_transcript: match parse_digest("expected transcript", &expect_transcript) {
            Ok(v) => v,
            Err(e) => {
                if json_output {
                    println!(
                        "{}",
                        json!({"ok": false, "error": e, "upload": upload.display().to_string()})
                    );
                } else {
                    eprintln!("{e}");
                }
                return ExitCode::from(2);
            }
        },
    };
    match validate_upload(&options) {
        Ok(report) => {
            if json_output {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                println!(
                    "{}: {} commands, {} ticks, {} event steps, {} bytes, replayed in {:.1} ms",
                    if report.ok { "VALID" } else { "DIVERGED" },
                    report.commands,
                    report.ticks,
                    report.event_steps,
                    report.upload_bytes,
                    report.replay_ms
                );
                println!("state:      {}", report.state_digest);
                println!("transcript: {}", report.transcript_digest);
                if let Some(expected) = &report.expected_state {
                    println!("expected state:      {expected}");
                }
                if let Some(expected) = &report.expected_transcript {
                    println!("expected transcript: {expected}");
                }
                for mismatch in &report.mismatches {
                    println!("MISMATCH: {mismatch}");
                }
                if let Some(fault) = &report.fault {
                    println!("FAULT: {fault}");
                }
            }
            if report.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            if json_output {
                println!(
                    "{}",
                    json!({
                        "ok": false,
                        "error": error,
                        "upload": upload.display().to_string()
                    })
                );
            } else {
                eprintln!("validation failed: {error}");
            }
            ExitCode::from(2)
        }
    }
}

fn soak_command(
    minutes: u64,
    seed: u64,
    out: PathBuf,
    scenario: String,
    artifacts: Option<PathBuf>,
    json_output: bool,
) -> ExitCode {
    let scenario = match scenario.parse::<Scenario>() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let options = SoakOptions {
        minutes,
        seed,
        out_dir: out,
        scenario,
        artifacts_dir: artifacts,
    };
    match run_soak(&options) {
        Ok(report) => {
            if json_output {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                println!(
                    "{} soak seed={} scenario={} {}/{} ticks / {} commands",
                    if report.ok { "PASS" } else { "FAIL" },
                    report.seed,
                    report.scenario,
                    report.ticks,
                    report.planned_ticks,
                    report.commands
                );
                if !report.completed {
                    println!("NOTE: session ended before the planned duration ({}).", report.phase);
                }
                println!(
                    "phase={} sequencer={} units={} buildings={} event_steps={} guest_calls/s={:.1} rejected_actions={}",
                    report.phase,
                    report.sequencer_state,
                    report.units,
                    report.buildings,
                    report.event_steps,
                    report.guest_calls_per_second,
                    report.rejected_actions
                );
                println!(
                    "archive={} bytes upload={} bytes replay={:.1} ms",
                    report.archive_bytes, report.upload_bytes, report.validator.replay_ms
                );
                println!("state:      {}", report.client_state);
                println!("transcript: {}", report.client_transcript);
                println!("report:     {}", report.report_path);
            }
            if report.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            eprintln!("soak failed: {error}");
            ExitCode::from(2)
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Validate {
            upload,
            artifacts,
            json,
            expect_state,
            expect_transcript,
        } => validate_command(upload, artifacts, json, expect_state, expect_transcript),
        Command::Soak {
            minutes,
            seed,
            out,
            scenario,
            artifacts,
            json,
        } => soak_command(minutes, seed, out, scenario, artifacts, json),
        Command::Matrix {
            out,
            minutes,
            long_minutes,
            quick,
            artifacts,
        } => {
            let options = MatrixOptions {
                out_dir: out,
                minutes,
                long_minutes,
                quick,
                artifacts_dir: artifacts,
            };
            match run_matrix(&options) {
                Ok(report) => {
                    println!(
                        "{} matrix: {} runs, report {}",
                        if report.ok { "PASS" } else { "FAIL" },
                        report.runs.len(),
                        report.matrix_path
                    );
                    for run in &report.runs {
                        println!(
                            "  {} seed={} {:<8} {:>3}m ticks={} commands={} upload={} B{}",
                            if run.ok && run.completed { "PASS" } else { "FAIL" },
                            run.seed,
                            run.scenario,
                            run.minutes,
                            run.ticks,
                            run.commands,
                            run.upload_bytes,
                            if run.completed { "" } else { " (early end)" }
                        );
                    }
                    if report.ok {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(1)
                    }
                }
                Err(error) => {
                    eprintln!("matrix failed: {error}");
                    ExitCode::from(2)
                }
            }
        }
    }
}
