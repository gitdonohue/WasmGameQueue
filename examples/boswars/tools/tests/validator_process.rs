// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

use std::fs;
use std::process::Command;

use boswars_client::{BosWarsCatalog, SessionController};
use boswars_tools::ValidationReport;

fn session_upload() -> (Vec<u8>, Vec<u8>, String, String, std::path::PathBuf) {
    let catalog = BosWarsCatalog::load_default().expect("catalog");
    let artifacts = catalog.artifacts_dir.clone();
    let mut controller = SessionController::new(catalog);
    controller.start_new_session(123, "validator-test");
    let worker = controller
        .current_view
        .units
        .iter()
        .find(|u| u.owner == 0 && u.kind == "worker")
        .expect("worker")
        .id;
    let gold = controller
        .current_view
        .resources
        .iter()
        .find(|r| r.kind == "gold")
        .expect("gold")
        .id;
    assert!(controller.harvest_resources(vec![worker], gold).0);
    controller.fast_forward(300);
    (
        controller.export_server_upload(),
        controller.export_portable_replay_archive(),
        controller.current_state_digest().to_hex(),
        controller.rolling_transcript_digest().to_hex(),
        artifacts,
    )
}

fn run_validator(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_boswars-tools"))
        .args(args)
        .output()
        .expect("run boswars-tools")
}

#[test]
fn validator_process_replays_upload_against_trusted_catalog() {
    let (upload, _archive, state, transcript, artifacts) = session_upload();
    let dir = tempfile::tempdir().expect("tempdir");
    let upload_path = dir.path().join("session.upload.wgqi");
    fs::write(&upload_path, &upload).unwrap();

    let output = run_validator(&[
        "validate".as_ref(),
        upload_path.as_os_str(),
        "--artifacts".as_ref(),
        artifacts.as_os_str(),
        "--json".as_ref(),
        "--expect-state".as_ref(),
        std::ffi::OsStr::new(state.as_str()),
        "--expect-transcript".as_ref(),
        std::ffi::OsStr::new(transcript.as_str()),
    ]);
    assert!(output.status.success(), "stderr: {}", String::from_utf8_lossy(&output.stderr));
    let report: ValidationReport = serde_json::from_slice(&output.stdout).expect("json report");
    assert!(report.ok);
    assert_eq!(report.bundled_artifacts, 0);
    assert_eq!(report.state_digest, state);
    assert_eq!(report.transcript_digest, transcript);
    assert!(report.commands > 300);

    let wrong = "00".repeat(32);
    let output = run_validator(&[
        "validate".as_ref(),
        upload_path.as_os_str(),
        "--artifacts".as_ref(),
        artifacts.as_os_str(),
        "--json".as_ref(),
        "--expect-state".as_ref(),
        std::ffi::OsStr::new(wrong.as_str()),
        "--expect-transcript".as_ref(),
        std::ffi::OsStr::new(transcript.as_str()),
    ]);
    assert!(!output.status.success());
    let report: ValidationReport = serde_json::from_slice(&output.stdout).expect("json report");
    assert!(!report.ok);
    assert!(report.mismatches.iter().any(|m| m.contains("State digest mismatch")));
}

#[test]
fn validator_process_rejects_portable_archives() {
    let (_upload, archive, _state, _transcript, artifacts) = session_upload();
    let dir = tempfile::tempdir().expect("tempdir");
    let archive_path = dir.path().join("session.archive.wgqi");
    fs::write(&archive_path, &archive).unwrap();
    let output = run_validator(&[
        "validate".as_ref(),
        archive_path.as_os_str(),
        "--artifacts".as_ref(),
        artifacts.as_os_str(),
        "--json".as_ref(),
    ]);
    assert!(!output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json error");
    assert_eq!(report["ok"], false);
    assert!(report["error"]
        .as_str()
        .unwrap_or_default()
        .contains("bundled artifacts"));
}

