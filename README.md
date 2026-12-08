# Content Rights Parachain (CCRMS)

A Polkadot parachain that keeps one rights record per content item and supports three ways to sell it: subscriptions, pay-per-view, and permanent ownership. Other parachains buy and check those rights over XCM, and Ether bridged from Ethereum through Snowbridge can pay for them.

This is the artifact of an MSc dissertation at the University of Malta (Centre for Distributed Ledger Technologies). It is a research prototype: every measurement comes from a local Zombienet test network, not a production deployment.

## What is in the repository

```
pallets/
  content-rights/     the rights record: 19 extrinsics, 11 storage items, 77 unit tests
  rights-verifier/    checks rights with Merkle storage proofs against CCRMS state
                      proven through recorded relay-chain roots
  rights-client/      sending side: buys rights over XCM, waits for the outcome report,
                      refunds the user on failure
primitives/
  ether-payment/      XCM types for paying with Ether bridged through AssetHub
runtime/              the parachain runtime (pallet indices 51-53; ForeignAssets 12;
                      pallet-revive 41 with a read-only precompile)
node/                 collator binary
integration-tests/    xcm-simulator tests (relay, CCRMS, a consumer chain, AssetHub)
scripts/              network setup, end-to-end tests, Snowbridge helpers
scripts/perf/         measurement scripts and the committed results they produced
docs/                 Snowbridge setup notes and the Ether payment run
```

## The rights record

`pallet-content-rights` stores a content item once and records its holders in three maps: `Subscriptions`, `ViewPacks` and `Ownership`. `check_access` resolves them in priority order (ownership, then subscription, then view pack). Payments split royalties among up to ten collaborators, and an `on_initialize` hook renews subscriptions that have auto-renew enabled.

| Index | Extrinsic | Purpose |
|---|---|---|
| 0 | `register_content` | Register content with prices and a subscription period |
| 1, 2 | `subscribe`, `renew_subscription` | Subscription access |
| 3, 4 | `purchase_views`, `consume_view` | Pay-per-view packs (purchases add up) |
| 5, 11 | `purchase_ownership`, `transfer_ownership` | Permanent ownership |
| 6 | `check_access` | Signed access check, recorded on chain |
| 7-10 | `xcm_subscribe`, `xcm_renew_subscription`, `xcm_purchase_views`, `xcm_purchase_ownership` | Called over XCM Transact; payer and beneficiary differ |
| 12 | `xcm_transfer_ownership` | Owner-signed transfer from another chain |
| 13 | `set_royalty_splits` | Up to ten collaborators, in basis points |
| 14, 15 | `enable_auto_renew`, `disable_auto_renew` | Renewal by the block hook |
| 16 | `query_rights_metadata` | Emits a self-describing `RightsMetadata` event |
| 17, 18 | `set_meter`, `consume_view_for` | A metering account consumes views for a viewer |

Holders per content item are not capped; benchmarks cover up to 2,000.

## Cross-chain operation

- **Buying rights from another parachain.** The standard three-instruction XCM sequence (`WithdrawAsset`, `BuyExecution`, `Transact`) dispatches an `xcm_*` extrinsic. `pallet-rights-client` on the sending chain wraps it with an outcome report (`ReportTransactStatus`) and holds the user's payment in escrow until the report arrives.
- **Checking rights from another parachain.** `pallet-rights-verifier` checks a storage proof of a CCRMS rights entry against a CCRMS head proven through a relay-chain root that the verifying chain recorded itself.
- **Paying with Ether.** AssetHub is trusted as the reserve for Ethereum assets. Bridged Ether is held in `ForeignAssets`, can pay XCM execution fees, and can be swapped for UNIT at a fixed test rate (XCM `ExchangeAsset`) to pay for a rights operation. The xcm-simulator tests cover this path; `docs/ETHER_PAYMENT_E2E.md` describes the full Snowbridge run.

## Build and test

Requires Rust stable with a WASM target (`rustup target add wasm32v1-none`). `Cargo.lock` pins the Polkadot SDK commit the results were measured on.

```bash
# Pallet unit tests and xcm-simulator tests (no WASM build needed)
SKIP_WASM_BUILD=1 cargo test -p pallet-content-rights -p pallet-rights-verifier -p pallet-rights-client
SKIP_WASM_BUILD=1 cargo test -p content-rights-xcm-tests

# Collator binary with the runtime WASM
cargo build --release -p parachain-template-node
```

`SETUP_INSTRUCTIONS.md` covers the relay-chain binaries, Zombienet and the local networks.

## Local networks

| Config | Chains | Used for |
|---|---|---|
| `my-content-rights.toml` | relay + CCRMS (100) | development |
| `zombienet-xcm-perf.toml` | relay + CCRMS (100) + consumer (200) | throughput, cross-chain and verifier measurements |
| `zombienet-snowbridge.toml` | relay + Bridge Hub (1013) + AssetHub (1000) + CCRMS (100) | Snowbridge and Ether payment |

The CCRMS collator listens on `ws://127.0.0.1:9990`.

## Measured results (summary)

All figures are from one machine running two relay validators and one collator. The dissertation (Chapter 7) gives the method and caveats for each.

| Measure | Result |
|---|---|
| Throughput (open-loop, 60 s per rate) | about 100 payments/s and 125 reads/s; the limit is block weight (834 and 2,477 per block) |
| Inclusion latency below saturation | median 5-8 s; 95th percentile about 27 s |
| Cross-chain request (`pallet-rights-client`) | 30 of 30 succeeded; delivery 24 s, round trip 48 s (medians) |
| Transaction fees (test-network configuration) | 0.004-0.009 UNIT, 0.04-0.09 % of a 10 UNIT purchase |
| Weights | benchmarked for all three pallets (Apple M1 Max laptop, not reference hardware) |
| Security review (author's own) | thirteen findings; seven remediated, three accepted, three reliability observations |

Scripts: `scripts/perf/open-loop-throughput.mjs`, `xcm-client-latency.mjs`, `fee-report.mjs`, `reliability-test.mjs`, `storage-growth.mjs`, `run-campaign.sh`, and `scripts/verify-rights-e2e.mjs`. Results are in `scripts/perf/results/`.

## Revenue simulation

`scripts/perf/monte-carlo-revenue.mjs` compares creator revenue under CCRMS with direct-to-fan platforms (Patreon, Substack, Gumroad and similar), centralized streaming platforms, Web3 marketplaces and a bridge-based design, over 1,000 creators and 10,000 iterations. The default run models the prototype as built, with no resale income; `--with-secondary` adds it. `monte-carlo-appendix-g.mjs` produces the fee, discovery, renewal-failure and audience sweeps and the comparison with the pre-December specification. Method, sources and results are in `scripts/perf/results/monte-carlo-findings.md`.

## Credits and license

Copyright (c) 2025-2026 Ryc Brownrigg. Released under the MIT license (`LICENSE`).

The node, runtime scaffolding and build setup started from the [Polkadot SDK parachain template](https://github.com/paritytech/polkadot-sdk-parachain-template) by Parity Technologies, which is in the public domain (Unlicense). The Polkadot SDK and Snowbridge are dependencies under their own licences.
