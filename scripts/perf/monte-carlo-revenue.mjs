/**
 * Monte Carlo creator revenue simulation (RO6 — ES-13).
 *
 * Simulates 1,000 creators over 10,000 iterations to quantify potential
 * creator savings under the CCRMS unified-rights-token model compared to
 * direct-to-fan platforms (the headline comparator), centralised streaming
 * platforms, existing Web3 marketplaces, and bridge-based solutions.
 *
 * The default run is the prototype as built: no secondary-sale stream,
 * because transfer_ownership pays creators no resale royalty (Appendix E.7).
 * --with-secondary adds the secondary-sale stream to every platform.
 *
 * Models four competing dynamics that create genuine trade-offs:
 *   1. Platform fees (direct-to-fan 8-18%, centralised 30-45%,
 *      Web3 marketplace 0-2.5%, CCRMS 1-5%)
 *   2. Discovery: a multiplier on the creator's audience, calibrated on
 *      published shares of consumption driven by platform recommendation
 *      (December 2026 revision; previously a flat, unsourced follower bonus)
 *   3. Transaction costs (card fee per payment; on-chain fee per operation)
 *   4. Subscriber churn = voluntary + involuntary (Recurly benchmarks);
 *      on-chain involuntary churn (failed renewals) has no published source,
 *      so the headline sets it equal to card platforms and the threshold
 *      at which CCRMS matches direct-to-fan is reported instead
 *
 * Results are reported as two thresholds (renewal-failure rate vs
 * direct-to-fan; streaming discovery multiplier vs centralised) and at three
 * streaming calibrations (low / central / high).
 *
 * @module monte-carlo-revenue
 *
 * Exports (CLI only):
 * - simulateCreatorRevenue — Runs the Monte Carlo simulation for all platforms.
 * - sensitivityAnalysis — Varies each parameter to measure output sensitivity.
 */

import { writeFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const RESULTS_DIR = join(__dirname, "results");

// ---------------------------------------------------------------------------
// Seeded PRNG (xoshiro128** — fast, reproducible, good quality)
// ---------------------------------------------------------------------------

function createRng(seed = 42) {
  let s = BigInt(seed);
  const next64 = () => {
    s = BigInt.asUintN(64, s + 0x9e3779b97f4a7c15n);
    let z = s;
    z = BigInt.asUintN(64, (z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n);
    z = BigInt.asUintN(64, (z ^ (z >> 27n)) * 0x94d049bb133111ebn);
    return z ^ (z >> 31n);
  };
  let s0 = Number(BigInt.asUintN(32, next64()));
  let s1 = Number(BigInt.asUintN(32, next64()));
  let s2 = Number(BigInt.asUintN(32, next64()));
  let s3 = Number(BigInt.asUintN(32, next64()));

  function random() {
    const result = Math.imul(s1, 5);
    const r = (((result << 7) | (result >>> 25)) * 9) >>> 0;
    const t = s1 << 9;
    s2 ^= s0;
    s3 ^= s1;
    s1 ^= s2;
    s0 ^= s3;
    s2 ^= t;
    s3 = (s3 << 11) | (s3 >>> 21);
    return r / 4294967296;
  }

  return { random };
}

// ---------------------------------------------------------------------------
// Distribution samplers
// ---------------------------------------------------------------------------

function normalSample(rng) {
  const u1 = rng.random() || 1e-15;
  const u2 = rng.random();
  return Math.sqrt(-2 * Math.log(u1)) * Math.cos(2 * Math.PI * u2);
}

function lognormalSample(rng, mu, sigma) {
  return Math.exp(Math.log(mu) + sigma * normalSample(rng));
}

function uniformSample(rng, low, high) {
  return low + (high - low) * rng.random();
}

function gammaSample(rng, alpha) {
  if (alpha < 1) {
    return (
      gammaSample(rng, alpha + 1) * Math.pow(rng.random() || 1e-15, 1 / alpha)
    );
  }
  const d = alpha - 1 / 3;
  const c = 1 / Math.sqrt(9 * d);
  while (true) {
    let x, v;
    do {
      x = normalSample(rng);
      v = 1 + c * x;
    } while (v <= 0);
    v = v * v * v;
    const u = rng.random() || 1e-15;
    if (u < 1 - 0.0331 * (x * x) * (x * x)) return d * v;
    if (Math.log(u) < 0.5 * x * x + d * (1 - v + Math.log(v))) return d * v;
  }
}

function betaSample(rng, a, b) {
  const x = gammaSample(rng, a);
  const y = gammaSample(rng, b);
  return x / (x + y);
}

function exponentialSample(rng, lambda) {
  return -Math.log(rng.random() || 1e-15) / lambda;
}

// ---------------------------------------------------------------------------
// Platform model parameters
// ---------------------------------------------------------------------------

const NUM_CREATORS = 1_000;
const NUM_ITERATIONS = 10_000;

/**
 * Each platform has:
 *   feeLow/feeHigh         — fraction taken by platform (uniform draw per iteration)
 *   discoveryMultLow/High  — audience multiplier from platform discovery. A share s of
 *                             consumption driven by the platform corresponds to 1 / (1 - s)
 *                             if that share is fully incremental.
 *   volChurnLow/High       — monthly voluntary churn (subscriber chooses to leave)
 *   invChurnLow/High       — monthly involuntary churn (payment or renewal fails)
 *   (legacy keys discoveryAddLow/High and churnLow/High select the pre-December
 *    additive specification; used only for the Appendix G comparison)
 *   txCostLow/High         — marginal cost per transaction in USD (uniform draw per iteration)
 */
// Churn, monthly (Recurly churn rate benchmarks, July 2026 network data:
// all industries voluntary 2.34%, involuntary 1.25%; digital media and
// entertainment voluntary 2.55%, involuntary 1.59%). The research page labels
// these "annual", but Recurly's benchmark documentation states that
// "Benchmarks apply only to monthly periods".
const VOL_CHURN = { volChurnLow: 0.0234, volChurnHigh: 0.0255 };
const CARD_INV_CHURN = { invChurnLow: 0.0125, invChurnHigh: 0.0159 };
// On-chain involuntary churn (renewal fails because the subscriber's balance
// is short): no published source. Headline: same as card platforms.
const ONCHAIN_INV_CHURN = { ...CARD_INV_CHURN };

// Streaming discovery calibrations, as audience multipliers 1 / (1 - s):
//   low     1.19  Netflix: an entirely random recommendation policy lowers
//                 engagement by 16% against the deployed recommender
//                 (Zielnicki et al. 2026; the authors call it a lower bound)
//   central 2.00  Spotify: more than half of new artist discoveries happen in
//                 programmed playlists (Spotify fan study, October 2023)
//   high    5.00  Netflix: the recommender influences choice for about 80% of
//                 hours streamed (Gomez-Uribe and Hunt 2015), if fully incremental
const STREAMING_DISCOVERY = { low: 1 / (1 - 0.16), central: 2.0, high: 5.0 };

// Direct-to-fan discovery, as audience multipliers 1 / (1 - s):
//   none     1.00  no platform discovery (creator brings the whole audience)
//   patreon  1.11  discovery tools drive over $200M a year to creators
//                  (Patreon newsroom, 3 March 2025) of about $2B a year
//                  (J. Conte, August 2025): s = 0.10
//   substack 1.33  recommendations and the app drive 25% of new paid
//                  subscriptions (Substack, 22 February 2024): s = 0.25
const DIRECT_TO_FAN_DISCOVERY = { none: 1.0, patreon: 1 / 0.9, substack: 1 / 0.75 };

const PLATFORMS = {
  direct_to_fan: {
    // Headline comparator: platforms where creators sell subscriptions and
    // one-off content directly to their own audience. Platform fees 5-15%:
    // Buy Me a Coffee 5%; Patreon 10% for creators joining after 4 Aug 2025;
    // Substack 10%; Gumroad 10% + $0.50 (5% above $20,000 a month);
    // Bandcamp 15% digital (10% physical, and after $5,000). Card processing
    // adds about 2.9% + $0.30 per payment (Patreon, Gumroad and Substack help
    // pages, accessed November 2026). Fee = 5-15% + 3% processing = 8-18%;
    // the $0.30 card fee is the cost per transaction.
    feeLow: 0.08,
    feeHigh: 0.18,
    // Uniform over the published range (none to Substack); main() also
    // reports each calibration and the multiplier at which CCRMS matches.
    discoveryMultLow: DIRECT_TO_FAN_DISCOVERY.none,
    discoveryMultHigh: DIRECT_TO_FAN_DISCOVERY.substack,
    ...VOL_CHURN,
    ...CARD_INV_CHURN,
    txCostLow: 0.3,
    txCostHigh: 0.3, // card fixed fee per payment
  },
  centralised: {
    feeLow: 0.3,
    feeHigh: 0.45,
    // Central calibration by default; main() also reports low and high, and
    // the multiplier at which CCRMS matches this platform.
    discoveryMultLow: STREAMING_DISCOVERY.central,
    discoveryMultHigh: STREAMING_DISCOVERY.central,
    ...VOL_CHURN,
    ...CARD_INV_CHURN,
    txCostLow: 0.0,
    txCostHigh: 0.0, // processing included in the platform fee
  },
  web3: {
    // Marketplace fees 0–2.5%: OpenSea 0% (promotional; originally 2.5%),
    // Blur 0%, X2Y2 0.5%, Magic Eden 2%, LooksRare 2% (Binance Research,
    // "State of NFT Marketplaces", 2023); Blur proposal for a 0.5% protocol
    // fee (The Block, 2024). Creator royalties are income to the creator,
    // not a cost, so they are excluded. (Previously 7.5–15%, uncited.)
    feeLow: 0.0,
    feeHigh: 0.025,
    // Assumption (no published source): marketplace discovery as for
    // direct-to-fan platforms; on-chain renewals as for CCRMS.
    discoveryMultLow: 1.0,
    discoveryMultHigh: 1 / 0.9,
    ...VOL_CHURN,
    ...ONCHAIN_INV_CHURN,
    txCostLow: 0.005,
    txCostHigh: 0.005, // gas fees per tx (~$0.005 L2)
  },
  bridge_based: {
    feeLow: 0.08,
    feeHigh: 0.15,
    // Illustrative comparator (Appendix G only); all parameters assumed.
    discoveryMultLow: 1.0,
    discoveryMultHigh: 1 / 0.9,
    ...VOL_CHURN,
    ...ONCHAIN_INV_CHURN,
    txCostLow: 0.02,
    txCostHigh: 0.02, // bridge + gas fees
  },
  ccrms: {
    feeLow: 0.01,
    feeHigh: 0.05,
    // No discovery layer: creators bring their own audience.
    discoveryMultLow: 1.0,
    discoveryMultHigh: 1.0,
    ...VOL_CHURN,
    ...ONCHAIN_INV_CHURN,
    // Measured transaction fees on the test network: 0.004-0.009 UNIT per
    // operation (results/fee-report.json, 15 Oct 2026), valued at $1 per UNIT.
    txCostLow: 0.004,
    txCostHigh: 0.009,
  },
};

const STREAM_WEIGHTS = {
  subscription: 0.5,
  ppv: 0.3,
  secondary: 0.2,
};

/** Comparators reported against CCRMS (headline first). */
const COMPARATORS = ["direct_to_fan", "centralised"];

const DEFAULT_PARAMS = {
  // Creator base audience (before discovery)
  audienceMu: 1_000,
  audienceSigma: 2.0,
  // Content price per unit
  priceLow: 1.0,
  priceHigh: 50.0,
  // Subscription adoption rate: beta(a, b). Patreon's data science lead puts
  // the share of a creator's audience that becomes paying members at
  // 0.005-2.5% (Patreon Creator Hub). Beta(1.5, 98.5): mean 1.5%, about 95%
  // of draws below 3.7%. (Previously Beta(2, 5), mean 28.6%, unsourced.)
  subAlpha: 1.5,
  subBeta: 98.5,
  // PPV conversion rate: beta(a, b). No published source, so set equal to
  // subscription conversion: Beta(1.5, 98.5), mean 1.5%.
  // (Previously Beta(1, 10), mean 9.1%.)
  ppvAlpha: 1.5,
  ppvBeta: 98.5,
  // Secondary-sale probability: exponential with rate lambda (mean 1/lambda),
  // capped at 1.0. lambda = 100 gives a mean of 1%, the same order as the
  // conversion rates above. (Previously lambda = 10, mean 10%; before commit
  // 52454ea, 0.1, mean 10, so about 90% of draws hit the cap.)
  resaleLambda: 100,
  // Subscription period (months) — churn compounds over this duration
  subMonths: 12,
  // Simulation dimensions
  nCreators: NUM_CREATORS,
  nIterations: NUM_ITERATIONS,
};

// ---------------------------------------------------------------------------
// Core simulation
// ---------------------------------------------------------------------------

/**
 * Runs the Monte Carlo simulation for all platform types.
 *
 * For each (iteration, creator) pair, draws base audience, price, conversion
 * rates, then applies platform-specific discovery, churn, fees, and tx costs.
 *
 * @returns Object mapping platform name to a flat Float64Array of shape
 *          (nIterations × nCreators) with net creator revenue in USD.
 */
function simulateCreatorRevenue(params = DEFAULT_PARAMS, rng = createRng(42)) {
  const n = params.nCreators;
  const iters = params.nIterations;
  const len = iters * n;

  // Pre-compute base creator attributes per (iteration, creator)
  const baseAudience = new Float64Array(len);
  const price = new Float64Array(len);
  const subRate = new Float64Array(len);
  const ppvRate = new Float64Array(len);
  const resaleProb = new Float64Array(len);

  for (let i = 0; i < len; i++) {
    baseAudience[i] = lognormalSample(
      rng,
      params.audienceMu,
      params.audienceSigma,
    );
    price[i] = uniformSample(rng, params.priceLow, params.priceHigh);
    subRate[i] = betaSample(rng, params.subAlpha, params.subBeta);
    ppvRate[i] = betaSample(rng, params.ppvAlpha, params.ppvBeta);
    resaleProb[i] = Math.min(exponentialSample(rng, params.resaleLambda), 1.0);
  }

  const results = {};

  for (const [platform, cfg] of Object.entries(PLATFORMS)) {
    const net = new Float64Array(len);

    for (let i = 0; i < iters; i++) {
      // Per-iteration platform draws
      const feeRate = uniformSample(rng, cfg.feeLow, cfg.feeHigh);
      const legacy = cfg.discoveryAddLow !== undefined;
      const discovery = legacy
        ? uniformSample(rng, cfg.discoveryAddLow, cfg.discoveryAddHigh)
        : uniformSample(rng, cfg.discoveryMultLow, cfg.discoveryMultHigh);
      const churnRate = cfg.churnLow !== undefined
        ? uniformSample(rng, cfg.churnLow, cfg.churnHigh)
        : uniformSample(rng, cfg.volChurnLow, cfg.volChurnHigh) +
          uniformSample(rng, cfg.invChurnLow, cfg.invChurnHigh);
      const txCost = uniformSample(rng, cfg.txCostLow, cfg.txCostHigh);
      const retention = 1.0 - feeRate;

      // Subscriber retention over the subscription period (compounding monthly churn)
      const retainedFraction = Math.pow(1 - churnRate, params.subMonths);

      const base = i * n;
      for (let c = 0; c < n; c++) {
        const idx = base + c;

        // Effective audience = base audience x discovery multiplier
        // (legacy specification: base audience + flat discovery bonus)
        const audience = legacy
          ? baseAudience[idx] + discovery
          : baseAudience[idx] * discovery;

        // Subscription revenue (affected by churn — only retained subscribers pay full period)
        const subRevGross =
          audience *
          subRate[idx] *
          price[idx] *
          STREAM_WEIGHTS.subscription *
          retainedFraction;

        // PPV revenue (one-time, not affected by churn)
        const ppvRevGross =
          audience * ppvRate[idx] * price[idx] * STREAM_WEIGHTS.ppv;

        // Secondary sales (one-time, not affected by churn)
        const secRevGross =
          audience * resaleProb[idx] * price[idx] * STREAM_WEIGHTS.secondary;

        const grossRevenue = subRevGross + ppvRevGross + secRevGross;

        // Total transactions = subscribers + PPV buyers + secondary buyers
        // (no secondary buyers when the secondary-sale stream is switched off)
        const totalTx =
          audience *
          (subRate[idx] +
            ppvRate[idx] +
            (STREAM_WEIGHTS.secondary > 0 ? resaleProb[idx] : 0));

        // Net = gross × (1 - platform fee) − transaction costs
        net[idx] = Math.max(
          0,
          grossRevenue * retention - totalTx * txCost,
        );
      }
    }

    results[platform] = net;
  }

  return results;
}

// ---------------------------------------------------------------------------
// Analysis helpers
// ---------------------------------------------------------------------------

function percentile(arr, p) {
  const sorted = Float64Array.from(arr).sort();
  const idx = (p / 100) * (sorted.length - 1);
  const lo = Math.floor(idx);
  const hi = Math.ceil(idx);
  if (lo === hi) return sorted[lo];
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo);
}

function summarisePlatform(name, net, nCreators, nIterations) {
  const meanPerCreator = new Float64Array(nCreators);
  for (let c = 0; c < nCreators; c++) {
    let sum = 0;
    for (let i = 0; i < nIterations; i++) sum += net[i * nCreators + c];
    meanPerCreator[c] = sum / nIterations;
  }

  const totalPerIter = new Float64Array(nIterations);
  for (let i = 0; i < nIterations; i++) {
    let sum = 0;
    const base = i * nCreators;
    for (let c = 0; c < nCreators; c++) sum += net[base + c];
    totalPerIter[i] = sum;
  }

  const mean = meanPerCreator.reduce((a, b) => a + b, 0) / nCreators;
  const sorted = Float64Array.from(meanPerCreator).sort();
  const median = sorted[Math.floor(nCreators / 2)];
  const variance =
    meanPerCreator.reduce((a, v) => a + (v - mean) ** 2, 0) / nCreators;

  return {
    platform: name,
    meanCreatorRevenue: mean,
    medianCreatorRevenue: median,
    // Median over all (iteration, creator) scenarios; the figure reported in
    // the dissertation (Chapter 7, Monte Carlo table). medianCreatorRevenue above is the median of
    // per-creator means, which averages out scenario variance.
    medianScenarioRevenue: percentile(net, 50),
    stdCreatorRevenue: Math.sqrt(variance),
    p5CreatorRevenue: percentile(meanPerCreator, 5),
    p95CreatorRevenue: percentile(meanPerCreator, 95),
    meanTotalRevenue: totalPerIter.reduce((a, b) => a + b, 0) / nIterations,
    ci95Low: percentile(totalPerIter, 2.5),
    ci95High: percentile(totalPerIter, 97.5),
  };
}

function computeSavings(summaries) {
  const ccrms = summaries.find((s) => s.platform === "ccrms");
  return summaries
    .filter((s) => s.platform !== "ccrms")
    .map((s) => {
      const absSaving = ccrms.meanCreatorRevenue - s.meanCreatorRevenue;
      const pctSaving = s.meanCreatorRevenue
        ? (absSaving / s.meanCreatorRevenue) * 100
        : 0;
      return {
        vsPlatform: s.platform,
        absoluteSavingUsd: absSaving,
        percentageSaving: pctSaving,
      };
    });
}

/** Fraction of (iteration, creator) pairs where CCRMS beats the alternative. */
function breakEvenAnalysis(results, nCreators, nIterations) {
  const ccrms = results.ccrms;
  const len = nCreators * nIterations;
  const breakEven = {};
  for (const [platform, net] of Object.entries(results)) {
    if (platform === "ccrms") continue;
    let wins = 0;
    for (let i = 0; i < len; i++) {
      if (ccrms[i] > net[i]) wins++;
    }
    breakEven[platform] = wins / len;
  }
  return breakEven;
}

/**
 * Analyses which creator audience sizes favour CCRMS vs centralised.
 * Buckets creators by base audience size and reports win rate per bucket.
 */
function creatorSizeAnalysis(results, params, rng, other = "centralised") {
  // Re-run with a fresh RNG to get matched base audiences
  const analysisRng = createRng(42);
  const n = params.nCreators;
  const iters = params.nIterations;
  const len = iters * n;

  // Regenerate base audiences (same seed = same draws)
  const baseAudience = new Float64Array(len);
  for (let i = 0; i < len; i++) {
    baseAudience[i] = lognormalSample(
      analysisRng,
      params.audienceMu,
      params.audienceSigma,
    );
    // consume the other draws to stay in sync
    uniformSample(analysisRng, params.priceLow, params.priceHigh);
    betaSample(analysisRng, params.subAlpha, params.subBeta);
    betaSample(analysisRng, params.ppvAlpha, params.ppvBeta);
    Math.min(exponentialSample(analysisRng, params.resaleLambda), 1.0);
  }

  const buckets = [
    { label: "tiny (<100)", lo: 0, hi: 100 },
    { label: "small (100-500)", lo: 100, hi: 500 },
    { label: "medium (500-2k)", lo: 500, hi: 2_000 },
    { label: "large (2k-10k)", lo: 2_000, hi: 10_000 },
    { label: "huge (10k-100k)", lo: 10_000, hi: 100_000 },
    { label: "mega (100k+)", lo: 100_000, hi: Infinity },
  ];

  const ccrms = results.ccrms;
  const cent = results[other];

  return buckets
    .map(({ label, lo, hi }) => {
      let wins = 0,
        total = 0;
      let ccrmsMean = 0,
        centMean = 0;
      for (let i = 0; i < len; i++) {
        if (baseAudience[i] >= lo && baseAudience[i] < hi) {
          total++;
          if (ccrms[i] > cent[i]) wins++;
          ccrmsMean += ccrms[i];
          centMean += cent[i];
        }
      }
      return {
        bucket: label,
        count: total,
        ccrmsWinRate: total ? wins / total : 0,
        ccrmsMeanRev: total ? ccrmsMean / total : 0,
        centMeanRev: total ? centMean / total : 0,
        vs: other,
      };
    })
    .filter((b) => b.count > 0);
}

// ---------------------------------------------------------------------------
// Sensitivity analysis
// ---------------------------------------------------------------------------

const SENSITIVITY_PARAMS = {
  audienceMu: [500, 1_000, 2_000, 5_000],
  audienceSigma: [1.0, 1.5, 2.0, 3.0],
  priceLow: [0.5, 1.0, 2.0, 5.0],
  priceHigh: [20.0, 50.0, 100.0, 200.0],
  subAlpha: [1.0, 2.0, 3.0, 5.0],
  ppvAlpha: [0.5, 1.0, 2.0, 3.0],
  resaleLambda: [5, 10, 20, 50],
  subMonths: [1, 6, 12, 24],
};

function sensitivityAnalysis() {
  const rows = [];
  for (const [paramName, values] of Object.entries(SENSITIVITY_PARAMS)) {
    for (const val of values) {
      const p = {
        ...DEFAULT_PARAMS,
        nCreators: 200,
        nIterations: 2_000,
        [paramName]: val,
      };
      const rng = createRng(42);
      const res = simulateCreatorRevenue(p, rng);

      const len = p.nCreators * p.nIterations;
      let ccrmsMean = 0,
        centMean = 0,
        d2fMean = 0;
      let ccrmsWins = 0,
        d2fWins = 0;
      for (let i = 0; i < len; i++) {
        ccrmsMean += res.ccrms[i];
        centMean += res.centralised[i];
        d2fMean += res.direct_to_fan[i];
        if (res.ccrms[i] > res.centralised[i]) ccrmsWins++;
        if (res.ccrms[i] > res.direct_to_fan[i]) d2fWins++;
      }
      ccrmsMean /= len;
      centMean /= len;
      d2fMean /= len;

      rows.push({
        parameter: paramName,
        value: val,
        ccrmsMeanRevenue: ccrmsMean,
        centralisedMeanRevenue: centMean,
        savingPctVsCentralised: centMean
          ? ((ccrmsMean - centMean) / centMean) * 100
          : 0,
        ccrmsWinRate: ccrmsWins / len,
        directToFanMeanRevenue: d2fMean,
        savingPctVsDirectToFan: d2fMean ? ((ccrmsMean - d2fMean) / d2fMean) * 100 : 0,
        ccrmsWinRateVsDirectToFan: d2fWins / len,
      });
    }
  }
  return rows;
}

// ---------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------

function fmt(n) {
  return n.toLocaleString("en-US", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });
}
function pad(s, w) {
  return String(s).padStart(w);
}
function padEnd(s, w) {
  return String(s).padEnd(w);
}

