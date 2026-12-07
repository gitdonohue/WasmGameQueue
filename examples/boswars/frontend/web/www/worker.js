// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

// Hosts the BosWars session (WasmGameQueue sequencer + Rust game logic) off the main thread,
// because the browser sandbox compiles the game logic component synchronously.
import init, { BosWarsWeb } from './pkg-session/boswars_session.js';

let game = null;
let running = true;
let speed = 1;
let timer = null;
let downloading = false;

const parse = (json) => JSON.parse(json);

function snapshot(state, gameBytes) {
  return { state, game: gameBytes };
}

function postState(type, extra = {}) {
  self.postMessage({ type, ...extra, state: game.state(), game: game.game() });
}

async function bootstrap({ archive, seed }) {
  if (downloading) return;
  downloading = true;
  try {
    await init();
    const base = new URL('./artifacts/', self.location.href);
    const fetchBytes = async (path) => {
      const res = await fetch(new URL(path, base), { cache: 'no-cache' });
      if (!res.ok) throw new Error(`Could not download artifact ${path} (${res.status})`);
      return new Uint8Array(await res.arrayBuffer());
    };
    const catalog = await fetchBytes('catalog.json');
    const files = new Map([['catalog.json', catalog]]);
    const required = BosWarsWeb.requiredFiles(new TextDecoder().decode(catalog));
    await Promise.all(required.map(async (path) => files.set(path, await fetchBytes(path))));
    game = new BosWarsWeb(files);

    let resumed = false;
    let error = null;
    if (archive && archive.length) {
      try {
        game.loadArchive(archive);
        resumed = true;
      } catch (e) {
        error = String(e?.message ?? e);
        game.newSession(BigInt(seed));
      }
    } else {
      game.newSession(BigInt(seed));
    }
    if (!timer) timer = setInterval(tick, 100);
    postState('started', { resumed, error });
  } catch (e) {
    self.postMessage({ type: 'error', message: String(e?.message ?? e) });
  } finally {
    downloading = false;
  }
}

function tick() {
  if (!game || !running) return;
  try {
    const notes = game.tick(speed);
    postState('update', { notes });
  } catch (e) {
    running = false;
    self.postMessage({ type: 'error', message: String(e?.message ?? e) });
  }
}

const actions = {
  newSession: (seed) => { game.newSession(BigInt(seed)); return '{"ok":true,"message":"New battle started."}'; },
  loadArchive: (bytes) => { game.loadArchive(bytes); return '{"ok":true,"message":"Archive replayed."}'; },
  loadUpload: (bytes) => { game.loadUpload(bytes); return '{"ok":true,"message":"Server upload replayed against the trusted catalog."}'; },
  moveUnits: (ids, x, y) => game.moveUnits(new Uint32Array(ids), x, y),
  attackUnits: (ids, target) => game.attackUnits(new Uint32Array(ids), target),
  attackMoveUnits: (ids, x, y) => game.attackMoveUnits(new Uint32Array(ids), x, y),
  harvestResources: (ids, resource) => game.harvestResources(new Uint32Array(ids), resource),
  buildBuilding: (worker, id, x, y) => game.buildBuilding(worker, id, x, y),
  trainUnits: (building, id, count) => game.trainUnits(building, id, count),
  cancelProduction: (building, slot) => game.cancelProduction(building, slot ?? undefined),
  stopUnits: (ids) => game.stopUnits(new Uint32Array(ids)),
  setRally: (building, x, y) => game.setRally(building, x, y),
  applyOverlay: (id) => game.applyOverlay(id),
  snapshot: () => game.snapshot(),
  validate: () => game.validate(),
};

self.onmessage = async ({ data }) => {
  try {
    if (!game && data.type !== 'init') return;
    switch (data.type) {
      case 'init':
        await bootstrap(data);
        return;
      case 'setRunning':
        running = Boolean(data.running);
        return;
      case 'setSpeed':
        speed = Math.max(1, Math.min(8, Number(data.speed) || 1));
        return;
      case 'exportArchive':
        self.postMessage({ type: 'archive', bytes: game.exportArchive() });
        return;
      case 'exportUpload':
        self.postMessage({ type: 'upload', bytes: game.exportUpload() });
        return;
      case 'action': {
        const fn = actions[data.method];
        if (!fn) throw new Error(`Unknown action ${data.method}`);
        const result = fn(...(data.args ?? []));
        postState('result', { method: data.method, result });
        return;
      }
    }
  } catch (e) {
    self.postMessage({
      type: 'actionError',
      method: data?.method ?? data?.type,
      message: String(e?.message ?? e),
    });
  }
};
