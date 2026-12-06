// TermFarm web front-end. All game rules run in the worker (WasmGameQueue + game logic component);
// this file only draws the state the worker sends back and forwards player input.

import { decodeFarmView } from './model.generated.js';

// The farm view arrives in the binary encoding of model/termfarm.wit and is decoded by the generated
// codecs. The idle-frame projections below mirror the Rust client (models.rs).

const SAVE_KEY = 'termfarm.wgqi';
const $ = (id) => document.getElementById(id);

const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
const pending = new Map();
let nextId = 1;
let state = null;
let farm = null;
let selectedSeed = null;
let liveClock = true;
let activeTab = 'farm';
let busy = Promise.resolve();

worker.onmessage = ({ data }) => {
  const { resolve, reject } = pending.get(data.id);
  pending.delete(data.id);
  if (data.error !== undefined) {
    reject(new Error(data.error));
    return;
  }
  state = data.state;
  farm = decodeFarmView(data.farm);
  render();
  resolve(data.result);
};

worker.onerror = (e) => notify(`The game worker failed to start: ${e.message ?? 'see the console'}`, 'error');

// Calls run one at a time so the live clock never interleaves with a player action.
function call(method, ...args) {
  const run = () =>
    new Promise((resolve, reject) => {
      const id = nextId++;
      pending.set(id, { resolve, reject });
      worker.postMessage({ id, method, args });
    });
  const result = busy.then(run, run);
  busy = result.catch(() => {});
  return result;
}

function notify(message, tone = 'info') {
  const el = $('notice');
  el.textContent = message;
  el.className = `notice ${tone}`;
}

async function action(method, ...args) {
  try {
    const { ok, message } = await call(method, ...args);
    notify(message, ok ? 'success' : 'warning');
    save();
    return ok;
  } catch (e) {
    notify(e.message, 'error');
    return false;
  }
}

async function warp(method, ...args) {
  const before = state?.tick ?? 0;
  const notes = await call(method, ...args);
  const jumped = (state?.tick ?? 0) - before;
  notify(
    notes.length ? notes.join('   ') : `Warped ${formatTicks(jumped)} ahead. Nothing happened in between.`,
    notes.length ? 'success' : 'info',
  );
  save();
}

// --- persistence ---------------------------------------------------------------------------

function toBase64(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

function fromBase64(text) {
  return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
}

let saveTimer = null;
function save() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(async () => {
    try {
      localStorage.setItem(SAVE_KEY, toBase64(await call('exportArchive')));
    } catch {
      // Storage full or disabled: the session simply is not kept.
    }
  }, 300);
}

function randomSeed() {
  return crypto.getRandomValues(new Uint32Array(1))[0] || 1;
}

// --- rendering -----------------------------------------------------------------------------

const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const coins = (n) => `🪙 ${Number(n).toLocaleString()}`;
const short = (hex, n = 16) => (hex ? `${hex.slice(0, n)}…` : '—');

function formatTicks(t) {
  const h = Math.floor(t / 3600), m = Math.floor((t % 3600) / 60), s = t % 60;
  if (h) return `${h}h ${String(m).padStart(2, '0')}m`;
  if (m) return `${m}m ${String(s).padStart(2, '0')}s`;
  return `${s}s`;
}