function printSummary(summaries, savings, breakEven, sizeAnalysis) {
  console.log("\n" + "=".repeat(78));
  console.log(
    "MONTE CARLO CREATOR REVENUE SIMULATION — RESULTS (with competing dynamics)",
  );
  console.log(
    `  Creators: ${NUM_CREATORS.toLocaleString()}  |  Iterations: ${NUM_ITERATIONS.toLocaleString()}`,
  );
  console.log("  Dynamics: discovery effects, churn, tx costs, platform fees");
  console.log("=".repeat(78));

  console.log(
    `\n${padEnd("Platform", 16)} ${padEnd("Mean Rev ($)", 14)} ${padEnd("Median ($)", 12)} ${padEnd("Std ($)", 12)} ${padEnd("P5 ($)", 12)} ${padEnd("P95 ($)", 12)}`,
  );
  console.log("-".repeat(78));
  for (const s of summaries) {
    console.log(
      `${padEnd(s.platform, 16)} ${pad(fmt(s.meanCreatorRevenue), 12)} ${pad(fmt(s.medianCreatorRevenue), 10)} ${pad(fmt(s.stdCreatorRevenue), 10)} ${pad(fmt(s.p5CreatorRevenue), 10)} ${pad(fmt(s.p95CreatorRevenue), 10)}`,
    );
  }

  console.log(
    `\n${padEnd("Platform", 16)} ${padEnd("95% CI Low ($)", 16)} ${padEnd("95% CI High ($)", 16)}`,
  );
  console.log("-".repeat(48));
  for (const s of summaries) {
    console.log(
      `${padEnd(s.platform, 16)} ${pad(fmt(s.ci95Low), 14)} ${pad(fmt(s.ci95High), 14)}`,
    );
  }

  console.log("\n--- CCRMS Savings vs Other Platforms ---");
  for (const sv of savings) {
    const sign = sv.percentageSaving >= 0 ? "+" : "";
    console.log(
      `  vs ${padEnd(sv.vsPlatform, 14)}: ${sign}$${pad(fmt(sv.absoluteSavingUsd), 12)}/creator  (${sign}${sv.percentageSaving.toFixed(1)}%)`,
    );
  }

  console.log(
    "\n--- Break-Even Analysis (fraction where CCRMS > alternative) ---",
  );
  for (const [platform, frac] of Object.entries(breakEven)) {
    console.log(
      `  vs ${padEnd(platform, 14)}: ${(frac * 100).toFixed(1)}% of scenarios`,
    );
  }

  console.log(
    `\n--- Creator Size Analysis (CCRMS vs ${sizeAnalysis[0].vs} by audience bucket) ---`,
  );
  console.log(
    `  ${padEnd("Bucket", 22)} ${padEnd("Scenarios", 12)} ${padEnd("CCRMS Win%", 12)} ${padEnd("CCRMS Mean ($)", 16)} ${padEnd("Cent. Mean ($)", 16)}`,
  );
  console.log("  " + "-".repeat(76));
  for (const b of sizeAnalysis) {
    console.log(
      `  ${padEnd(b.bucket, 22)} ${pad(b.count.toLocaleString(), 10)} ${pad((b.ccrmsWinRate * 100).toFixed(1) + "%", 10)} ${pad(fmt(b.ccrmsMeanRev), 14)} ${pad(fmt(b.centMeanRev), 14)}`,
    );
  }

  console.log("=".repeat(78));
}

