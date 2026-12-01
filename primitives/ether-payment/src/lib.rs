//! Paying for CCRMS rights operations with Ether bridged from Ethereum.
//!
//! Snowbridge delivers Ether to Polkadot through Bridge Hub and AssetHub. AssetHub
//! holds the reserve and forwards the Ether to CCRMS as a reserve-backed asset, so on
//! CCRMS Ether is a foreign asset whose location starts with
//! `GlobalConsensus(Ethereum { chain_id })` and whose reserve is AssetHub.
//!
//! This crate provides the three pieces the XCM executor needs for that path, used by
//! both the runtime (`runtime/src/configs/xcm_config.rs`) and the xcm-simulator mock
//! (`integration-tests/src/parachain.rs`), so the tests exercise this code:
//!
//! - [`EthereumAssetsFrom`]: trusts a given chain (AssetHub) as the reserve for Ethereum
//!   assets (`IsReserve`), and [`RelayTokenFrom`] for the relay token that Snowbridge V1
//!   sends with them to pay the destination chain's execution fee.
//! - [`FixedRateExchange`]: an `AssetExchanger` that swaps Ether for the native token at a
//!   fixed rate against a pre-funded exchange account, so an XCM program can turn Ether
//!   into the native token and then pay for a rights operation.
//! - [`EtherFeeRate`]: helper to build the `FixedRateOfFungible` trader parameter that lets
//!   XCM execution fees be paid in Ether.
//!
//! The fixed rate is a test-network simplification. A production chain would price Ether
//! through a liquidity pool (`pallet-asset-conversion`) or an oracle.
#![cfg_attr(not(feature = "std"), no_std)]

use core::marker::PhantomData;
use polkadot_sdk::{
	frame_support::traits::{
		fungible, fungibles,
		tokens::{Fortitude, Precision, Preservation},
		ContainsPair, Get,
	},
	staging_xcm::latest::prelude::*,
	staging_xcm_executor::{traits::AssetExchange, AssetsInHolding},
};

/// Accepts `asset` as reserve-backed when it comes from `ReserveLocation` (AssetHub)
/// and its location is under `GlobalConsensus(Network)` (Ethereum), one level above the
/// relay chain: `(2, [GlobalConsensus(Ethereum { .. }), ..])`.
pub struct EthereumAssetsFrom<ReserveLocation, Network>(PhantomData<(ReserveLocation, Network)>);
impl<ReserveLocation: Get<Location>, Network: Get<NetworkId>> ContainsPair<Asset, Location>
	for EthereumAssetsFrom<ReserveLocation, Network>
{
	fn contains(asset: &Asset, origin: &Location) -> bool {
		origin == &ReserveLocation::get() && is_from_network::<Network>(&asset.id.0)
	}
}

/// Accepts the relay-chain token as reserve-backed when it comes from `ReserveLocation`
/// (AssetHub). Snowbridge V1 pays the destination chain's execution fee in the relay
/// token, which AssetHub sends alongside the bridged asset
/// (`ReserveAssetDeposited([relay token fee, Ether])`). In the parachain template the
/// runtime's native balance stands for the relay token, so this lets AssetHub credit the
/// native token: acceptable on a test network, where AssetHub is a trusted system chain,
/// but a production chain should give its own token its own location.
pub struct RelayTokenFrom<ReserveLocation>(PhantomData<ReserveLocation>);
impl<ReserveLocation: Get<Location>> ContainsPair<Asset, Location> for RelayTokenFrom<ReserveLocation> {
	fn contains(asset: &Asset, origin: &Location) -> bool {
		origin == &ReserveLocation::get() && asset.id.0 == Location::parent()
	}
}

/// True when `location` is `(2, [GlobalConsensus(Network), ..])`.
pub fn is_from_network<Network: Get<NetworkId>>(location: &Location) -> bool {
	location.parents == 2 &&
		matches!(location.first_interior(), Some(GlobalConsensus(n)) if *n == Network::get())
}

/// Swaps Ether (`EtherLocation`) for the native token (`NativeLocation`) at a fixed rate.
///
/// `Rate::get() = (numerator, denominator)`: one base unit of Ether buys
/// `numerator / denominator` base units of the native token. The Ether given is minted into
/// the exchange account `Pot` (it was burned from the payer when the XCM program withdrew
/// it) and the native token returned is burned from `Pot` (it is minted to the beneficiary
/// when deposited), so total supplies are unchanged. The exchange fails, and the Ether is
/// returned to holding, if `give` holds anything other than Ether, if the Ether does not
/// buy the amount wanted, or if `Pot` cannot cover it.
///
/// With `maximal = false` only the Ether needed for `want` is spent and the rest is
/// returned; with `maximal = true` all the Ether given is exchanged.
pub struct FixedRateExchange<EtherLocation, NativeLocation, Rate, Pot, Foreign, Native, AccountId>(
	PhantomData<(EtherLocation, NativeLocation, Rate, Pot, Foreign, Native, AccountId)>,
);

