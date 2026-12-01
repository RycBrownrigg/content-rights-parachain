# Monte Carlo Creator Revenue Simulation: Findings

This document describes the method and current results of `monte-carlo-revenue.mjs` and `monte-carlo-appendix-g.mjs`. It matches Section 7.2 and Appendix G of the dissertation.

## Revision of November 2026

Four changes from the October model (commit `7198702`):

1. **Headline comparator.** A direct-to-fan configuration (Patreon, Substack, Gumroad, Buy Me a Coffee, Bandcamp) is now the headline comparator. These platforms sell subscriptions and one-off content to a creator's own audience, which is what CCRMS does, so they are the closest real alternative. Centralized streaming (30-45% fees) remains as a second comparator.
2. **Prototype as built is the default.** The default run has no secondary-sale stream, because `transfer_ownership` pays creators no resale royalty. `--with-secondary` restores it. (The flag was `--no-secondary` before.)
3. **Sourced conversion rates.** Subscription adoption was Beta(2, 5), mean 28.6%, with no source. Patreon's data science lead puts the share of an audience that becomes paying members at 0.005-2.5%, so adoption is now Beta(1.5, 98.5), mean 1.5%. PPV conversion (no source) is set equal to it; secondary-sale probability is lowered to the same order (rate 100, mean 1%).
4. **Measured fee.** The CCRMS cost per transaction is the measured 0.004-0.009 UNIT (`fee-report.json`, 15 October 2026), valued at $1 per UNIT, instead of an assumed $0.001.

A fix came with change 2: secondary-sale transactions no longer count toward per-transaction costs when the secondary stream is switched off.

Results produced before this revision (mean advantage 4.4%, crossover about 6,000 followers) should not be used. The correction of commit `52454ea` (resale rate) still applies.

## Method

The simulation draws 1,000 creators in each of 10,000 iterations (seed 42, xoshiro128**). Creator attributes are redrawn in every iteration, so each platform is evaluated on the same ten million independent creator-scenarios. For each scenario:

- effective audience = base audience + platform discovery bonus (additive)
- gross revenue = audience x price x (0.5 x subscription rate x retention + 0.3 x PPV rate + 0.2 x secondary-sale rate); the secondary term is zero in the default run
- retention = (1 - monthly churn) ^ 12, applied to subscriptions only
- net revenue = gross x (1 - platform fee) - transactions x cost per transaction

A scenario is a CCRMS "win" when CCRMS net revenue exceeds the comparator's for the same creator draw.

### Creator parameters (per creator, per iteration)

| Parameter | Distribution | Source |
|---|---|---|
| Base audience | Log-normal, median 1,000, sigma 2 | assumption |
| Content price | Uniform $1-$50 | assumption |
| Subscription adoption | Beta(1.5, 98.5), mean 1.5% | Patreon Creator Hub: 0.005-2.5% of an audience become paying members |
| PPV conversion | Beta(1.5, 98.5), mean 1.5% | assumption, set equal to subscription adoption |
| Secondary-sale probability | Exponential, rate 100 (mean 1%), capped at 1; off by default | assumption |
| Stream weights | Subscription 50%, PPV 30%, secondary 20% | assumption |

### Platform parameters (drawn uniformly once per iteration)

| Platform | Fee | Discovery added | Monthly churn | Cost/tx |
|---|---|---|---|---|
| Direct-to-fan (headline) | 8-18% | +100-500* | 2-5%* | $0.30 |
| Centralized streaming | 30-45% | +500-3,000* | 2-5%* | $0 |
| Web3 marketplace | 0-2.5% | +100-800* | 5-10%* | $0.005* |
| Bridge-based (illustrative) | 8-15%* | +50-400* | 6-12%* | $0.020* |
| CCRMS | 1-5%* | +0-200* | 4-8%* | $0.004-0.009 |

\* Modeling assumption with no published source.

Direct-to-fan fees: platform fee 5-15% (Buy Me a Coffee 5%; Patreon 10% for creators joining after 4 August 2025; Substack 10%; Gumroad 10% plus $0.50, 5% above $20,000 a month; Bandcamp 15% on digital sales) plus card processing of about 2.9% + $0.30 per payment (Patreon, Gumroad and Substack help pages, accessed November 2026), giving 8-18% and a $0.30 fixed fee per payment. Centralized fees follow platform documentation; Web3 fees follow Binance Research (2023) and The Block (2024). The CCRMS fee is an allowance for protocol or treasury fees, not a measured cost.

