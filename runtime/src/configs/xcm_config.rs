use crate::{
	AccountId, AllPalletsWithSystem, Balance, Balances, ForeignAssets, ParachainInfo,
	ParachainSystem, PolkadotXcm, Runtime, RuntimeCall, RuntimeEvent, RuntimeOrigin, WeightToFee,
	XcmpQueue,
};
use ccrms_ether_payment::{EtherFeeRate, EthereumAssetsFrom, FixedRateExchange, RelayTokenFrom};
use sp_runtime::traits::AccountIdConversion;

use polkadot_sdk::{
	staging_xcm as xcm, staging_xcm_builder as xcm_builder, staging_xcm_executor as xcm_executor, *,
};

use frame_support::{
	parameter_types,
	traits::{ConstU32, Contains, Equals, Everything, Nothing},
	weights::Weight,
};
use frame_system::EnsureRoot;
use pallet_xcm::XcmPassthrough;
use polkadot_parachain_primitives::primitives::Sibling;
use polkadot_runtime_common::impls::ToAuthor;
use polkadot_sdk::{
	polkadot_sdk_frame::traits::Disabled,
	staging_xcm_builder::{DenyRecursively, DenyThenTry},
};
use xcm::latest::{prelude::*, ROCOCO_GENESIS_HASH};
use xcm_builder::{
	AccountId32Aliases, AllowExplicitUnpaidExecutionFrom, AllowKnownQueryResponses,
	AllowTopLevelPaidExecutionFrom,
	DenyReserveTransferToRelayChain, DescribeAllTerminal, DescribeFamily, EnsureXcmOrigin,
	ExternalConsensusLocationsConverterFor, FixedRateOfFungible, FixedWeightBounds,
	FrameTransactionalProcessor, FungibleAdapter, FungiblesAdapter, HashedDescription, IsConcrete,
	MatchedConvertedConcreteId, NativeAsset, NoChecking, ParentIsPreset, RelayChainAsNative,
	SiblingParachainAsNative, SiblingParachainConvertsVia, SignedAccountId32AsNative,
	SignedToAccountId32, SovereignSignedViaLocation, StartsWithExplicitGlobalConsensus,
	TakeWeightCredit, TrailingSetTopicAsId, UsingComponents, WithComputedOrigin, WithUniqueTopic,
};
use xcm_executor::{
	traits::{Identity, JustTry},
	XcmExecutor,
};

parameter_types! {
	pub const RelayLocation: Location = Location::parent();
	pub const RelayNetwork: Option<NetworkId> = Some(NetworkId::ByGenesis(ROCOCO_GENESIS_HASH));
	pub RelayChainOrigin: RuntimeOrigin = cumulus_pallet_xcm::Origin::Relay.into();
	// Our absolute location. The GlobalConsensus junction lets the executor tell
	// locations on another consensus system (Ethereum) from local ones, which
	// UniversalOrigin and ExternalConsensusLocationsConverterFor need.
	pub UniversalLocation: InteriorLocation =
		[GlobalConsensus(NetworkId::ByGenesis(ROCOCO_GENESIS_HASH)), Parachain(ParachainInfo::parachain_id().into())].into();
}

