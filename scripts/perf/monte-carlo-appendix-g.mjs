#!/usr/bin/env node
/**
 * Reproduces the Appendix G sweeps (fee, streaming discovery multiplier,
 * on-chain renewal failure, direct-to-fan discovery, audience buckets, the
 * pre-December additive specification, Web3 sensitivity) from the model in
 * monte-carlo-revenue.mjs. Uses the sensitivity grid (200 creators x 2,000
 * iterations, seed 42), matching sensitivityAnalysis().
 *
 * Usage:
 *   node monte-carlo-appendix-g.mjs                   # prototype as built (no secondary sales)
 *   node monte-carlo-appendix-g.mjs --with-secondary  # every platform credited with resale income
 *
 * Writes results/monte-carlo-appendix-g[-with-secondary].json. Each sweep
 * compares CCRMS with the direct-to-fan comparator (headline) and with the
 * centralised streaming configuration.
 */

import { writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  simulateCreatorRevenue, DEFAULT_PARAMS, PLATFORMS, STREAM_WEIGHTS, createRng,
  lognormalSample, uniformSample, betaSample, exponentialSample,
} from './monte-carlo-revenue.mjs';

const __dirname = dirname(fileURLToPath(import.meta.url));
const RESULTS_DIR = join(__dirname, 'results');

const withSecondary = process.argv.includes('--with-secondary');
if (!withSecondary) STREAM_WEIGHTS.secondary = 0;

const GRID = { ...DEFAULT_PARAMS, nCreators: 200, nIterations: 2_000 };
const BASE_PLATFORMS = JSON.parse(JSON.stringify(PLATFORMS));

function resetPlatforms() {
  for (const [k, v] of Object.entries(BASE_PLATFORMS)) PLATFORMS[k] = JSON.parse(JSON.stringify(v));
}

// Base audiences in the same RNG order as simulateCreatorRevenue().
function baseAudiences(params) {
  const rng = createRng(42);
  const len = params.nCreators * params.nIterations;
  const a = new Float64Array(len);
  for (let i = 0; i < len; i++) {
    a[i] = lognormalSample(rng, params.audienceMu, params.audienceSigma);
    uniformSample(rng, params.priceLow, params.priceHigh);
    betaSample(rng, params.subAlpha, params.subBeta);
    betaSample(rng, params.ppvAlpha, params.ppvBeta);
    Math.min(exponentialSample(rng, params.resaleLambda), 1.0);
  }
  return a;
}

function compare(res, other = 'centralised') {
  const x = res.ccrms, y = res[other];
  let sx = 0, sy = 0, wins = 0;
  for (let i = 0; i < x.length; i++) { sx += x[i]; sy += y[i]; if (x[i] > y[i]) wins++; }
  return { advantagePct: (sx / sy - 1) * 100, winRatePct: (wins / x.length) * 100 };
}

function run() {
  return simulateCreatorRevenue(GRID, createRng(42));
}

const out = { withSecondary, grid: { nCreators: GRID.nCreators, nIterations: GRID.nIterations, seed: 42 } };
const both = (r) => ({ ...compare(r), vsDirectToFan: compare(r, 'direct_to_fan') });

// Baseline (central streaming calibration)
resetPlatforms();
const baseRes = run();
out.baseline = compare(baseRes);
out.baselineVsDirectToFan = compare(baseRes, 'direct_to_fan');

// Fee sweep (CCRMS fee fixed)
out.feeSweep = [];
for (const fee of [0.01, 0.02, 0.03, 0.04, 0.05, 0.06, 0.07, 0.08, 0.09, 0.10, 0.15]) {
  resetPlatforms();
  PLATFORMS.ccrms.feeLow = fee; PLATFORMS.ccrms.feeHigh = fee;
  out.feeSweep.push({ feePct: fee * 100, ...both(run()) });
}

// Streaming discovery multiplier sweep (CCRMS vs centralised)
out.streamingMultiplierSweep = [];
for (const m of [1.0, 1 / (1 - 0.16), 1.25, 1.5, 1.75, 2.0, 3.0, 5.0]) {
  resetPlatforms();
  PLATFORMS.centralised.discoveryMultLow = m; PLATFORMS.centralised.discoveryMultHigh = m;
  out.streamingMultiplierSweep.push({ multiplier: m, ...compare(run()) });
}

// On-chain renewal-failure (involuntary churn) sweep for CCRMS
out.renewalFailureSweep = [];
for (const x of [0, 0.005, 0.01, 0.0142, 0.02, 0.03, 0.04, 0.05, 0.06]) {
  resetPlatforms();
  PLATFORMS.ccrms.invChurnLow = x; PLATFORMS.ccrms.invChurnHigh = x;
  out.renewalFailureSweep.push({ monthlyPct: x * 100, ...both(run()) });
}

