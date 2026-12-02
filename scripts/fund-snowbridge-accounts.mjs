#!/usr/bin/env node
/**
 * Funds the accounts Snowbridge needs on Bridge Hub and AssetHub, through
 * relay-chain sudo XCM (Superuser Transact of balances.forceSetBalance).
 * This is the fix for Token::FundsUnavailable in SNOWBRIDGE_SESSION_LOG.md,
 * section 17, issue 2, as a script.
 *
 *   Bridge Hub (1013): Snowbridge sovereign, checking account, AssetHub sovereign
 *   AssetHub (1000):   Snowbridge sovereign, CCRMS (para 100) sovereign
 *
 * Run after open-hrmp-snowbridge.mjs and configure-snowbridge.mjs.
 *
 * Usage: node scripts/fund-snowbridge-accounts.mjs <relay-ws-url>
 *        [--bridge-hub ws://127.0.0.1:8943] [--asset-hub ws://127.0.0.1:9910]
 */

import { ApiPromise, WsProvider, Keyring } from '@polkadot/api';
import { cryptoWaitReady } from '@polkadot/util-crypto';

const args = process.argv.slice(2);
const opt = (name, dflt) => (args.includes(name) ? args[args.indexOf(name) + 1] : dflt);
const RELAY_WS = args.find((a) => a.startsWith('ws') && !args[args.indexOf(a) - 1]?.startsWith('--'));
const BH_WS = opt('--bridge-hub', 'ws://127.0.0.1:8943');
const AH_WS = opt('--asset-hub', 'ws://127.0.0.1:9910');
if (!RELAY_WS) {
  console.error('Usage: node scripts/fund-snowbridge-accounts.mjs <relay-ws-url>');
  process.exit(2);
}

const AMOUNT = 10n ** 20n; // as in March: 10^20 base units
const pad32 = (hex) => '0x' + hex.padEnd(64, '0');
const ascii = (s) => Buffer.from(s).toString('hex');
const siblingSovereign = (paraId) => {
  const le = Buffer.alloc(4);
  le.writeUInt32LE(paraId);
  return pad32(ascii('sibl') + le.toString('hex'));
};

// Account that Bridge Hub and AssetHub derive for GlobalConsensus(Ethereum { chain_id: 11155111 }).
const SNOWBRIDGE_SOVEREIGN = '0xce796ae65569a670d0c1cc1ac12515a3ce21b5fbf729d63d7b289baad070139d';
const CHECKING_ACCOUNT = pad32(ascii('modlpy/xcmch'));

const TARGETS = [
  { paraId: 1013, ws: BH_WS, chain: 'Bridge Hub', accounts: [
    ['Snowbridge sovereign', SNOWBRIDGE_SOVEREIGN],
    ['checking account', CHECKING_ACCOUNT],
    ['AssetHub sovereign', siblingSovereign(1000)],
  ] },
  { paraId: 1000, ws: AH_WS, chain: 'AssetHub', accounts: [
    ['Snowbridge sovereign', SNOWBRIDGE_SOVEREIGN],
    ['CCRMS (para 100) sovereign', siblingSovereign(100)],
  ] },
];

function sendAndWait(api, tx, signer) {
  return new Promise((resolve, reject) => {
    tx.signAndSend(signer, ({ status, dispatchError }) => {
      if (dispatchError) {
        const msg = dispatchError.isModule
          ? (({ section, name }) => `${section}.${name}`)(api.registry.findMetaError(dispatchError.asModule))
          : dispatchError.toString();
        return reject(new Error(msg));
      }
      if (status.isInBlock) resolve(status.asInBlock.toHex());
    }).catch(reject);
  });
}

async function main() {
  await cryptoWaitReady();
  const alice = new Keyring({ type: 'sr25519' }).addFromUri('//Alice');
  const relay = await ApiPromise.create({ provider: new WsProvider(RELAY_WS) });

  for (const t of TARGETS) {
    const para = await ApiPromise.create({ provider: new WsProvider(t.ws) });
    console.log(`\n${t.chain} (${t.paraId}) at ${t.ws}`);
    for (const [label, who] of t.accounts) {
      const call = para.tx.balances.forceSetBalance(who, AMOUNT).method.toHex();
      const message = {
        V4: [
          { UnpaidExecution: { weight_limit: 'Unlimited' } },
          { Transact: {
            origin_kind: 'Superuser',
            require_weight_at_most: { ref_time: 2_000_000_000, proof_size: 50_000 },
            call: { encoded: call },
          } },
        ],
      };
      const dest = { V4: { parents: 0, interior: { X1: [{ Parachain: t.paraId }] } } };
      await sendAndWait(relay, relay.tx.sudo.sudo(relay.tx.xcmPallet.send(dest, message)), alice);
      console.log(`  sent: ${label} ${who.slice(0, 18)}...`);
    }
    // The relay delivers the messages in the next parachain blocks; check the balances.
    let ok = false;
    for (let i = 0; i < 20 && !ok; i++) {
      await new Promise((r) => setTimeout(r, 6000));
      const free = await Promise.all(t.accounts.map(([, who]) => para.query.system.account(who)));
      ok = free.every((a) => a.data.free.toBigInt() >= AMOUNT);
    }
    for (const [label, who] of t.accounts) {
      const free = (await para.query.system.account(who)).data.free.toBigInt();
      console.log(`  ${free >= AMOUNT ? 'funded ' : 'MISSING'} ${label}: ${free}`);
    }
    await para.disconnect();
    if (!ok) throw new Error(`${t.chain}: not every account was funded after 2 minutes`);
  }
  await relay.disconnect();
  console.log('\nAll Snowbridge accounts funded.');
  process.exit(0);
}

main().catch((e) => { console.error('Funding failed:', e.message); process.exit(1); });