// --- Ether bridged from Ethereum (Snowbridge → Bridge Hub → AssetHub → CCRMS) ---
//
// Snowbridge mints bridged Ether on AssetHub, which holds the reserve. AssetHub then
// forwards it here as a reserve-backed asset, so CCRMS:
// - trusts AssetHub as the reserve for Ethereum assets and for the relay token that
//   Snowbridge V1 sends with them to pay this chain's execution fee (IsReserve). The
//   template runtime's native balance stands for the relay token, so AssetHub can credit
//   UNIT here: acceptable on the test network, not for production,
// - holds them in ForeignAssets, keyed by location (ForeignAssetsTransactor),
// - accepts Ether for XCM execution fees (Trader),
// - lets an XCM program swap Ether for UNIT at a fixed rate (AssetExchanger), so a
//   user can pay for a rights operation with bridged Ether,
// - accepts AssetHub's claim to speak for Ethereum (UniversalAliases), so a
//   message can act as an Ethereum account, which converts to a local account
//   (ExternalConsensusLocationsConverterFor).
// Before use, Root must register Ether: ForeignAssets.force_create(EtherLocation,
// owner, is_sufficient = true, min_balance = 1), and the exchange account must hold UNIT.
parameter_types! {
	// Chain ID of the local Snowbridge Ethereum network (Sepolia's ID).
	pub EthereumNetwork: NetworkId = NetworkId::Ethereum { chain_id: 11_155_111 };
	pub EtherLocation: Location = Location::new(2, [GlobalConsensus(EthereumNetwork::get())]);
	pub AssetHubLocation: Location = Location::new(1, [Parachain(1000)]);
	pub UniversalAliasPair: (Location, Junction) =
		(AssetHubLocation::get(), GlobalConsensus(EthereumNetwork::get()));
	// XCM execution fee in Ether (test-network values): 0.001 ETH per second of
	// weight and 0.000001 ETH per MB of proof.
	pub const EtherPerSecond: u128 = 1_000_000_000_000_000;
	pub const EtherPerMb: u128 = 1_000_000_000_000;
	// Fixed test rate: 1 ETH (10^18 wei) buys 1,000 UNIT (10^15 base units).
	pub const EtherToNativeRate: (u128, u128) = (1, 1_000);
	pub const ExchangePalletId: frame_support::PalletId = frame_support::PalletId(*b"ccrms/ex");
	pub ExchangePot: AccountId = ExchangePalletId::get().into_account_truncating();
	// Unused: ForeignAssetsTransactor does no teleport checking (NoChecking).
	pub CheckingAccount: AccountId = PolkadotXcm::check_account();
}

/// Type for specifying how a `Location` can be converted into an `AccountId`. This is used
/// when determining ownership of accounts for asset transacting and when attempting to use XCM
/// `Transact` in order to determine the dispatch Origin.
pub type LocationToAccountId = (
	// The parent (Relay-chain) origin converts to the parent `AccountId`.
	ParentIsPreset<AccountId>,
	// Sibling parachain origins convert to AccountId via the `ParaId::into`.
	SiblingParachainConvertsVia<Sibling, AccountId>,
	// Straight up local `AccountId32` origins just alias directly to `AccountId`.
	AccountId32Aliases<RelayNetwork, AccountId>,
	// A user on a sibling chain, (1, [Parachain(n), AccountId32]), gets a per-user
	// account derived by hashing the location's description (DescribeFamily covers
	// locations under the relay chain or a sibling, not other consensus systems).
	HashedDescription<AccountId, DescribeFamily<DescribeAllTerminal>>,
	// Locations on another consensus system: Ethereum itself, an Ethereum account
	// (2, [GlobalConsensus(Ethereum), AccountKey20]), or a parachain of another
	// relay chain. Replaces GlobalConsensusParachainConvertsFor and gives the same
	// accounts for the locations that converter handled.
	ExternalConsensusLocationsConverterFor<UniversalLocation, AccountId>,
);

/// Means for transacting assets on this chain.
pub type LocalAssetTransactor = FungibleAdapter<
	// Use this currency:
	Balances,
	// Use this currency when it is a fungible asset matching the given location or name:
	IsConcrete<RelayLocation>,
	// Do a simple punn to convert an AccountId32 Location into a native chain account ID:
	LocationToAccountId,
	// Our chain's account ID type (we can't get away without mentioning it explicitly):
	AccountId,
	// We don't track any teleports.
	(),
>;

/// Ethereum assets (bridged Ether and ERC-20s) held in ForeignAssets, keyed by location.
pub type ForeignAssetsTransactor = FungiblesAdapter<
	ForeignAssets,
	MatchedConvertedConcreteId<
		Location,
		Balance,
		StartsWithExplicitGlobalConsensus<EthereumNetwork>,
		Identity,
		JustTry,
	>,
	LocationToAccountId,
	AccountId,
	NoChecking,
	CheckingAccount,