## Results: prototype as built (default run, 1,000 x 10,000)

| Platform | Mean revenue per creator | Median scenario revenue | Central 95% range of total revenue |
|---|---|---|---|
| Direct-to-fan | $1,528 | $198 | $1.02M-$2.50M |
| Centralized streaming | $1,365 | $368 | $0.89M-$2.13M |
| Web3 marketplace | $1,471 | $222 | $0.98M-$2.38M |
| Bridge-based (illustrative) | $1,189 | $144 | $0.78M-$1.95M |
| CCRMS | $1,492 | $156 | $1.00M-$2.44M |

The 95% ranges are the 2.5th-97.5th percentiles of simulated total revenue across iterations. They describe spread in the simulation, not confidence intervals for a real-world quantity. Absolute dollar values are low because the conversion rates are now sourced; the comparisons between platforms are what the model is for.

| Comparison | CCRMS mean advantage | CCRMS win rate |
|---|---|---|
| vs direct-to-fan | -2.4% | 30.9% |
| vs centralized streaming | +9.3% | 23.4% |
| vs Web3 marketplace | +1.4% | 23.4% |
| vs bridge-based (illustrative) | +25.5% | 70.9% |

### By base audience

| Audience | Scenarios | Win rate vs direct-to-fan | Win rate vs centralized |
|---|---|---|---|
| < 100 | 1,246,167 | 9.4% | 0.0% |
| 100-500 | 2,397,517 | 13.3% | 0.0% |
| 500-2,000 | 2,710,467 | 26.3% | 4.8% |
| 2,000-10,000 | 2,397,151 | 49.3% | 45.2% |
| 10,000-100,000 | 1,141,953 | 60.3% | 89.7% |
| 100,000+ | 106,745 | 62.6% | 95.4% |

From the fine-grained buckets (`monte-carlo-appendix-g.json`, 200 creators x 2,000 iterations):

- **Against direct-to-fan**, the win rate passes 50% at about 4,000 followers, but mean revenue stays 0.4-4% below the direct-to-fan configuration in every bucket up to 100,000 followers. CCRMS wins more often than not for larger creators, by small margins, and loses by larger ones.
- **Against centralized streaming**, the win rate and mean revenue both cross over at about 5,000 followers (52% and -0.3% at 4,500-5,000; 60% and +3% at 5,000-6,000).

### What drives the comparison with direct-to-fan

- The CCRMS fee: even at 1% CCRMS trails by 0.7% on the mean (fee sweep, `vsDirectToFan`).
- Content price: with prices up to $20 instead of $50, CCRMS leads by 3.8% (win rate 42.8%), because the $0.30 card fee is a larger share of a cheap payment. With prices up to $200 it trails by 5.8%.
- Subscription period: one-month subscriptions give CCRMS a 10.4% lead (win rate 53.3%); 24-month subscriptions a 7.8% deficit. CCRMS's assumed higher churn costs more over a long period.
- Purchase mix: more pay-per-view relative to subscriptions favors CCRMS.

So CCRMS's revenue case against direct-to-fan platforms rests on frequent, cheap payments, where fixed card fees dominate, not on its percentage fee.

### Against centralized streaming

- CCRMS fee break-even: about 12% (+1.8% at 10%, -3.9% at 15%).
- Centralized discovery bonus: the advantage disappears at about 1.5 times the assumed bonus (+0.3% at 1.5x, -7.7% at 2x).

## With the secondary-sale stream (`--with-secondary`)

Crediting every platform with resale income at the same rate changes little: CCRMS +0.9% against direct-to-fan (win rate 36.4%) and +12.4% against centralized streaming (25.4%).

## Reproduce

```bash
node scripts/perf/monte-carlo-revenue.mjs                    # prototype as built (default)
node scripts/perf/monte-carlo-revenue.mjs --with-secondary --no-sensitivity
node scripts/perf/monte-carlo-appendix-g.mjs
node scripts/perf/monte-carlo-appendix-g.mjs --with-secondary
```