const tickNow = () => state?.tick ?? 0;
const isReadyAt = (p, tick) => !p.isEmpty && (p.isReady || tick >= (p.readyAt ?? 0));
const remainingAt = (p, tick) => (p.isEmpty || tick >= (p.readyAt ?? 0) ? 0 : p.readyAt - tick);
function progressAt(p, tick) {
  if (p.isEmpty) return 0;
  const plantedAt = p.plantedAt ?? 0;
  const growTime = p.growTime ?? 0;
  if (growTime === 0 || tick >= (p.readyAt ?? 0)) return 1;
  if (tick <= plantedAt) return 0;
  return Math.min(1, Math.max(0, (tick - plantedAt) / growTime));
}
function formatDuration(seconds) {
  const h = Math.floor(seconds / 3600), m = Math.floor((seconds % 3600) / 60), s = seconds % 60;
  const pad = (n) => String(n).padStart(2, '0');
  if (h) return `${h}h ${pad(m)}m ${pad(s)}s`;
  if (m) return `${m}m ${pad(s)}s`;
  return `${s}s`;
}
function render() {
  if (!state || !farm) return;
  const f = farm;
  const tick = state.tick;
  if (!f.seeds.some((s) => s.id === selectedSeed)) selectedSeed = f.seeds[0]?.id ?? null;

  const nextEvent = state.nextEventTick == null ? 'none' : `in ${formatTicks(Math.max(0, state.nextEventTick - state.tick))}`;
  $('stats').innerHTML = [
    ['Coins', coins(f.coins)],
    ['Farm clock', state.clock],
    ['Plots', `${f.totalPlots}`],
    ['Ready', `${f.readyToHarvest}`],
    ['Next event', nextEvent],
  ].map(([k, v]) => `<div class="stat"><b>${esc(v)}</b><span>${k}</span></div>`).join('');

  $('clock-toggle').textContent = liveClock ? '⏸ Pause' : '▶ Resume';

  // Farm
  $('seed-picker').innerHTML = f.seeds.length
    ? f.seeds.map((s) => `<button data-seed="${esc(s.id)}" aria-pressed="${s.id === selectedSeed}">${esc(s.icon)} ${esc(s.id)} ×${s.amount}</button>`).join('')
    : '<span class="empty-note">No seeds. Buy some at the market.</span>';
  $('harvest-all').disabled = f.readyToHarvest === 0;
  $('buy-plot').textContent = `➕ Buy plot (${coins(f.nextPlotPrice)})`;
  $('buy-plot').disabled = !f.canBuyPlot;
  $('plots').innerHTML = f.plots.map((p) => {
    if (p.isEmpty) {
      return `<button class="plot empty" data-plot="${p.index}" title="Plant ${esc(selectedSeed ?? 'a seed')} here">
        <span class="icon">🟫</span><span class="label">Plot ${p.index + 1} · empty</span></button>`;
    }
    const ready = isReadyAt(p, tick);
    const pct = Math.round(progressAt(p, tick) * 100);
    return `<button class="plot ${ready ? 'ready' : ''}" data-plot="${p.index}" ${ready ? '' : 'disabled'} title="${ready ? 'Harvest' : 'Growing'}">
      <span class="icon">${esc(ready ? p.icon : '🌱')}</span>
      <span class="label">${esc(p.cropId)} · ${ready ? 'ready!' : esc(formatDuration(remainingAt(p, tick)))}</span>
      <span class="bar"><i style="width:${pct}%"></i></span></button>`;
  }).join('');

  // Barn
  $('seeds').innerHTML = f.seeds.length
    ? f.seeds.map((s) => `<div class="row"><span class="icon">${esc(s.icon)}</span><span class="grow">${esc(s.id)}</span><b>×${s.amount}</b></div>`).join('')
    : '<span class="empty-note">No seeds.</span>';
  $('crops').innerHTML = f.crops.length
    ? f.crops.map((c) => `<div class="row"><span class="icon">${esc(c.icon)}</span>
        <span class="grow">${esc(c.id)} ×${c.amount}<br><small class="hint">${coins(c.unitSellPrice)} each</small></span>
        <button data-sell="${esc(c.id)}">Sell for ${coins(c.totalSellValue)}</button></div>`).join('')
    : '<span class="empty-note">The barn is empty.</span>';
  $('sell-all').disabled = f.crops.length === 0;
  $('sell-all').textContent = `💰 Sell all (${coins(f.totalBarnValue)})`;

  // Market
  const trend = f.marketTrendPercent;
  $('market-info').innerHTML = `Market trend <b class="${trend >= 0 ? 'up' : 'down'}">${trend >= 0 ? '+' : ''}${trend}%</b> · next rotation in <b>${esc(formatDuration(Math.max(0, f.nextMarketRotationTick - tick)))}</b>`;
  $('rotate').textContent = `🔄 Rotate now (${coins(f.manualRotateCost)})`;
  $('rotate').disabled = !f.canRotateMarket;
  $('market').innerHTML = f.marketListings.map((m, i) => `<div class="listing">
      <div class="title"><span class="icon">${esc(m.icon)}</span>${esc(m.id)} <kbd>${i + 1}</kbd></div>
      <div class="meta">Seed ${coins(m.buyPrice)} · crop sells ${coins(m.sellPrice)} · grows ${esc(formatDuration(m.growTime))}</div>
      <div class="meta">Profit/seed <b class="${m.profitPerSeed >= 0 ? 'up' : 'down'}">${m.profitPerSeed}</b> · trend <span class="${m.trendPercent >= 0 ? 'up' : 'down'}">${m.trendPercent >= 0 ? '+' : ''}${m.trendPercent}%</span>${m.isModified ? ' · <b>event price</b>' : ''}</div>
      <div class="group"><button data-buy="${esc(m.id)}" data-amount="1" ${f.coins < m.buyPrice ? 'disabled' : ''}>Buy 1</button>
      <button data-buy="${esc(m.id)}" data-amount="5" ${f.coins < m.buyPrice * 5 ? 'disabled' : ''}>Buy 5</button></div></div>`).join('')
    || '<span class="empty-note">The market is empty.</span>';
  $('overlays').innerHTML = state.overlays.map((o) => `<div class="row"><span class="icon">${esc(o.icon)}</span>
      <span class="grow">${esc(o.title)}<br><small class="hint mono">${esc(o.id)}</small></span>
      <button data-overlay="${esc(o.id)}" ${o.active ? 'disabled' : ''}>${o.active ? 'Active' : 'Apply'}</button></div>`).join('');

  // Queue
  $('facts').innerHTML = [
    ['Sequencer', state.sequencerState],
    ['Component', state.component ? `${state.component.gameId} v${state.component.logicVersion}` : '—'],
    ['Logic digest', state.logicDigest],
    ['Static data', state.namespaces.join(', ')],
    ['Commands recorded', state.commands],
    ['Autonomous event steps', state.autonomousSteps],
    ['Transcript SHA-256', state.transcript],
    ['Last snapshot', state.lastSnapshot ?? '—'],
  ].map(([k, v]) => `<dt>${k}</dt><dd class="mono">${esc(v)}</dd>`).join('');
  $('activity').innerHTML = state.activity.map((a) => `<tr><td>${a.sequence}</td><td>${a.tick}</td>
      <td class="mono">${esc(a.command)}</td><td class="status-${esc(a.status)}">${esc(a.status)}</td>
      <td class="detail">${esc(a.detail)}</td><td>${a.steppedEvents}</td><td>${a.nextEventTick ?? '—'}</td></tr>`).join('');
}