impl<EtherLocation, NativeLocation, Rate, Pot, Foreign, Native, AccountId> AssetExchange
	for FixedRateExchange<EtherLocation, NativeLocation, Rate, Pot, Foreign, Native, AccountId>
where
	EtherLocation: Get<Location>,
	NativeLocation: Get<Location>,
	Rate: Get<(u128, u128)>,
	Pot: Get<AccountId>,
	AccountId: Eq,
	Foreign: fungibles::Mutate<AccountId, AssetId = Location, Balance = u128>,
	Native: fungible::Mutate<AccountId, Balance = u128>,
{
	fn exchange_asset(
		_origin: Option<&Location>,
		give: AssetsInHolding,
		want: &Assets,
		maximal: bool,
	) -> Result<AssetsInHolding, AssetsInHolding> {
		let ether_id = AssetId(EtherLocation::get());
		let native_id = AssetId(NativeLocation::get());
		let (num, den) = Rate::get();
		if num == 0 || den == 0 || !give.non_fungible.is_empty() || give.fungible.len() != 1 {
			return Err(give);
		}
		let Some(&ether_in) = give.fungible.get(&ether_id) else { return Err(give) };
		// Exactly one fungible native asset wanted.
		let wanted = match want.inner().as_slice() {
			[Asset { id, fun: Fungible(amount) }] if *id == native_id => *amount,
			_ => return Err(give),
		};
		let Some(full_out) = ether_in.checked_mul(num).map(|x| x / den) else { return Err(give) };
		if full_out < wanted {
			return Err(give);
		}
		// Ether spent and native bought.
		let (ether_spent, native_out) = if maximal {
			(ether_in, full_out)
		} else {
			// Smallest Ether amount that buys `wanted`: ceil(wanted * den / num).
			let Some(scaled) = wanted.checked_mul(den) else { return Err(give) };
			let spent = scaled.div_ceil(num).min(ether_in);
			(spent, wanted)
		};
		let pot = Pot::get();
		// Take the native token out of the pot first; nothing has changed if this fails.
		if Native::burn_from(&pot, native_out, Preservation::Preserve, Precision::Exact, Fortitude::Polite)
			.is_err()
		{
			return Err(give);
		}
		if Foreign::mint_into(EtherLocation::get(), &pot, ether_spent).is_err() {
			// Undo the burn so the pot is unchanged.
			let _ = Native::mint_into(&pot, native_out);
			return Err(give);
		}
		let mut out = AssetsInHolding::new();
		out.subsume(Asset { id: native_id, fun: Fungible(native_out) });
		if ether_in > ether_spent {
			out.subsume(Asset { id: ether_id, fun: Fungible(ether_in - ether_spent) });
		}
		Ok(out)
	}

	fn quote_exchange_price(give: &Assets, want: &Assets, maximal: bool) -> Option<Assets> {
		let (num, den) = Rate::get();
		if num == 0 || den == 0 {
			return None;
		}
		let ether_id = AssetId(EtherLocation::get());
		let native_id = AssetId(NativeLocation::get());
		let is_ether = |a: &Asset| a.id == ether_id;
		let is_native = |a: &Asset| a.id == native_id;
		match (give.inner().as_slice(), want.inner().as_slice()) {
			([g], [w]) if is_ether(g) && is_native(w) => {
				if maximal {
					// Native obtained by swapping all of `give`.
					let Fungible(amount) = g.fun else { return None };
					Some((native_id, amount.checked_mul(num)? / den).into())
				} else {
					// Ether required to obtain `want`.
					let Fungible(amount) = w.fun else { return None };
					Some((ether_id, amount.checked_mul(den)?.div_ceil(num)).into())
				}
			},
			_ => None,
		}
	}
}

/// Builds the `(AssetId, units per second, units per MB)` triple that
/// `xcm_builder::FixedRateOfFungible` uses to charge XCM execution in Ether.
pub struct EtherFeeRate<EtherLocation, PerSecond, PerMb>(PhantomData<(EtherLocation, PerSecond, PerMb)>);
impl<EtherLocation: Get<Location>, PerSecond: Get<u128>, PerMb: Get<u128>> Get<(AssetId, u128, u128)>
	for EtherFeeRate<EtherLocation, PerSecond, PerMb>
{
	fn get() -> (AssetId, u128, u128) {
		(AssetId(EtherLocation::get()), PerSecond::get(), PerMb::get())
	}
}

/// Builds a distinct foreign-asset location from an index, for pallet-assets benchmarks
/// (pallet-assets' default helper needs an asset id that converts from `u32`).
#[cfg(feature = "runtime-benchmarks")]
pub struct LocationAssetBenchmarkHelper;
#[cfg(feature = "runtime-benchmarks")]
impl polkadot_sdk::pallet_assets::BenchmarkHelper<Location, ()> for LocationAssetBenchmarkHelper {
	fn create_asset_id_parameter(id: u32) -> Location {
		Location::new(1, [Parachain(id)])
	}
	fn create_reserve_id_parameter(_: u32) {}
}
