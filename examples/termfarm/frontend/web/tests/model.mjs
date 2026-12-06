// Tests of the generated JavaScript codecs (www/model.generated.js); no build needed.
//   node tests/model.mjs
import assert from 'node:assert/strict';
import {
  COMMAND_KINDS,
  ModelError,
  decodeCommand,
  decodeCropDef,
  decodeFarmHarvest,
  decodeFarmView,
  encodeCommand,
  encodeCropDef,
  encodeFarmView,
} from '../www/model.generated.js';

// The bytes the Rust and C# codecs produce for this record (see their model_codec tests).
const WHEAT = Uint8Array.of(
  0x01, // presence: icon
  0x05, 0x77, 0x68, 0x65, 0x61, 0x74, // id
  0x04, 0xF0, 0x9F, 0x8C, 0xBE, // icon
  0xAC, 0x02, // grow_time = 300
  0x05, 0x08, // prices
);
const wheat = { id: 'wheat', icon: '🌾', growTime: 300, baseBuyPrice: 5, baseSellPrice: 8 };

assert.deepEqual(encodeCropDef(wheat), WHEAT);
assert.deepEqual(decodeCropDef(WHEAT), wheat);
assert.deepEqual(decodeCropDef(encodeCropDef({ ...wheat, icon: null })), { ...wheat, icon: null });

// Nested lists, options, signed and fractional values.
const view = {
  tick: 99, coins: 150, totalPlots: 3, readyToHarvest: 1, growingCrops: 2, totalSeeds: 3, totalCrops: 4,
  totalBarnValue: 5, nextPlotPrice: 6, plotPriceGrowth: 1.5, canBuyPlot: true, manualRotateCost: 350,
  canRotateMarket: false, cropCatalogSize: 13, marketTrend: -0.25, marketTrendPercent: -2147483648,
  marketRotationTicks: 14400, nextMarketRotationTick: 2 ** 53 - 1, actionMessage: 'ok ✓',
  plots: [
    { index: 0, isEmpty: false, isReady: true, cropId: 'wheat', icon: '🌾', plantedAt: 1, readyAt: 301, growTime: 300 },
    { index: 1, isEmpty: true, isReady: false, cropId: null, icon: null, plantedAt: null, readyAt: null, growTime: null },
  ],
  seeds: [{ id: 'wheat', icon: '🌾', amount: 2 }],
  crops: [],
  marketListings: [{
    id: 'wheat', icon: '🌾', baseBuyPrice: 5, baseSellPrice: 8, buyPrice: 6, sellPrice: 9, growTime: 300,
    modifier: 1.1, profitPerSeed: -3, trendPercent: -7, isModified: true,
  }],
};
assert.deepEqual(decodeFarmView(encodeFarmView(view)), view);

// A record whose fields are all optional is empty when nothing is set.
assert.deepEqual(decodeFarmHarvest(new Uint8Array(0)), { plotIndex: null });
assert.deepEqual(encodeCommand({ kind: 'farm.harvest', value: { plotIndex: null } }).payload, new Uint8Array(0));
assert.deepEqual(decodeFarmHarvest(encodeCommand({ kind: 'farm.harvest', value: { plotIndex: 7 } }).payload), { plotIndex: 7 });

// Variants round trip through the kind string.
const buy = { kind: 'market.buy', value: { seedId: 'wheat', amount: 3 } };
const { kind, payload } = encodeCommand(buy);
assert.equal(kind, 'market.buy');
assert.deepEqual(decodeCommand(kind, payload), buy);
assert.deepEqual(decodeCommand('farm.inspect', new Uint8Array(0)), { kind: 'farm.inspect' });
assert.ok(COMMAND_KINDS.includes('farm.buy-plot'));
assert.throws(() => decodeCommand('nope.nope', new Uint8Array(0)), (e) => e instanceof ModelError && e.unknownKind);

// Malformed input is rejected: truncated, trailing bytes, non-minimal varint, invalid UTF-8,
// out-of-range u32, and values outside what a number can hold.
const rejects = (bytes) => assert.throws(() => decodeCropDef(Uint8Array.from(bytes)), ModelError);
rejects(WHEAT.slice(0, -1));
rejects([...WHEAT, 0]);
rejects([...WHEAT.slice(0, -1), 0x88, 0x00]);
rejects(WHEAT.map((b, i) => (i === 8 ? 0xFF : b)));
rejects([...WHEAT.slice(0, -2), 0xFF, 0xFF, 0xFF, 0xFF, 0x1F, 0x08]);
assert.throws(() => encodeCropDef({ ...wheat, baseBuyPrice: 2 ** 32 }), ModelError);
assert.throws(() => encodeCropDef({ ...wheat, growTime: 2 ** 53 }), ModelError);
assert.deepEqual(decodeCropDef(encodeCropDef({ ...wheat, growTime: 2n ** 40n })).growTime, 2 ** 40);

console.log('ok: generated JavaScript codecs');