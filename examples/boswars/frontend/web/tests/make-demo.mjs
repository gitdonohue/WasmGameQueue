// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

// Regenerates the portable demo replay bundled with the site (www/replays/demo.wgqi) from the
// built browser session. The archive bundles its own logic and static data, so a checked-in demo
// keeps playing even after the live artifact catalog changes.
//   node tests/make-demo.mjs   (after build.ps1)
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const dist = new URL('../dist/', import.meta.url);
const output = new URL('../www/replays/demo.wgqi', import.meta.url);
const { initSync, BosWarsWeb } = await import(new URL('pkg-session/boswars_session.js', dist));
const { decodeGameView } = await import(new URL('model.generated.js', dist));
initSync({ module: readFileSync(new URL('pkg-session/boswars_session_bg.wasm', dist)) });

const artifacts = new URL('artifacts/', dist);
const catalog = readFileSync(new URL('catalog.json', artifacts));
const files = new Map([['catalog.json', new Uint8Array(catalog)]]);
for (const file of BosWarsWeb.requiredFiles(catalog.toString())) {
  files.set(file, new Uint8Array(readFileSync(fileURLToPath(new URL(file, artifacts)))));
}

const game = new BosWarsWeb(files);
const view = () => decodeGameView(game.game());
const result = (json, label) => {
  const parsed = JSON.parse(json);
  if (!parsed.ok) console.warn(`skipped ${label}: ${parsed.message}`);
  return parsed;
};

game.newSession(424242n);
let current = view();
const workers = current.units
  .filter((unit) => unit.owner === 0 && unit.kind === 'worker')
  .map((unit) => unit.id);
const gold = current.resources
  .filter((resource) => resource.kind === 'gold')
  .sort((a, b) => Math.hypot(a.x - 6, a.y - 26) - Math.hypot(b.x - 6, b.y - 26))[0];
result(game.harvestResources(new Uint32Array(workers), gold.id), 'harvest');

game.tick(300);
current = view();
const hq = current.buildings.find((building) => building.owner === 0 && building.kind === 'hq');
if (hq) result(game.trainUnits(hq.id, 'worker', 1), 'train worker');

game.tick(200);
current = view();
const scout = current.units.find((unit) => unit.owner === 0 && unit.kind === 'worker');
if (scout) result(game.moveUnits(new Uint32Array([scout.id]), 20, 18), 'scout');
const army = current.units
  .filter((unit) => unit.owner === 0 && unit.kind !== 'worker')
  .map((unit) => unit.id);
const enemyHq = current.buildings.find((building) => building.owner !== 0 && building.kind === 'hq');
if (army.length && enemyHq) {
  result(game.attackMoveUnits(new Uint32Array(army), enemyHq.x, enemyHq.y), 'attack-move');
}

game.tick(1000);
current = view();
const survivors = current.units
  .filter((unit) => unit.owner === 0 && unit.kind !== 'worker')
  .map((unit) => unit.id);
if (survivors.length && enemyHq) {
  result(game.attackMoveUnits(new Uint32Array(survivors), enemyHq.x, enemyHq.y), 'attack-move again');
}
game.tick(500);

const archive = game.exportArchive();
if (archive.length === 0) throw new Error('the demo session produced an empty archive');
mkdirSync(new URL('../www/replays/', import.meta.url), { recursive: true });
writeFileSync(output, archive);
const state = JSON.parse(game.state());
console.log(
  `wrote ${fileURLToPath(output)}: ${archive.length} bytes, ${state.commands} commands, ${state.tick} ticks`,
);