>;

/// This is the type we use to convert an (incoming) XCM origin into a local `Origin` instance,
/// ready for dispatching a transaction with Xcm's `Transact`. There is an `OriginKind` which can
/// biases the kind of local `Origin` it will become.
pub type XcmOriginToTransactDispatchOrigin = (
	// Sovereign account converter; this attempts to derive an `AccountId` from the origin location
	// using `LocationToAccountId` and then turn that into the usual `Signed` origin. Useful for
	// foreign chains who want to have a local sovereign account on this chain which they control.
	SovereignSignedViaLocation<LocationToAccountId, RuntimeOrigin>,
	// Native converter for Relay-chain (Parent) location; will convert to a `Relay` origin when
	// recognized.
	RelayChainAsNative<RelayChainOrigin, RuntimeOrigin>,
	// Native converter for sibling Parachains; will convert to a `SiblingPara` origin when
	// recognized.
	SiblingParachainAsNative<cumulus_pallet_xcm::Origin, RuntimeOrigin>,
	// Native signed account converter; this just converts an `AccountId32` origin into a normal
	// `RuntimeOrigin::Signed` origin of the same 32-byte value.
	SignedAccountId32AsNative<RelayNetwork, RuntimeOrigin>,
	// Xcm origins can be represented natively under the Xcm pallet's Xcm origin.
	XcmPassthrough<RuntimeOrigin>,
);

parameter_types! {
	// One XCM operation is 1_000_000_000 weight - almost certainly a conservative estimate.
	pub UnitWeightCost: Weight = Weight::from_parts(1_000_000_000, 64 * 1024);
	pub const MaxInstructions: u32 = 100;
	pub const MaxAssetsIntoHolding: u32 = 64;
}

pub struct ParentOrParentsExecutivePlurality;
impl Contains<Location> for ParentOrParentsExecutivePlurality {
	fn contains(location: &Location) -> bool {
		matches!(location.unpack(), (1, []) | (1, [Plurality { id: BodyId::Executive, .. }]))
	}
}

pub type Barrier = TrailingSetTopicAsId<
	DenyThenTry<
		DenyRecursively<DenyReserveTransferToRelayChain>,
		(
			TakeWeightCredit,
			// Responses to queries this chain registered, e.g. the outcome reports
			// that pallet-rights-client waits for (ReportTransactStatus).
			AllowKnownQueryResponses<PolkadotXcm>,
			WithComputedOrigin<
				(
					AllowTopLevelPaidExecutionFrom<Everything>,
					AllowExplicitUnpaidExecutionFrom<ParentOrParentsExecutivePlurality>,
					// ^^^ Parent and its exec plurality get free execution
				),
				UniversalLocation,
				ConstU32<8>,
			>,
		),
	>,
>;

