// Node smoke test for the built site (run `build.ps1` first): plays a short session on the
// WasmGameQueue web runtime and checks server validation and archive replay.
//   node tests/smoke.mjs [site-dir]   (default: dist)
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';

const dist = process.argv[2]
  ? pathToFileURL(process.argv[2].replace(/[\\/]?$/, '/'))
  : new URL('../dist/', import.meta.url);
const { initSync, TermFarmWeb } = await import(new URL('pkg/termfarm_web.js', dist));
const { decodeFarmView } = await import(new URL('model.generated.js', dist));
initSync({ module: readFileSync(new URL('pkg/termfarm_web_bg.wasm', dist)) });

const artifacts = new URL('artifacts/', dist);
const catalog = readFileSync(new URL('catalog.json', artifacts));
const files = new Map([['catalog.json', new Uint8Array(catalog)]]);
for (const f of TermFarmWeb.requiredFiles(catalog.toString())) {
  files.set(f, new Uint8Array(readFileSync(fileURLToPath(new URL(f, artifacts)))));
}

const game = new TermFarmWeb(files);
const state = () => JSON.parse(game.state());
const farm = () => decodeFarmView(game.farm());
const ok = (json) => {
  const r = JSON.parse(json);
  assert.ok(r.ok, r.message);
  return r;
};

game.newSession(42n);
assert.equal(state().sequencerState, 'Active');
assert.equal(farm().coins, 150);
assert.equal(farm().plots.length, 3);
const seed = farm().marketListings[0].id;
ok(game.buySeed(seed, 2));
ok(game.plant(seed, undefined));
ok(game.plant(seed, 1));
assert.ok(game.fastForward(3600).length > 0, 'crops should mature during the warp');
ok(game.harvest(undefined));
ok(game.sell(undefined, 0));
ok(game.applyOverlay(state().overlays[0].id));
game.warpRotation();
ok(game.snapshot());
const report = ok(game.validate());
assert.equal(report.clientTranscript, report.serverTranscript);

const replay = new TermFarmWeb(files);
replay.loadArchive(game.exportArchive());
assert.equal(replay.state().length > 0, true);
assert.equal(decodeFarmView(replay.farm()).coins, farm().coins);
assert.deepEqual(decodeFarmView(replay.farm()), farm());
console.log(`ok: ${report.message}`);
