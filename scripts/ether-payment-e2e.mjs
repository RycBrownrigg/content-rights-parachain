#!/usr/bin/env node
/**
 * End-to-end test: Ether sent from Ethereum through Snowbridge pays for a CCRMS
 * rights operation.
 *
 *   Ethereum (Gateway.sendToken, destination para 100)
 *     -> Bridge Hub (1013) -> AssetHub (1000, reserve for Ether)
 *     -> CCRMS (100): Ether credited in ForeignAssets
 *     -> CCRMS: the user swaps Ether for UNIT (XCM ExchangeAsset, fixed test rate)
 *        and buys a view pack (contentRights.purchaseViews)
 *
 * Needs the 4-chain Zombienet (zombienet-snowbridge.toml), the local Ethereum
 * stack and relayers running (docs/ETHER_PAYMENT_E2E.md), and a node built from
 * a runtime that includes ForeignAssets (pallet index 12).
 *
 * Steps run by this script:
 *   1. prepare: register Ether in ForeignAssets if missing (sudo), check the
 *      exchange account holds UNIT, register a content item (//Alice), and
 *      print the recipient for Gateway.sendToken.
 *   2. wait:    poll until Ether arrives in the recipient's ForeignAssets account.
 *   3. pay:     the recipient swaps Ether for UNIT and buys five views.
 *
 * Usage:
 *   node scripts/ether-payment-e2e.mjs [ccrms-ws] [--recipient //EtherUser]
 *   (run Gateway.sendToken from Ethereum when the script asks for it)
 * Output: scripts/perf/results/ether-payment-e2e-results.json
 */

import { ApiPromise, WsProvider, Keyring } from '@polkadot/api';
import { cryptoWaitReady } from '@polkadot/util-crypto';
import { u8aToHex } from '@polkadot/util';
import { writeFileSync, mkdirSync } from 'fs';

const args = process.argv.slice(2);
const CCRMS_WS = args.find((a) => a.startsWith('ws')) || 'ws://127.0.0.1:9990';
const RECIPIENT_URI = args[args.indexOf('--recipient') + 1] && args.includes('--recipient')
  ? args[args.indexOf('--recipient') + 1]
  : '//EtherUser';
const OUTPUT = 'scripts/perf/results/ether-payment-e2e-results.json';

const UNIT = 10n ** 12n;
const ETHER_LOCATION = {
  parents: 2,
  interior: { X1: [{ GlobalConsensus: { Ethereum: { chainId: 11155111 } } }] },
};
const NATIVE_LOCATION = { parents: 1, interior: 'Here' };
// Fixed test rate in runtime/src/configs/xcm_config.rs: 1 ETH buys 1,000 UNIT,
// i.e. one wei buys 1/1,000 of a base unit (EtherToNativeRate = (1, 1_000)).
const RATE_NUM = 1n;
const RATE_DEN = 1_000n;
const PPV_PRICE = 1n * UNIT; // per view
const VIEWS = 5n;
const WAIT_MINUTES = 30;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const ceilDiv = (a, b) => (a + b - 1n) / b;

// Resolves once the transaction is finalized, with its dispatch error if any.
function send(api, tx, signer) {
  return new Promise((resolve, reject) => {
    let done = false;
    const finish = (fn, v) => { if (!done) { done = true; clearTimeout(timer); fn(v); } };
    const timer = setTimeout(() => finish(reject, new Error('transaction not finalized after 180 s')), 180_000);
    tx.signAndSend(signer, ({ status, dispatchError, events }) => {
      if (done) return;
      if (status.isInvalid || status.isDropped || status.isUsurped) return finish(reject, new Error(`transaction ${status.type}`));
      if (!status.isFinalized) return;
      if (dispatchError) {
        const msg = dispatchError.isModule
          ? (({ section, name }) => `${section}.${name}`)(api.registry.findMetaError(dispatchError.asModule))
          : dispatchError.toString();
        return finish(resolve, { error: msg, events, blockHash: status.asFinalized.toHex() });
      }
      finish(resolve, { blockHash: status.asFinalized.toHex(), events });
    }).catch((e) => finish(reject, e));
  });
}

async function etherBalance(api, who) {
  const acc = await api.query.foreignAssets.account(ETHER_LOCATION, who);
  return acc.isSome ? acc.unwrap().balance.toBigInt() : 0n;
}
async function nativeBalance(api, who) {
  return (await api.query.system.account(who)).data.free.toBigInt();
}