function toCsvRow(obj) {
  return Object.values(obj)
    .map((v) => (typeof v === "string" ? v : String(v)))
    .join(",");
}

function writeCsv(filename, rows) {
  if (!rows.length) return;
  const header = Object.keys(rows[0]).join(",");
  const body = rows.map(toCsvRow).join("\n");
  const path = join(RESULTS_DIR, filename);
  writeFileSync(path, header + "\n" + body + "\n");
  console.log(`  Written: ${path}`);
}

// ---------------------------------------------------------------------------
// Thresholds and streaming calibrations (December 2026 specification)
// ---------------------------------------------------------------------------

function meanOf(arr) {
  let s = 0;
  for (let i = 0; i < arr.length; i++) s += arr[i];
  return s / arr.length;
}

function winRate(a, b) {
  let w = 0;
  for (let i = 0; i < a.length; i++) if (a[i] > b[i]) w++;
  return w / a.length;
}

/** Runs the model with platform overrides applied, then restores them. */
function runWith(params, seed, overrides) {
  const saved = {};
  for (const [k, v] of Object.entries(overrides)) {
    saved[k] = { ...PLATFORMS[k] };
    Object.assign(PLATFORMS[k], v);
  }
  try {
    return simulateCreatorRevenue(params, createRng(seed));
  } finally {
    for (const [k, v] of Object.entries(saved)) PLATFORMS[k] = v;
  }
}