// Direct-to-fan discovery sweep (CCRMS vs direct-to-fan)
out.directToFanDiscoverySweep = [];
for (const m of [1.0, 1 / 0.9, 1.15, 1.2, 1.25, 1 / 0.75, 1.5]) {
  resetPlatforms();
  PLATFORMS.direct_to_fan.discoveryMultLow = m; PLATFORMS.direct_to_fan.discoveryMultHigh = m;
  out.directToFanDiscoverySweep.push({ multiplier: m, ...compare(run(), 'direct_to_fan') });
}

// Audience buckets: win rate and mean advantage by base audience
resetPlatforms();
const aud = baseAudiences(GRID);
const edges = [0, 100, 500, 1_000, 2_000, 5_000, 10_000, 100_000, Infinity];
out.audienceBuckets = [];
for (let b = 0; b < edges.length - 1; b++) {
  const lo = edges[b], hi = edges[b + 1];
  const row = { lo, hi: Number.isFinite(hi) ? hi : null };
  for (const other of ['centralised', 'direct_to_fan']) {
    let n = 0, wins = 0, sx = 0, sy = 0;
    for (let i = 0; i < aud.length; i++) {
      if (aud[i] >= lo && aud[i] < hi) {
        n++; sx += baseRes.ccrms[i]; sy += baseRes[other][i];
        if (baseRes.ccrms[i] > baseRes[other][i]) wins++;
      }
    }
    row.scenarios = n;
    row[other] = { winRatePct: n ? (wins / n) * 100 : null, meanAdvantagePct: sy ? (sx / sy - 1) * 100 : null };
  }
  out.audienceBuckets.push(row);
}

// Pre-December specification (flat discovery bonus; unsourced churn ranges),
// and each change on its own, to attribute the difference.
const LEGACY_DISCOVERY = {
  direct_to_fan: { discoveryAddLow: 100, discoveryAddHigh: 500 },
  centralised: { discoveryAddLow: 500, discoveryAddHigh: 3_000 },
  web3: { discoveryAddLow: 100, discoveryAddHigh: 800 },
  bridge_based: { discoveryAddLow: 50, discoveryAddHigh: 400 },
  ccrms: { discoveryAddLow: 0, discoveryAddHigh: 200 },
};
const LEGACY_CHURN = {
  direct_to_fan: { churnLow: 0.02, churnHigh: 0.05 },
  centralised: { churnLow: 0.02, churnHigh: 0.05 },
  web3: { churnLow: 0.05, churnHigh: 0.10 },
  bridge_based: { churnLow: 0.06, churnHigh: 0.12 },
  ccrms: { churnLow: 0.04, churnHigh: 0.08 },
};
function applyPatch(patch) { for (const [k, v] of Object.entries(patch)) Object.assign(PLATFORMS[k], v); }
out.specificationComparison = [];
for (const [label, patches] of [
  ['December 2026 specification', []],
  ['Legacy churn only', [LEGACY_CHURN]],
  ['Legacy discovery only', [LEGACY_DISCOVERY]],
  ['Pre-December specification', [LEGACY_DISCOVERY, LEGACY_CHURN]],
]) {
  resetPlatforms();
  for (const p of patches) applyPatch(p);
  out.specificationComparison.push({ case: label, ...both(run()) });
}

// Web3 marketplace sensitivity (CCRMS vs Web3)
const c = BASE_PLATFORMS.ccrms;
const web3Cases = [
  ['Baseline', {}],
  ['Discovery same as CCRMS', { discoveryMultLow: c.discoveryMultLow, discoveryMultHigh: c.discoveryMultHigh }],
  ['Discovery x1.25', { discoveryMultLow: 1.25, discoveryMultHigh: 1.25 }],
  ['Renewal failure +2 points', { invChurnLow: c.invChurnLow + 0.02, invChurnHigh: c.invChurnHigh + 0.02 }],
  ['Cost/tx same as CCRMS', { txCostLow: c.txCostLow, txCostHigh: c.txCostHigh }],
  ['All non-fee dynamics same as CCRMS', {
    discoveryMultLow: c.discoveryMultLow, discoveryMultHigh: c.discoveryMultHigh,
    txCostLow: c.txCostLow, txCostHigh: c.txCostHigh,
  }],
];
out.web3Sensitivity = [];
for (const [label, patch] of web3Cases) {
  resetPlatforms();
  Object.assign(PLATFORMS.web3, patch);
  out.web3Sensitivity.push({ case: label, ...compare(run(), 'web3') });
}
resetPlatforms();

// Bridge-based comparator (illustrative)
out.bridgeBased = compare(baseRes, 'bridge_based');

mkdirSync(RESULTS_DIR, { recursive: true });
const file = join(RESULTS_DIR, `monte-carlo-appendix-g${withSecondary ? '-with-secondary' : ''}.json`);
writeFileSync(file, JSON.stringify(out, null, 2) + '\n');
console.log(JSON.stringify(out, null, 2));
console.log(`Written: ${file}`);
