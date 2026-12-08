# Monte Carlo Creator Revenue Simulation: Findings

This document describes the method and current results of `monte-carlo-revenue.mjs` and `monte-carlo-appendix-g.mjs`. It matches Section 7.2 and Appendix G of the dissertation.

## Revision of December 2026

Two inputs that had no published source, and that drove the headline results, are now calibrated on published data:

1. **Churn is split into voluntary and involuntary churn** (Recurly churn rate benchmarks, July 2026 network data). Every platform has voluntary churn of 2.34-2.55% a month (all industries to digital media and entertainment). Card platforms add involuntary churn of 1.25-1.59% a month from failed payments. Recurly's research page labels these figures annual, but its benchmark documentation states that "Benchmarks apply only to monthly periods". On-chain involuntary churn (a renewal that fails because the subscriber's balance is short) has no published source; the default run sets it equal to card platforms, and the rate at which CCRMS matches direct-to-fan platforms is reported instead. Previously CCRMS was assumed to churn at 4-8% a month against 2-5% for card platforms.
2. **Discovery is a multiplier on the creator's audience**, not a flat number of added followers. Platforms report discovery as a share s of consumption or of new subscriptions, which corresponds to a multiplier of 1 / (1 - s) if that share is fully incremental. Previously, centralized platforms added 500-3,000 followers, which produced the audience-size crossover near 5,000 followers; that crossover was a consequence of the flat bonus rather than an independent finding.

Results are now reported as thresholds: the renewal-failure rate and the discovery multipliers at which CCRMS matches each comparator. Run with the pre-December settings, the new code reproduces the earlier results exactly (`specificationComparison` in `monte-carlo-appendix-g.json`).

A bug in the Appendix G Web3 sensitivity was fixed at the same time: the "Cost/tx same as CCRMS" case set a parameter the model does not read, so that row repeated the baseline.

Results produced before this revision (-2.4% against direct-to-fan; +9.3% against centralized streaming above about 5,000 followers) should not be used.

## Method

The simulation draws 1,000 creators in each of 10,000 iterations (seed 42, xoshiro128**). Creator attributes are redrawn in every iteration, so each platform is evaluated on the same ten million independent creator-scenarios. For each scenario:

- effective audience = base audience x platform discovery multiplier
- gross revenue = audience x price x (0.5 x subscription rate x retention + 0.3 x PPV rate + 0.2 x secondary-sale rate); the secondary term is zero in the default run
- retention = (1 - monthly voluntary churn - monthly involuntary churn) ^ 12, applied to subscriptions only
- net revenue = gross x (1 - platform fee) - transactions x cost per transaction

Because discovery multiplies the audience, the comparison between platforms does not depend on audience size (see "By base audience"). Win rates are close to 0% or 100% for the same reason: scenario-to-scenario variation largely cancels between platforms. Mean differences and thresholds are therefore the reported results.

### Creator parameters (per creator, per iteration)

| Parameter | Distribution | Source |
|---|---|---|
| Base audience | Log-normal, median 1,000, sigma 2 | assumption; no longer affects the comparison |
| Content price | Uniform $1-$50 | assumption |
| Subscription adoption | Beta(1.5, 98.5), mean 1.5% | Patreon Creator Hub: 0.005-2.5% of an audience become paying members |
| PPV conversion | Beta(1.5, 98.5), mean 1.5% | assumption, set equal to subscription adoption |
| Secondary-sale probability | Exponential, rate 100 (mean 1%), capped at 1; off by default | assumption |
| Stream weights | Subscription 50%, PPV 30%, secondary 20% | assumption |

### Platform parameters (drawn uniformly once per iteration)

| Platform | Fee | Discovery multiplier | Voluntary churn | Involuntary churn | Cost/tx |
|---|---|---|---|---|---|
| Direct-to-fan (headline) | 8-18% | x1.00-1.33 | 2.34-2.55% | 1.25-1.59% | $0.30 |
| Centralized streaming | 30-45% | x2.00 (central; see below) | 2.34-2.55% | 1.25-1.59% | $0 |
| Web3 marketplace | 0-2.5% | x1.00-1.11* | 2.34-2.55% | 1.25-1.59%* | $0.005* |
| Bridge-based (illustrative) | 8-15%* | x1.00-1.11* | 2.34-2.55% | 1.25-1.59%* | $0.020* |
| CCRMS | 1-5%* | x1.00 | 2.34-2.55% | 1.25-1.59%* | $0.004-0.009 |

\* Modeling assumption with no published source. On-chain involuntary churn is set equal to card platforms in the default run.

### Discovery calibrations

| Comparator | Calibration | Multiplier | Source |
|---|---|---|---|
| Direct-to-fan | none | x1.00 | no platform discovery |
| Direct-to-fan | Patreon | x1.11 | discovery tools drive over $200M a year to creators (Patreon newsroom, 3 March 2025) of about $2B a year (J. Conte, August 2025): s = 0.10 |
| Direct-to-fan | Substack | x1.33 | recommendations and the app drive 25% of new paid subscriptions (Substack, 22 February 2024): s = 0.25 |
| Centralized | low | x1.19 | an entirely random recommendation policy lowers Netflix engagement by 16% against the deployed recommender; the authors call this a lower bound (Zielnicki et al., arXiv:2511.07280, 2026) |
| Centralized | central | x2.00 | more than half of new artist discoveries on Spotify happen in programmed playlists (Spotify fan study, October 2023 data) |
| Centralized | high | x5.00 | the Netflix recommender influences choice for about 80% of hours streamed (Gomez-Uribe and Hunt, ACM TMIS 6(4), 2015), if fully incremental |