/**
 * Bisection on one scalar: returns x in [lo, hi] at which
 * mean(CCRMS) = mean(comparator), given gap(x) = mean(CCRMS) - mean(comp)
 * changes sign over the interval (null otherwise).
 */
function bisect(gap, lo, hi, tol) {
  let glo = gap(lo), ghi = gap(hi);
  if (Math.sign(glo) === Math.sign(ghi)) return null;
  while (hi - lo > tol) {
    const mid = (lo + hi) / 2;
    const g = gap(mid);
    if (Math.sign(g) === Math.sign(glo)) { lo = mid; glo = g; } else { hi = mid; ghi = g; }
  }
  return (lo + hi) / 2;
}

/** On-chain involuntary churn at which CCRMS matches direct-to-fan. */
function renewalFailureThreshold(params, seed) {
  return bisect((x) => {
    const r = runWith(params, seed, { ccrms: { invChurnLow: x, invChurnHigh: x } });
    return meanOf(r.ccrms) - meanOf(r.direct_to_fan);
  }, 0, 0.2, 1e-4);
}

/** Discovery multiplier of `other` at which CCRMS matches it. */
function discoveryThreshold(params, seed, other = "centralised") {
  return bisect((m) => {
    const r = runWith(params, seed, { [other]: { discoveryMultLow: m, discoveryMultHigh: m } });
    return meanOf(r.ccrms) - meanOf(r[other]);
  }, 1, 10, 1e-3);
}

