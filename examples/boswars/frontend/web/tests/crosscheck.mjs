// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

// Cross-runtime check: replay a native `boswars-tools soak` upload on the browser runtime and
// compare the final state and transcript hashes.
//   node tests/crosscheck.mjs <soak-run-dir>
// The directory must contain session.upload.wgqi and report.json.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';

const runDir = process.argv[2];
if (!runDir) {
  console.error('usage: node tests/crosscheck.mjs <soak-run-dir>');
  process.exit(2);
}
const run = pathToFileURL(runDir.replace(/[\\/]?$/, '/'));
const report = JSON.parse(readFileSync(fileURLToPath(new URL('report.json', run)), 'utf8'));
const upload = readFileSync(fileURLToPath(new URL('session.upload.wgqi', run)));

const dist = new URL('../dist/', import.meta.url);
const { initSync, BosWarsWeb } = await import(new URL('pkg-session/boswars_session.js', dist));
initSync({ module: readFileSync(new URL('pkg-session/boswars_session_bg.wasm', dist)) });

const artifacts = new URL('artifacts/', dist);
const catalog = readFileSync(new URL('catalog.json', artifacts));
const files = new Map([['catalog.json', new Uint8Array(catalog)]]);
for (const f of BosWarsWeb.requiredFiles(catalog.toString())) {
  files.set(f, new Uint8Array(readFileSync(fileURLToPath(new URL(f, artifacts)))));
}

const game = new BosWarsWeb(files);
game.loadUpload(new Uint8Array(upload));
const state = JSON.parse(game.state());
assert.equal(state.stateDigest, report.clientState, 'browser/native state digest');
assert.equal(state.transcript, report.clientTranscript, 'browser/native transcript digest');
assert.equal(state.commands, report.commands, 'browser/native command count');

// Re-run the browser session's own server-equivalent replay as a second check.
const local = JSON.parse(game.validate());
assert.equal(local.ok, true, local.message);
assert.equal(local.clientState, report.clientState);
assert.equal(local.serverState, report.clientState);
assert.equal(local.clientTranscript, report.clientTranscript);
assert.equal(local.serverTranscript, report.clientTranscript);

console.log(
  `ok: browser replay of ${report.ticks} ticks / ${report.commands} commands matches native state ${report.clientState.slice(0, 16)}…`,
);
