# Ether payment, end to end

This run sends Ether from a local Ethereum chain through Snowbridge to CCRMS and uses it to pay for a rights operation. It extends the March run (`SNOWBRIDGE_SESSION_LOG.md`), which stopped at AssetHub.

```
Ethereum  Gateway.sendToken(Ether, destination para 100)
  -> Bridge Hub (1013)   inbound queue verifies the proof
  -> AssetHub (1000)     reserve for Ether; forwards it with DepositReserveAsset
  -> CCRMS (100)         Ether credited in ForeignAssets (+ unspent relay-token fee)
  -> CCRMS               user swaps Ether for UNIT (XCM ExchangeAsset) and buys views
```

## What the runtime does

`runtime/src/configs/xcm_config.rs`, using `primitives/ether-payment`:

| Setting | Value | Why |
|---|---|---|
| `IsReserve` | `EthereumAssetsFrom<AssetHub, Ethereum>`, `RelayTokenFrom<AssetHub>` | AssetHub is the reserve for Ether; Snowbridge V1 pays this chain's execution fee in the relay token, sent by AssetHub |
| `AssetTransactor` | `ForeignAssetsTransactor` (pallet index 12) | holds Ethereum assets keyed by location |
| `Trader` | `FixedRateOfFungible` for Ether | XCM execution may be paid in Ether |
| `AssetExchanger` | `FixedRateExchange`, 1 ETH = 1,000 UNIT | swaps Ether for UNIT against the exchange account `modl` + `ccrms/ex` |
| `UniversalAliases` | (AssetHub, `GlobalConsensus(Ethereum)`) | AssetHub may speak for Ethereum (Snowbridge V2 style messages) |
| `LocationToAccountId` | `ExternalConsensusLocationsConverterFor` | an Ethereum account gets a local account |

The xcm-simulator tests in `integration-tests/src/lib.rs` (module `ether_tests`) cover each of these with the same types:

```bash
SKIP_WASM_BUILD=1 cargo test -p content-rights-xcm-tests ether
```

The fixed rate, the fee rates and trusting AssetHub for the relay token are test-network simplifications. A production chain would price Ether through a pool (`pallet-asset-conversion`) or an oracle and give its own token its own location.

## Run it

1. **Build** the node from this code (the runtime gains `ForeignAssets`, so respawn without `--dir`):
   ```bash
   cargo build --release -p parachain-template-node
   ```
2. **Spawn** the 4-chain network and note the relay port:
   ```bash
   ./zombienet-spawn.sh zombienet-snowbridge.toml --provider native
   ```
3. **Substrate side**, as in March:
   ```bash
   node scripts/open-hrmp-snowbridge.mjs ws://127.0.0.1:<relay-port>
   node scripts/configure-snowbridge.mjs ws://127.0.0.1:<relay-port>
   ```
   Then fund the Snowbridge sovereign and checking accounts on Bridge Hub and AssetHub (session log, section 17, issue 2).
4. **Ethereum side and relayers** (about 25 minutes, mostly beacon finalization):
   ```bash
   ./scripts/snowbridge-full-setup.sh ws://127.0.0.1:<relay-port>
   ```
5. **Run the test** in a second terminal. It registers Ether on CCRMS, funds the exchange account if needed, registers a content item, prints the recipient, then waits for Ether:
   ```bash
   node scripts/ether-payment-e2e.mjs ws://127.0.0.1:9990
   ```
   When it prints the recipient, send Ether from Ethereum with destination chain **100** (not 1000 as in March), the recipient as an `Address32` destination, and a destination fee of `100000000000` (0.1 UNIT of relay token). With Foundry, against the V1 Gateway (check the signature against your Snowbridge contracts checkout):
   ```bash
   GATEWAY=0xb1185ede04202fe62d38f5db72f71e38ff3e8305
   RPC=http://127.0.0.1:8545
   ETHER=0x0000000000000000000000000000000000000000
   DEST_FEE=100000000000            # 0.1 UNIT, pays execution on CCRMS
   AMOUNT=100000000000000000        # 0.1 ETH
   RECIPIENT=<bytes32 printed by the script>
   FEE=$(cast call $GATEWAY "quoteSendTokenFee(address,uint32,uint128)(uint256)" $ETHER 100 $DEST_FEE --rpc-url $RPC)
   cast send $GATEWAY "sendToken(address,uint32,(uint8,bytes),uint128,uint128)" \
     $ETHER 100 "(1,$RECIPIENT)" $DEST_FEE $AMOUNT \
     --value $(( AMOUNT + FEE )) --private-key <funded key> --rpc-url $RPC
   ```
6. The script then swaps Ether for UNIT, buys five views, and writes `scripts/perf/results/ether-payment-e2e-results.json`. It exits 0 and prints `PASS` when the view pack exists.

Commit the results file, and the relayer and script logs if anything fails, so the dissertation can cite the run.

## If it fails

- **Nothing arrives on CCRMS:** check AssetHub events for `xcmpQueue.XcmpMessageSent` to para 100, then CCRMS `messageQueue.Processed`. `success: false` with `UntrustedReserveLocation` means the node was not rebuilt; `TooExpensive` means the destination fee is too small.
- **Ether stays on AssetHub:** the Gateway call used destination 1000, or the HRMP channel AssetHub → 100 is missing.
- **Swap fails:** the exchange account lacks UNIT (the script funds it with sudo), or the Ether wanted exceeds what arrived.