function showTab(tab) {
  activeTab = tab;
  for (const b of document.querySelectorAll('[data-tab]')) b.setAttribute('aria-selected', String(b.dataset.tab === tab));
  for (const p of document.querySelectorAll('.tab-panel')) p.hidden = p.id !== `tab-${tab}`;
}

const TABS = ['farm', 'inventory', 'market', 'queue'];

// --- input ---------------------------------------------------------------------------------

async function validate() {
  const r = await call('validate');
  const el = $('validation');
  el.hidden = false;
  el.className = `validation ${r.ok ? '' : 'bad'}`;
  el.innerHTML = `<b>${esc(r.message)}</b>${r.clientState ? `<br><span class="mono">client state ${short(r.clientState)} · server state ${short(r.serverState)}<br>client transcript ${short(r.clientTranscript)} · server transcript ${short(r.serverTranscript)}</span>` : ''}`;
  notify(r.message, r.ok ? 'success' : 'error');
  showTab('queue');
}

async function newFarm() {
  if (!confirm('Start a new farm? The current one is discarded.')) return;
  await call('newSession', randomSeed());
  notify('A fresh farm. Buy seeds at the market, plant them, harvest and sell.', 'info');
  save();
}

function plantSelected(plot) {
  if (!selectedSeed) {
    notify('Buy seeds at the market [1/2/3] before planting.', 'warning');
    return;
  }
  action('plant', selectedSeed, plot);
}

function buySlot(slot, amount) {
  const listing = farm?.marketListings[slot];
  if (!listing) {
    notify(`No seed in market slot #${slot + 1}.`, 'warning');
    return;
  }
  action('buySeed', listing.id, amount).then((ok) => ok && (selectedSeed = listing.id) && render());
}

function cycleSeed(delta) {
  const seeds = farm?.seeds ?? [];
  if (!seeds.length) return;
  const i = Math.max(0, seeds.findIndex((s) => s.id === selectedSeed));
  selectedSeed = seeds[(i + delta + seeds.length) % seeds.length].id;
  render();
}

document.addEventListener('click', (e) => {
  const t = e.target.closest('button');
  if (!t || t.disabled) return;
  const d = t.dataset;
  if (d.tab) showTab(d.tab);
  else if (d.seed) { selectedSeed = d.seed; render(); }
  else if (d.plot !== undefined) {
    const plot = farm.plots[Number(d.plot)];
    if (plot.isEmpty) plantSelected(plot.index);
    else if (isReadyAt(plot, tickNow())) action('harvest', plot.index);
  } else if (d.buy) action('buySeed', d.buy, Number(d.amount)).then((ok) => ok && (selectedSeed = d.buy) && render());
  else if (d.sell) action('sell', d.sell, 0);
  else if (d.overlay) action('applyOverlay', d.overlay);
  else if (d.warp) warp('fastForward', Number(d.warp));
});