These sources measure the share of consumption or subscriptions that a platform drives, not the audience a creator would otherwise lack, so the multipliers are upper readings of the incremental effect, except the Netflix lower bound.

Direct-to-fan fees: platform fee 5-15% (Buy Me a Coffee 5%; Patreon 10% for creators joining after 4 August 2025; Substack 10%; Gumroad 10% plus $0.50, 5% above $20,000 a month; Bandcamp 15% on digital sales) plus card processing of about 2.9% + $0.30 per payment (Patreon, Gumroad and Substack help pages, accessed November 2026), giving 8-18% and a $0.30 fixed fee per payment. Centralized fees follow platform documentation; Web3 fees follow Binance Research (2023) and The Block (2024). The CCRMS fee is an allowance for protocol or treasury fees, not a measured cost.

## Results: prototype as built (default run, 1,000 x 10,000)

### Thresholds

| Threshold (CCRMS mean = comparator mean) | Value |
|---|---|
| Direct-to-fan discovery multiplier | x1.165 (the platform's discovery adds 16.5% to the audience) |
| On-chain renewal failure against direct-to-fan | 1.40% a month (card platforms: 1.25-1.59%) |
| Centralized streaming discovery multiplier | x1.547 (discovery adds 55% to the audience) |

CCRMS's lower fees are worth a fixed share of audience: about 16.5% against direct-to-fan platforms and about 55% against centralized streaming. A platform whose discovery brings a creator more than that earns the creator more than CCRMS, at any audience size.

### At each calibration

| Comparator | Calibration | CCRMS mean advantage |
|---|---|---|
| Direct-to-fan | none (x1.00) | +16.5% |
| Direct-to-fan | Patreon (x1.11) | +4.8% |
| Direct-to-fan | Substack (x1.33) | -12.6% |
| Centralized | low (x1.19) | +30.0% |
| Centralized | central (x2.00) | -22.6% |
| Centralized | high (x5.00) | -69.0% |

### Default run

| Platform | Mean revenue per creator | Median scenario revenue | Central 95% range of total revenue |
|---|---|---|---|
| Direct-to-fan | $1,669 | $147 | $1.07M-$2.74M |
| Centralized streaming (central) | $2,153 | $198 | $1.42M-$3.50M |
| Web3 marketplace | $1,791 | $165 | $1.21M-$2.90M |
| Bridge-based (illustrative) | $1,602 | $147 | $1.08M-$2.59M |
| CCRMS | $1,666 | $153 | $1.13M-$2.67M |

The 95% ranges are the 2.5th-97.5th percentiles of simulated total revenue across iterations. They describe spread in the simulation, not confidence intervals for a real-world quantity.

| Comparison | CCRMS mean advantage |
|---|---|
| vs direct-to-fan (x1.00-1.33) | -0.2% |
| vs centralized streaming (central, x2.00) | -22.6% |
| vs Web3 marketplace | -7.0% |
| vs bridge-based (illustrative) | +4.0% |

### By base audience

On the Appendix G grid (200 creators x 2,000 iterations), CCRMS's mean advantage is the same in every audience bucket from under 100 to over 100,000 followers: about +0.2% against direct-to-fan and -22.6% against centralized streaming. The audience distribution therefore does not affect the comparison (sensitivity grid: median audience 500-5,000 and sigma 1-3 all give -22.7% to -23.1% against centralized streaming).

### Other sensitivities (Appendix G grid)

- CCRMS fee: CCRMS matches direct-to-fan at a fee of about 3.3% (+0.3% at 3%, -0.8% at 4%); against centralized streaming at the central calibration it trails even at 1% (-21.1%).
- On-chain renewal failure: +10.0% against direct-to-fan at 0%, -9.0% at 3%, -18.4% at 5% a month.
- Content price: with prices up to $20, CCRMS leads direct-to-fan by 7.1%, because the $0.30 card fee is a larger share of a cheap payment; with prices up to $200 it trails by 3.0%.
- Subscription period has little effect now that churn is the same on every platform (-0.7% at one month, +1.3% at 24 months, against direct-to-fan).
- Web3 marketplace: -6.8% at baseline; -1.7% with all non-fee dynamics the same as CCRMS; +5.1% if on-chain renewals fail 2 points more often on Web3 marketplaces.

### Pre-December specification, for comparison (Appendix G grid)

| Specification | vs direct-to-fan | vs centralized streaming |
|---|---|---|
| December 2026 | +0.2% | -22.7% |
| Pre-December churn only | -14.5% | -33.3% |
| Pre-December discovery only | +13.6% | +27.0% |
| Pre-December (both) | -2.7% | +9.7% |

The earlier loss to direct-to-fan platforms came from the assumed higher CCRMS churn; the earlier advantage over centralized streaming came from the flat discovery bonus.

## With the secondary-sale stream (`--with-secondary`)

Crediting every platform with resale income at the same rate changes little: CCRMS +0.3% against direct-to-fan and -22.6% against centralized streaming (central); thresholds x1.170, 1.47% a month and x1.547.

## Reproduce

```bash
node scripts/perf/monte-carlo-revenue.mjs                    # prototype as built (default)
node scripts/perf/monte-carlo-revenue.mjs --with-secondary
node scripts/perf/monte-carlo-appendix-g.mjs
node scripts/perf/monte-carlo-appendix-g.mjs --with-secondary
```

Results: `monte-carlo-summary.csv`, `monte-carlo-savings.csv`, `monte-carlo-size-analysis.csv`, `monte-carlo-sensitivity.csv`, `monte-carlo-thresholds.json` and `monte-carlo-appendix-g.json` (each also `-with-secondary`).
