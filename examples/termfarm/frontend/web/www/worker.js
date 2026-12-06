// Hosts the TermFarm session (WasmGameQueue sequencer + game logic) off the main thread:
// the browser sandbox compiles the game logic component synchronously, which browsers only
// allow in workers.
import init, { TermFarmWeb } from './pkg/termfarm_web.js';

let game;

const ready = (async () => {
  await init();
  const base = new URL('./artifacts/', self.location.href);
  const fetchBytes = async (path) => {
    // Revalidate on every load: a cached artifact from an older build speaks an older wire format
    // than this build's client and would make the session fail to decode the guest's responses.
    const res = await fetch(new URL(path, base), { cache: 'no-cache' });
    if (!res.ok) throw new Error(`Could not download artifact ${path} (${res.status})`);
    return new Uint8Array(await res.arrayBuffer());
  };
  const catalog = await fetchBytes('catalog.json');
  const files = new Map([['catalog.json', catalog]]);
  const required = TermFarmWeb.requiredFiles(new TextDecoder().decode(catalog));
  await Promise.all(required.map(async (path) => files.set(path, await fetchBytes(path))));
  game = new TermFarmWeb(files);
})();

const parse = (json) => JSON.parse(json);

const handlers = {
  // Resumes the autosaved archive when there is one, else starts a new farm.
  start({ archive, seed }) {
    if (archive) {
      try {
        game.loadArchive(archive);
        return { resumed: true };
      } catch (e) {
        game.newSession(BigInt(seed));
        return { resumed: false, error: String(e?.message ?? e) };
      }
    }
    game.newSession(BigInt(seed));
    return { resumed: false };
  },
  newSession: (seed) => game.newSession(BigInt(seed)),
  loadArchive: (archive) => game.loadArchive(archive),
  exportArchive: () => game.exportArchive(),
  tick: (seconds) => game.tick(seconds),
  fastForward: (ticks) => game.fastForward(ticks),
  warpRotation: () => game.warpRotation(),
  buySeed: (id, amount) => parse(game.buySeed(id, amount)),
  plant: (id, plot) => parse(game.plant(id, plot ?? undefined)),
  harvest: (plot) => parse(game.harvest(plot ?? undefined)),
  sell: (id, amount) => parse(game.sell(id ?? undefined, amount)),
  buyPlot: () => parse(game.buyPlot()),
  rotateMarket: () => parse(game.rotateMarket()),
  applyOverlay: (id) => parse(game.applyOverlay(id)),
  snapshot: () => parse(game.snapshot()),
  validate: () => parse(game.validate()),
  state: () => null,
};

self.onmessage = async ({ data: { id, method, args } }) => {
  try {
    await ready;
    const result = handlers[method](...(args ?? []));
    postMessage({ id, result, state: parse(game.state()), farm: game.farm() });
  } catch (e) {
    postMessage({ id, error: String(e?.message ?? e) });
  }
};