$('clock-toggle').onclick = () => {
  liveClock = !liveClock;
  notify(liveClock ? 'Live clock resumed: 1 tick per second, with no WASM call on idle seconds.' : 'Live clock paused. Use the warp buttons to fast-forward.');
  render();
};
$('warp-rotation').onclick = () => warp('warpRotation');
$('validate').onclick = validate;
$('snapshot').onclick = () => action('snapshot');
$('new-farm').onclick = newFarm;
$('harvest-all').onclick = () => action('harvest', null);
$('buy-plot').onclick = () => action('buyPlot');
$('sell-all').onclick = () => action('sell', null, 0);
$('rotate').onclick = () => action('rotateMarket');

$('export').onclick = async () => {
  const bytes = await call('exportArchive');
  const url = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }));
  const a = Object.assign(document.createElement('a'), { href: url, download: 'termfarm-session.wgqi' });
  a.click();
  URL.revokeObjectURL(url);
};

$('import').onchange = async (e) => {
  const file = e.target.files[0];
  e.target.value = '';
  if (!file) return;
  try {
    await call('loadArchive', new Uint8Array(await file.arrayBuffer()));
    notify(`Replayed ${file.name}: ${state.commands} commands.`, 'success');
    save();
  } catch (err) {
    notify(`${err.message} Starting a new farm instead.`, 'error');
    await call('newSession', randomSeed());
  }
};

document.addEventListener('keydown', (e) => {
  if (e.ctrlKey || e.metaKey || e.altKey || e.target.matches('input, textarea')) return;
  const keys = {
    '1': () => buySlot(0, 1), '2': () => buySlot(1, 1), '3': () => buySlot(2, 1),
    '!': () => buySlot(0, 5), '@': () => buySlot(1, 5), '#': () => buySlot(2, 5),
    '[': () => cycleSeed(-1), ']': () => cycleSeed(1), ArrowLeft: () => cycleSeed(-1), ArrowRight: () => cycleSeed(1),
    p: () => plantSelected(null), h: () => action('harvest', null), s: () => action('sell', null, 0),
    n: () => action('buyPlot'), r: () => action('rotateMarket'), ' ': () => $('clock-toggle').click(),
    m: () => warp('fastForward', 60), w: () => warp('fastForward', 300), '+': () => warp('fastForward', 300),
    t: () => warp('warpRotation'), v: validate, c: () => action('snapshot'), x: newFarm,
    o: () => {
      const next = state?.overlays.find((o) => !o.active);
      if (next) action('applyOverlay', next.id);
      else notify('Every live-ops overlay is already active.');
    },
    F1: () => showTab('farm'), F2: () => showTab('inventory'), F3: () => showTab('market'), F4: () => showTab('queue'),
    Tab: () => showTab(TABS[(TABS.indexOf(activeTab) + (e.shiftKey ? 3 : 1)) % 4]),
  };
  const handler = keys[e.key] ?? keys[e.key.toLowerCase()];
  if (handler) {
    e.preventDefault();
    handler();
  }
});

addEventListener('pagehide', () => save());

// --- start ---------------------------------------------------------------------------------

async function start() {
  const saved = localStorage.getItem(SAVE_KEY);
  try {
    const { resumed, error } = await call('start', { archive: saved ? fromBase64(saved) : null, seed: randomSeed() });
    if (resumed) notify(`Welcome back! Replayed your saved queue of ${state.commands} commands.`, 'success');
    else if (error) notify(`Could not replay the saved farm (${error}); started a fresh one.`, 'warning');
    else notify('Welcome to TermFarm! Buy seeds [1/2/3], plant [P], harvest [H], sell [S], warp time [W/T], or verify the queue [V].');
    save();
  } catch (e) {
    notify(`Could not start the game: ${e.message}`, 'error');
    return;
  }

  let last = Date.now();
  setInterval(async () => {
    const now = Date.now();
    const seconds = Math.floor((now - last) / 1000);
    if (seconds < 1) return;
    last += seconds * 1000;
    if (!liveClock || document.hidden) return;
    const notes = await call('tick', seconds);
    if (notes.length) {
      notify(notes.join('   '), 'success');
      save();
    }
  }, 250);
}

start();