async function main() {
  await cryptoWaitReady();
  const api = await ApiPromise.create({ provider: new WsProvider(CCRMS_WS) });
  const keyring = new Keyring({ type: 'sr25519' });
  const alice = keyring.addFromUri('//Alice');
  const user = keyring.addFromUri(RECIPIENT_URI);
  const results = { startedAt: new Date().toISOString(), ccrms: CCRMS_WS, recipient: user.address };

  if (!api.tx.foreignAssets) throw new Error('runtime has no ForeignAssets pallet: rebuild the node from the current code');

  // --- 1. prepare ---
  const asset = await api.query.foreignAssets.asset(ETHER_LOCATION);
  if (asset.isNone) {
    console.log('Registering Ether in ForeignAssets (sudo)...');
    const r = await send(api, api.tx.sudo.sudo(api.tx.foreignAssets.forceCreate(ETHER_LOCATION, alice.address, true, 1)), alice);
    if (r.error) throw new Error(`forceCreate failed: ${r.error}`);
  }
  const exchangePot = '0x' + Buffer.concat([Buffer.from('modl'), Buffer.from('ccrms/ex'), Buffer.alloc(20)]).toString('hex');
  const potNative = await nativeBalance(api, exchangePot);
  results.exchangePotUnitBefore = potNative.toString();
  if (potNative < 100n * UNIT) {
    console.log('Funding the exchange account with 10,000 UNIT (sudo)...');
    const r = await send(api, api.tx.sudo.sudo(api.tx.balances.forceSetBalance(exchangePot, 10_000n * UNIT)), alice);
    if (r.error) throw new Error(`funding the exchange account failed: ${r.error}`);
  }

  console.log('Registering a content item (//Alice)...');
  const contentId = (await api.query.contentRights.nextContentId()).toNumber();
  const reg = await send(api, api.tx.contentRights.registerContent(
    '0x' + '11'.repeat(32), 'Ether payment test', 10n * UNIT, PPV_PRICE, 50n * UNIT, 100,
  ), alice);
  if (reg.error) throw new Error(`registerContent failed: ${reg.error}`);
  results.contentId = contentId;

  const recipientHex = u8aToHex(user.publicKey);
  console.log('\n=== Now send Ether from Ethereum ===');
  console.log(`Recipient on CCRMS (para 100): ${user.address}`);
  console.log(`  as bytes32 for Gateway.sendToken: ${recipientHex}`);
  console.log('Send 0.1 ETH with destination chain 100 and a destination fee of 0.1 UNIT');
  console.log('(100000000000 base units of the relay token). See docs/ETHER_PAYMENT_E2E.md, step 5.\n');

  // --- 2. wait ---
  // Ether already there (e.g. a rerun after a timeout) counts as arrived.
  const etherBefore = args.includes('--fresh') ? await etherBalance(api, user.address) : 0n;
  const deadline = Date.now() + WAIT_MINUTES * 60_000;
  let etherArrived = etherBefore;
  process.stdout.write('Waiting for Ether to arrive');
  while (etherArrived <= etherBefore) {
    if (Date.now() > deadline) throw new Error(`no Ether arrived within ${WAIT_MINUTES} minutes`);
    await sleep(6_000);
    process.stdout.write('.');
    etherArrived = await etherBalance(api, user.address);
  }
  const arrivedAt = new Date().toISOString();
  console.log(`\nEther arrived: ${etherArrived - etherBefore} wei`);
  results.etherArrivedAt = arrivedAt;
  results.etherReceivedWei = (etherArrived - etherBefore).toString();
  results.unitAfterArrival = (await nativeBalance(api, user.address)).toString();

  // --- 3. pay ---
  const nativeNeeded = VIEWS * PPV_PRICE + UNIT / 10n; // the views plus 0.1 UNIT for transaction fees
  const etherNeeded = ceilDiv(nativeNeeded * RATE_DEN, RATE_NUM);
  if (etherNeeded > etherArrived) throw new Error(`need ${etherNeeded} wei, have ${etherArrived}`);
  const program = {
    V5: [
      { WithdrawAsset: [{ id: ETHER_LOCATION, fun: { Fungible: etherNeeded } }] },
      { ExchangeAsset: { give: { Wild: { AllCounted: 1 } }, want: [{ id: NATIVE_LOCATION, fun: { Fungible: nativeNeeded } }], maximal: false } },
      { DepositAsset: { assets: { Wild: { AllCounted: 2 } }, beneficiary: { parents: 0, interior: { X1: [{ AccountId32: { network: null, id: recipientHex } }] } } } },
    ],
  };
  const unitBeforeSwap = await nativeBalance(api, user.address);
  console.log(`Swapping ${etherNeeded} wei for ${nativeNeeded} base units of UNIT...`);
  const swap = await send(api, api.tx.polkadotXcm.execute(program, { refTime: 10_000_000_000n, proofSize: 1_000_000n }), user);
  if (swap.error) throw new Error(`polkadotXcm.execute failed: ${swap.error}`);
  const etherAfterSwap = await etherBalance(api, user.address);
  const unitAfterSwap = await nativeBalance(api, user.address);
  results.swap = {
    blockHash: swap.blockHash,
    etherSpentWei: (etherArrived - etherAfterSwap).toString(),
    unitReceived: (unitAfterSwap - unitBeforeSwap).toString(),
    note: 'unitReceived is net of the execute transaction fee',
  };

  console.log(`Buying ${VIEWS} views of content ${contentId}...`);
  const buy = await send(api, api.tx.contentRights.purchaseViews(contentId, VIEWS), user);
  if (buy.error) throw new Error(`purchaseViews failed: ${buy.error}`);
  const pack = await api.query.contentRights.viewPacks(contentId, user.address);
  results.purchase = {
    blockHash: buy.blockHash,
    viewPack: pack.isSome ? pack.unwrap().toJSON() : null,
  };
  results.exchangePotEtherWei = (await etherBalance(api, exchangePot)).toString();
  results.passed = pack.isSome && pack.unwrap().viewsRemaining.toNumber() >= Number(VIEWS);
  results.finishedAt = new Date().toISOString();

  mkdirSync('scripts/perf/results', { recursive: true });
  writeFileSync(OUTPUT, JSON.stringify(results, null, 2) + '\n');
  console.log(JSON.stringify(results, null, 2));
  console.log(results.passed ? '\nPASS: bridged Ether paid for a view pack on CCRMS.' : '\nFAIL: no view pack.');
  await api.disconnect();
  process.exit(results.passed ? 0 : 1);
}

main().catch((e) => { console.error(e); process.exit(1); });