pub struct XcmConfig;
impl xcm_executor::Config for XcmConfig {
	type RuntimeCall = RuntimeCall;
	type XcmSender = XcmRouter;
	type XcmEventEmitter = PolkadotXcm;
	// How to withdraw and deposit an asset.
	type AssetTransactor = (LocalAssetTransactor, ForeignAssetsTransactor);
	type OriginConverter = XcmOriginToTransactDispatchOrigin;
	type IsReserve = (
		NativeAsset,
		EthereumAssetsFrom<AssetHubLocation, EthereumNetwork>,
		// Snowbridge V1 pays this chain's execution fee in the relay token, sent by AssetHub.
		RelayTokenFrom<AssetHubLocation>,
	);
	type IsTeleporter = (); // Teleporting is disabled.
	type UniversalLocation = UniversalLocation;
	type Barrier = Barrier;
	type Weigher = FixedWeightBounds<UnitWeightCost, RuntimeCall, MaxInstructions>;
	type Trader = (
		UsingComponents<WeightToFee, RelayLocation, AccountId, Balances, ToAuthor<Runtime>>,
		// Fees paid in Ether are not credited to anyone (burned) on the test network.
		FixedRateOfFungible<EtherFeeRate<EtherLocation, EtherPerSecond, EtherPerMb>, ()>,
	);
	type ResponseHandler = PolkadotXcm;
	type AssetTrap = PolkadotXcm;
	type AssetClaims = PolkadotXcm;
	type SubscriptionService = PolkadotXcm;
	type PalletInstancesInfo = AllPalletsWithSystem;
	type MaxAssetsIntoHolding = MaxAssetsIntoHolding;
	type AssetLocker = ();
	type AssetExchanger = FixedRateExchange<
		EtherLocation,
		RelayLocation,
		EtherToNativeRate,
		ExchangePot,
		ForeignAssets,
		Balances,
		AccountId,
	>;
	type FeeManager = ();
	type MessageExporter = ();
	// AssetHub may speak for Ethereum (UniversalOrigin(GlobalConsensus(Ethereum))),
	// as Snowbridge requires; no other chain may.
	type UniversalAliases = Equals<UniversalAliasPair>;
	type CallDispatcher = RuntimeCall;
	type SafeCallFilter = Everything;
	type Aliasers = Nothing;
	type TransactionalProcessor = FrameTransactionalProcessor;
	type HrmpNewChannelOpenRequestHandler = ();
	type HrmpChannelAcceptedHandler = ();
	type HrmpChannelClosingHandler = ();
	type XcmRecorder = PolkadotXcm;
}

/// Converts a local signed origin into an XCM location. Forms the basis for local origins
/// sending/executing XCMs.
pub type LocalOriginToLocation = SignedToAccountId32<RuntimeOrigin, AccountId, RelayNetwork>;

/// The means for routing XCM messages which are not for local execution into the right message
/// queues.
pub type XcmRouter = WithUniqueTopic<(
	// Two routers - use UMP to communicate with the relay chain:
	cumulus_primitives_utility::ParentAsUmp<ParachainSystem, (), ()>,
	// ..and XCMP to communicate with the sibling chains.
	XcmpQueue,
)>;

impl pallet_xcm::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type SendXcmOrigin = EnsureXcmOrigin<RuntimeOrigin, LocalOriginToLocation>;
	type XcmRouter = XcmRouter;
	type ExecuteXcmOrigin = EnsureXcmOrigin<RuntimeOrigin, LocalOriginToLocation>;
	type XcmExecuteFilter = Everything;
	// ^ Enable dispatchable execute for local XCM testing.
	type XcmExecutor = XcmExecutor<XcmConfig>;
	type XcmTeleportFilter = Everything;
	type XcmReserveTransferFilter = Everything;
	type Weigher = FixedWeightBounds<UnitWeightCost, RuntimeCall, MaxInstructions>;
	type UniversalLocation = UniversalLocation;
	type RuntimeOrigin = RuntimeOrigin;
	type RuntimeCall = RuntimeCall;

	const VERSION_DISCOVERY_QUEUE_SIZE: u32 = 100;
	// ^ Override for AdvertisedXcmVersion default
	type AdvertisedXcmVersion = pallet_xcm::CurrentXcmVersion;
	type Currency = Balances;
	type CurrencyMatcher = ();
	type TrustedLockers = ();
	type SovereignAccountOf = LocationToAccountId;
	type MaxLockers = ConstU32<8>;
	type WeightInfo = pallet_xcm::TestWeightInfo;
	type AdminOrigin = EnsureRoot<AccountId>;
	type MaxRemoteLockConsumers = ConstU32<0>;
	type RemoteLockConsumerIdentifier = ();
	// Aliasing is disabled: xcm_executor::Config::Aliasers is set to `Nothing`.
	type AuthorizedAliasConsideration = Disabled;
}

impl cumulus_pallet_xcm::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type XcmExecutor = XcmExecutor<XcmConfig>;
}