/** CCRMS against `other` at each published discovery calibration. */
function discoveryCalibrations(params, seed, other, table) {
  return Object.entries(table).map(([name, m]) => {
    const r = runWith(params, seed, { [other]: { discoveryMultLow: m, discoveryMultHigh: m } });
    const c = meanOf(r.ccrms), o = meanOf(r[other]);
    return {
      vs: other,
      calibration: name,
      multiplier: m,
      ccrmsMean: c,
      comparatorMean: o,
      advantagePct: (c / o - 1) * 100,
      winRate: winRate(r.ccrms, r[other]),
    };
  });
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

function main() {
  const args = process.argv.slice(2);
  const seed = parseInt(
    args.find((_, i, a) => a[i - 1] === "--seed") || "42",
    10,
  );
  const noSensitivity = args.includes("--no-sensitivity");
  const noCsv = args.includes("--no-csv");
  // Default: the prototype as built, with no secondary-sale stream
  // (transfer_ownership pays creators no resale royalty; Appendix E.7).
  // --with-secondary: credit every platform with a secondary-sale stream.
  const withSecondary = args.includes("--with-secondary");
  if (!withSecondary) STREAM_WEIGHTS.secondary = 0;
  const suffix = withSecondary ? "-with-secondary" : "";

  const rng = createRng(seed);
  const params = { ...DEFAULT_PARAMS };

  console.log("Running main simulation (with discovery, churn, tx costs)...");
  const results = simulateCreatorRevenue(params, rng);

  const summaries = Object.entries(results).map(([name, net]) =>
    summarisePlatform(name, net, params.nCreators, params.nIterations),
  );
  const savings = computeSavings(summaries);
  const breakEven = breakEvenAnalysis(
    results,
    params.nCreators,
    params.nIterations,
  );
  const sizeAnalyses = COMPARATORS.map((c) =>
    creatorSizeAnalysis(results, params, rng, c),
  );
  const sizeAnalysis = sizeAnalyses.flat();
  printSummary(summaries, savings, breakEven, sizeAnalyses[0]);
  console.log(`\n--- Creator Size Analysis (CCRMS vs ${COMPARATORS[1]} by audience bucket) ---`);
  for (const b of sizeAnalyses[1]) {
    console.log(
      `  ${padEnd(b.bucket, 22)} ${pad(b.count.toLocaleString(), 10)} ${pad((b.ccrmsWinRate * 100).toFixed(1) + "%", 10)} ${pad(fmt(b.ccrmsMeanRev), 14)} ${pad(fmt(b.centMeanRev), 14)}`,
    );
  }

  console.log("\n--- Discovery calibrations ---");
  const calibrations = [
    ...discoveryCalibrations(params, seed, "direct_to_fan", DIRECT_TO_FAN_DISCOVERY),
    ...discoveryCalibrations(params, seed, "centralised", STREAMING_DISCOVERY),
  ];
  for (const c of calibrations) {
    console.log(
      `  vs ${padEnd(c.vs, 14)} ${padEnd(c.calibration, 9)} x${c.multiplier.toFixed(2)}: ${c.advantagePct >= 0 ? "+" : ""}${c.advantagePct.toFixed(1)}%  (CCRMS wins ${(c.winRate * 100).toFixed(1)}%)`,
    );
  }
  console.log("\n--- Thresholds (CCRMS mean = comparator mean) ---");
  const renewalT = renewalFailureThreshold(params, seed);
  const discoveryT = discoveryThreshold(params, seed, "centralised");
  const d2fDiscoveryT = discoveryThreshold(params, seed, "direct_to_fan");
  const fmtM = (m) => (m === null ? "none in x1-x10" : "x" + m.toFixed(3));
  console.log(`  On-chain renewal failure vs direct_to_fan: ${renewalT === null ? "none in 0-20%" : (renewalT * 100).toFixed(2) + "% a month"}`);
  console.log(`  Direct-to-fan discovery multiplier vs direct_to_fan: ${fmtM(d2fDiscoveryT)}`);
  console.log(`  Streaming discovery multiplier vs centralised: ${fmtM(discoveryT)}`);
  const thresholds = {
    seed,
    grid: { nCreators: params.nCreators, nIterations: params.nIterations },
    withSecondary,
    renewalFailureVsDirectToFan: renewalT,
    directToFanMultiplierVsDirectToFan: d2fDiscoveryT,
    streamingMultiplierVsCentralised: discoveryT,
    discoveryCalibrations: calibrations,
  };

  let sensitivity = [];
  if (!noSensitivity) {
    console.log("\nRunning sensitivity analysis...");
    sensitivity = sensitivityAnalysis();
    console.log(`  ${sensitivity.length} parameter combinations evaluated.`);
  }

  if (!noCsv) {
    mkdirSync(RESULTS_DIR, { recursive: true });
    writeCsv(
      `monte-carlo-summary${suffix}.csv`,
      summaries.map((s) => ({
        platform: s.platform,
        mean_creator_revenue: s.meanCreatorRevenue,
        median_of_creator_means: s.medianCreatorRevenue,
        median_scenario_revenue: s.medianScenarioRevenue,
        std_creator_revenue: s.stdCreatorRevenue,
        p5_creator_revenue: s.p5CreatorRevenue,
        p95_creator_revenue: s.p95CreatorRevenue,
        mean_total_revenue: s.meanTotalRevenue,
        ci_95_low: s.ci95Low,
        ci_95_high: s.ci95High,
      })),
    );
    writeCsv(
      `monte-carlo-savings${suffix}.csv`,
      savings.map((s) => ({
        vs_platform: s.vsPlatform,
        absolute_saving_usd: s.absoluteSavingUsd,
        percentage_saving: s.percentageSaving,
      })),
    );
    writeCsv(
      `monte-carlo-size-analysis${suffix}.csv`,
      sizeAnalysis.map((b) => ({
        bucket: b.bucket,
        scenario_count: b.count,
        vs_platform: b.vs,
        ccrms_win_rate: b.ccrmsWinRate,
        ccrms_mean_revenue: b.ccrmsMeanRev,
        comparator_mean_revenue: b.centMeanRev,
      })),
    );
    const tfile = join(RESULTS_DIR, `monte-carlo-thresholds${suffix}.json`);
    writeFileSync(tfile, JSON.stringify(thresholds, null, 2) + "\n");
    console.log(`  Written: ${tfile}`);
    if (sensitivity.length) {
      writeCsv(
        `monte-carlo-sensitivity${suffix}.csv`,
        sensitivity.map((s) => ({
          parameter: s.parameter,
          value: s.value,
          ccrms_mean_revenue: s.ccrmsMeanRevenue,
          centralised_mean_revenue: s.centralisedMeanRevenue,
          saving_pct_vs_centralised: s.savingPctVsCentralised,
          ccrms_win_rate: s.ccrmsWinRate,
          direct_to_fan_mean_revenue: s.directToFanMeanRevenue,
          saving_pct_vs_direct_to_fan: s.savingPctVsDirectToFan,
          ccrms_win_rate_vs_direct_to_fan: s.ccrmsWinRateVsDirectToFan,
        })),
      );
    }
  }

  console.log("\nDone.");
}

// Run main() only when executed directly, so monte-carlo-appendix-g.mjs can
// import the model without re-running the headline simulation.
if (import.meta.url === pathToFileURL(process.argv[1]).href) main();

export {
  simulateCreatorRevenue,
  DEFAULT_PARAMS,
  PLATFORMS,
  STREAMING_DISCOVERY,
  DIRECT_TO_FAN_DISCOVERY,
  runWith,
  meanOf,
  winRate,
  bisect,
  STREAM_WEIGHTS,
  COMPARATORS,
  createRng,
  lognormalSample,
  uniformSample,
  betaSample,
  exponentialSample,
};
