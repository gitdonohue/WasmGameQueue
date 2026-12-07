// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

// Node smoke test for the built site: runs a real BosWars session on the WasmGameQueue browser
// runtime (the same wasm-bindgen module the worker loads), plays a short game, validates it and
// reloads the archive.
//   node tests/smoke.mjs [site-dir]   (default: dist)
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';

const dist = process.argv[2]
  ? pathToFileURL(process.argv[2].replace(/[\\/]?$/, '/'))
  : new URL('../dist/', import.meta.url);
const { initSync, BosWarsWeb } = await import(new URL('pkg-session/boswars_session.js', dist));
const { decodeGameView } = await import(new URL('model.generated.js', dist));
initSync({ module: readFileSync(new URL('pkg-session/boswars_session_bg.wasm', dist)) });

const artifacts = new URL('artifacts/', dist);
const catalog = readFileSync(new URL('catalog.json', artifacts));
const files = new Map([['catalog.json', new Uint8Array(catalog)]]);
for (const f of BosWarsWeb.requiredFiles(catalog.toString())) {
  files.set(f, new Uint8Array(readFileSync(fileURLToPath(new URL(f, artifacts)))));
}

const ok = (json) => {
  const r = JSON.parse(json);
  assert.ok(r.ok, r.message);
  return r;
};
const state = (g) => JSON.parse(g.state());
const view = (g) => decodeGameView(g.game());
const replayView = (g) => decodeGameView(g.replayGame());

const game = new BosWarsWeb(files);
game.newSession(4242n);
const initial = state(game);
assert.equal(initial.phase, 'playing');
assert.equal(initial.gold, 650);
assert.equal(initial.oil, 120);
let v = view(game);
assert.equal(v.mapWidth, 40);
assert.equal(v.tiles.length, 40 * 32);
assert.equal(v.unitTypes.length, 3);
assert.equal(v.buildingTypes.length, 6);

const workers = v.units.filter((u) => u.owner === 0 && u.kind === 'worker').map((u) => u.id);
assert.equal(workers.length, 3);
const gold = v.resources.filter((r) => r.kind === 'gold')
  .sort((a, b) => Math.hypot(a.x - 6, a.y - 26) - Math.hypot(b.x - 6, b.y - 26))[0];
ok(game.harvestResources(new Uint32Array(workers), gold.id));
game.tick(500);
v = view(game);
assert.ok(v.gold > 650, `gold delivered (${v.gold})`);

const hq = v.buildings.find((b) => b.owner === 0 && b.kind === 'hq');
ok(game.trainUnits(hq.id, 'worker', 1));
game.tick(100);
assert.equal(view(game).units.filter((u) => u.owner === 0 && u.kind === 'worker').length, 4);

game.tick(400);
assert.equal(view(game).wave, 1, 'enemy wave should have arrived');

ok(game.applyOverlay('veteran-arsenal'));
assert.ok(view(game).unitTypes.some((u) => u.id === 'mammoth'));

ok(game.snapshot());
const report = ok(game.validate());
assert.equal(report.clientTranscript, report.serverTranscript);
assert.equal(report.clientState, report.serverState);

const archive = game.exportArchive();
const replay = new BosWarsWeb(files);
replay.loadArchive(archive);
assert.deepEqual(view(replay), view(game));
assert.equal(JSON.parse(replay.state()).transcript, state(game).transcript);

// The compact server upload carries commands only and replays against the trusted catalog.
const upload = game.exportUpload();
assert.ok(upload.length > 0 && upload.length < archive.length);
const uploadReplay = new BosWarsWeb(files);
uploadReplay.loadUpload(upload);
assert.equal(JSON.parse(uploadReplay.state()).stateDigest, state(game).stateDigest);
assert.equal(JSON.parse(uploadReplay.state()).transcript, state(game).transcript);
assert.equal(ok(uploadReplay.validate()).ok, true);

// The replay viewer loads either format as a read-only timeline and can seek both ways.
const replayViewer = new BosWarsWeb(files);
const replaySummary = JSON.parse(replayViewer.loadReplay(upload));
assert.equal(replaySummary.loaded, true);
assert.equal(replaySummary.maxTick, 1000);
assert.equal(replaySummary.tick, 0);
assert.ok(replaySummary.commands > 0);
assert.equal(JSON.parse(replayViewer.replayState()).loaded, true);
const atStart = replayView(replayViewer);
assert.equal(atStart.tick, 0);
assert.equal(atStart.mapWidth, 40);

const atEnd = JSON.parse(replayViewer.seekReplay(1000n));
assert.equal(atEnd.tick, 1000);
assert.deepEqual(replayView(replayViewer), view(game));
const mid = JSON.parse(replayViewer.seekReplay(500n));
assert.equal(mid.tick, 500);
const midView = replayView(replayViewer);
replayViewer.seekReplay(1000n);
assert.deepEqual(replayView(replayViewer), view(game));
replayViewer.seekReplay(500n);
assert.deepEqual(replayView(replayViewer), midView);
assert.ok(JSON.parse(replayViewer.replayState()).checkpoints >= 2);
const archiveViewer = new BosWarsWeb(files);
const archiveSummary = JSON.parse(archiveViewer.loadReplay(archive));
assert.equal(archiveSummary.loaded, true);
archiveViewer.seekReplay(1000n);
assert.deepEqual(replayView(archiveViewer), view(game));

// The site ships a portable demo replay for visitors who have not played yet.
const demoBytes = readFileSync(fileURLToPath(new URL('replays/demo.wgqi', dist)));
const demoViewer = new BosWarsWeb(files);
const demoSummary = JSON.parse(demoViewer.loadReplay(new Uint8Array(demoBytes)));
assert.equal(demoSummary.loaded, true);
assert.equal(demoSummary.archive, true);
assert.ok(demoSummary.maxTick > 0);
demoViewer.seekReplay(BigInt(demoSummary.maxTick));
const demoFinal = replayView(demoViewer);
assert.equal(demoFinal.mapWidth, 40);
assert.equal(JSON.parse(demoViewer.replayState()).tick, demoSummary.maxTick);

// A second session proves unit moves and oil derricks on the browser runtime.
const oilGame = new BosWarsWeb(files);
oilGame.newSession(777n);
let ov = view(oilGame);
const scout = ov.units.find((u) => u.owner === 0 && u.kind === 'worker');
ok(oilGame.moveUnits(new Uint32Array([scout.id]), 20, 16));
oilGame.tick(500);
ov = view(oilGame);
const oil = ov.resources.find((r) => r.kind === 'oil');
assert.ok(oil, 'oil field revealed by scouting');
const oilBefore = ov.oil;
ok(oilGame.buildBuilding(scout.id, 'derrick', oil.x, oil.y));
oilGame.tick(300);
ov = view(oilGame);
assert.ok(ov.oil > oilBefore, 'derrick should pump oil');
assert.ok(ov.resources.some((r) => r.id === oil.id && r.hasDerrick));
const oilReport = ok(oilGame.validate());
assert.equal(oilReport.clientTranscript, oilReport.serverTranscript);

console.log(`ok: ${report.message}`);
