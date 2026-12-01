// Mock parachain runtime for XCM integration tests.
// Used by both ParaA (content-rights chain) and ParaB (consumer chain).

use polkadot_sdk::{
	staging_xcm as xcm, staging_xcm_builder as xcm_builder,
	staging_xcm_executor as xcm_executor, *,
};

use frame_support::{
	construct_runtime, derive_impl, parameter_types,
	traits::{AsEnsureOriginWithArg, ConstU32, ConstU64, ConstU128, Everything, Nothing},
	weights::Weight,
};
use frame_system::EnsureRoot;
use sp_runtime::{
	traits::{IdentifyAccount, IdentityLookup, Verify},
	AccountId32, BuildStorage, MultiSignature,
};

use xcm::latest::prelude::*;
use xcm_builder::{
	AccountId32Aliases, AllowKnownQueryResponses, AllowTopLevelPaidExecutionFrom, DescribeAllTerminal,
	DescribeFamily, EnsureXcmOrigin, ExternalConsensusLocationsConverterFor, FixedRateOfFungible,
	FixedWeightBounds, FrameTransactionalProcessor, FungibleAdapter, FungiblesAdapter,
	HashedDescription, IsConcrete, MatchedConvertedConcreteId, NativeAsset, NoChecking,
	ParentIsPreset, SignedAccountId32AsNative, SignedToAccountId32, SovereignSignedViaLocation,
	StartsWithExplicitGlobalConsensus, TakeWeightCredit, TrailingSetTopicAsId, WithComputedOrigin,
};
use xcm_executor::traits::{Identity, JustTry};
use ccrms_ether_payment::{EtherFeeRate, EthereumAssetsFrom, FixedRateExchange, RelayTokenFrom};
use frame_support::traits::Equals;
use sp_runtime::traits::AccountIdConversion;
use xcm_executor::XcmExecutor;
use xcm_simulator::mock_message_queue;

pub type AccountId = AccountId32;
pub type Balance = u128;

pub type Signature = MultiSignature;
pub type AccountPublic = <Signature as Verify>::Signer;

parameter_types! {
	pub const BlockHashCount: u64 = 250;
}

#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Runtime {
	type AccountId = AccountId;
	type Lookup = IdentityLookup<Self::AccountId>;
	type Block = frame_system::mocking::MockBlock<Runtime>;
	type AccountData = pallet_balances::AccountData<Balance>;
}

#[derive_impl(pallet_balances::config_preludes::TestDefaultConfig)]
impl pallet_balances::Config for Runtime {
	type Balance = Balance;
	type AccountStore = System;
}

// Mock message queue from xcm-simulator (handles DMP + XCMP)
impl mock_message_queue::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type XcmExecutor = XcmExecutor<XcmConfig>;
}

// --- Foreign assets: Ether bridged from Ethereum (matches production) ---

impl pallet_assets::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type Balance = Balance;
	type RemoveItemsLimit = ConstU32<1000>;
	type AssetId = Location;
	type AssetIdParameter = Location;
	type ReserveData = ();
	type Currency = Balances;
	type CreateOrigin = AsEnsureOriginWithArg<frame_system::EnsureSigned<AccountId>>;
	type ForceOrigin = EnsureRoot<AccountId>;
	type AssetDeposit = ConstU128<1>;
	type AssetAccountDeposit = ConstU128<1>;
	type MetadataDepositBase = ConstU128<1>;
	type MetadataDepositPerByte = ConstU128<1>;
	type ApprovalDeposit = ConstU128<1>;
	type StringLimit = ConstU32<50>;
	type Holder = ();
	type Freezer = ();
	type Extra = ();
	type WeightInfo = ();
	type CallbackHandle = ();
	#[cfg(feature = "runtime-benchmarks")]
	type BenchmarkHelper = ccrms_ether_payment::LocationAssetBenchmarkHelper;
}

// --- pallet-nfts (required by pallet-content-rights) ---

parameter_types! {
	pub storage Features: pallet_nfts::PalletFeatures = pallet_nfts::PalletFeatures::all_enabled();
}

impl pallet_nfts::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type CollectionId = u32;
	type ItemId = u32;
	type Currency = Balances;
	type CreateOrigin = AsEnsureOriginWithArg<frame_system::EnsureSigned<Self::AccountId>>;
	type ForceOrigin = EnsureRoot<Self::AccountId>;
	type Locker = ();
	type CollectionDeposit = ConstU128<2>;
	type ItemDeposit = ConstU128<1>;
	type MetadataDepositBase = ConstU128<1>;
	type AttributeDepositBase = ConstU128<1>;
	type DepositPerByte = ConstU128<1>;
	type StringLimit = ConstU32<50>;
	type KeyLimit = ConstU32<50>;
	type ValueLimit = ConstU32<50>;
	type ApprovalsLimit = ConstU32<10>;
	type ItemAttributesApprovalsLimit = ConstU32<2>;
	type MaxTips = ConstU32<10>;
	type MaxDeadlineDuration = ConstU64<10000>;
	type MaxAttributesPerCall = ConstU32<2>;
	type Features = Features;
	type OffchainSignature = Signature;
	type OffchainPublic = AccountPublic;
	type WeightInfo = ();
	#[cfg(feature = "runtime-benchmarks")]
	type Helper = ();
	type BlockNumberProvider = frame_system::Pallet<Runtime>;
}

// --- pallet-content-rights ---

parameter_types! {
	pub const MinAutoRenewPeriod: u32 = 100;
}

impl pallet_content_rights::Config for Runtime {
	type PaymentCurrency = Balances;
	type MinAutoRenewPeriod = MinAutoRenewPeriod;
	type ContentRightsWeightInfo = pallet_content_rights::weights::SubstrateWeight<Runtime>;
}

// --- XCM Configuration ---

parameter_types! {
	pub const KsmLocation: Location = Location::parent();
	pub const RelayNetwork: Option<NetworkId> = None;
	pub UniversalLocation: InteriorLocation = [GlobalConsensus(ByGenesis([0; 32])), Parachain(mock_message_queue::ParachainId::<Runtime>::get().into())].into();
	pub UnitWeightCost: Weight = Weight::from_parts(1_000_000_000, 64 * 1024);
	pub const MaxInstructions: u32 = 100;
	pub const MaxAssetsIntoHolding: u32 = 64;
	// Low rate for testing — 1 token per second, 1 per MB
	pub KsmPerSecondPerByte: (AssetId, u128, u128) =
		(AssetId(KsmLocation::get()), 1, 1);
	// Ether bridged from Ethereum through AssetHub (matches production).
	pub EthereumNetwork: NetworkId = NetworkId::Ethereum { chain_id: 11_155_111 };
	pub EtherLocation: Location = Location::new(2, [GlobalConsensus(EthereumNetwork::get())]);
	pub AssetHubLocation: Location = Location::new(1, [Parachain(1000)]);
	pub UniversalAliasPair: (Location, Junction) =
		(AssetHubLocation::get(), GlobalConsensus(EthereumNetwork::get()));
	// Execution fee in Ether: 0.001 ETH per second of weight, 0.000001 ETH per MB of proof.
	pub const EtherPerSecond: u128 = 1_000_000_000_000_000;
	pub const EtherPerMb: u128 = 1_000_000_000_000;
	// Test rate: 1,000,000 wei buys one native base unit.
	pub const EtherToNativeRate: (u128, u128) = (1, 1_000_000);
	pub const ExchangePalletId: frame_support::PalletId = frame_support::PalletId(*b"ccrms/ex");
	pub ExchangePot: AccountId = ExchangePalletId::get().into_account_truncating();
	// Unused: ForeignAssetsTransactor does no teleport checking (NoChecking).
	pub CheckingAccount: AccountId = frame_support::PalletId(*b"py/xcmch").into_account_truncating();
}

pub type LocationToAccountId = (
	ParentIsPreset<AccountId>,
	xcm_builder::SiblingParachainConvertsVia<
		polkadot_parachain_primitives::primitives::Sibling,
		AccountId,
	>,
	AccountId32Aliases<RelayNetwork, AccountId>,
	// Matches the production runtime (runtime/src/configs/xcm_config.rs):
	// a user location on a sibling chain, (1, [Parachain(n), AccountId32]),
	// converts to a per-user account derived by hashing its description.
	HashedDescription<AccountId, DescribeFamily<DescribeAllTerminal>>,
	// Matches production: locations on another consensus system, e.g. an
	// Ethereum account (2, [GlobalConsensus(Ethereum), AccountKey20]).
	ExternalConsensusLocationsConverterFor<UniversalLocation, AccountId>,
);

pub type LocalAssetTransactor = FungibleAdapter<
	Balances,
	IsConcrete<KsmLocation>,
	LocationToAccountId,
	AccountId,
	(),
>;

/// Ethereum assets held in `ForeignAssets`, keyed by their location (matches production).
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

type XcmOriginToCallOrigin = (
	SovereignSignedViaLocation<LocationToAccountId, RuntimeOrigin>,
	SignedAccountId32AsNative<RelayNetwork, RuntimeOrigin>,
);

// Matches production: a trailing SetTopic (which the executor appends to
// query responses) is stripped before the barriers run.
pub type Barrier = TrailingSetTopicAsId<(
	TakeWeightCredit,
	// Matches production: accept responses to queries this chain registered
	// (the CCRMS outcome reports that pallet-rights-client waits for).
	AllowKnownQueryResponses<XcmPallet>,
	// Matches production: allow up to eight origin-altering prefixes
	// (e.g. the DescendOrigin that pallet-xcm prepends for a signed sender)
	// before the paid-execution check.
	WithComputedOrigin<
		AllowTopLevelPaidExecutionFrom<Everything>,
		UniversalLocation,
		ConstU32<8>,
	>,
)>;

pub struct XcmConfig;
impl xcm_executor::Config for XcmConfig {
	type RuntimeCall = RuntimeCall;
	type XcmSender = XcmRouter;
	type XcmEventEmitter = XcmPallet;
	type AssetTransactor = (LocalAssetTransactor, ForeignAssetsTransactor);
	type OriginConverter = XcmOriginToCallOrigin;
	type IsReserve = (
		NativeAsset,
		EthereumAssetsFrom<AssetHubLocation, EthereumNetwork>,
		RelayTokenFrom<AssetHubLocation>,
	);
	type IsTeleporter = ();
	type UniversalLocation = UniversalLocation;
	type Barrier = Barrier;
	type Weigher = FixedWeightBounds<UnitWeightCost, RuntimeCall, MaxInstructions>;
	// Ether first: the KSM test rate rounds every fee to zero, so it would
	// otherwise accept any payment, Ether included, for free.
	type Trader = (
		FixedRateOfFungible<EtherFeeRate<EtherLocation, EtherPerSecond, EtherPerMb>, ()>,
		FixedRateOfFungible<KsmPerSecondPerByte, ()>,
	);
	type ResponseHandler = XcmPallet;
	type AssetTrap = XcmPallet;
	type AssetClaims = XcmPallet;
	type SubscriptionService = XcmPallet;
	type PalletInstancesInfo = AllPalletsWithSystem;
	type MaxAssetsIntoHolding = MaxAssetsIntoHolding;
	type AssetLocker = ();
	type AssetExchanger = FixedRateExchange<
		EtherLocation,
		KsmLocation,
		EtherToNativeRate,
		ExchangePot,
		ForeignAssets,
		Balances,
		AccountId,
	>;
	type FeeManager = ();
	type MessageExporter = ();
	type UniversalAliases = Equals<UniversalAliasPair>;
	type CallDispatcher = RuntimeCall;
	type SafeCallFilter = Everything;
	type Aliasers = Nothing;
	type TransactionalProcessor = FrameTransactionalProcessor;
	type HrmpNewChannelOpenRequestHandler = ();
	type HrmpChannelAcceptedHandler = ();
	type HrmpChannelClosingHandler = ();
	type XcmRecorder = XcmPallet;
}

pub type LocalOriginToLocation = SignedToAccountId32<RuntimeOrigin, AccountId, RelayNetwork>;

pub type XcmRouter = xcm_builder::EnsureDecodableXcm<crate::ParachainXcmRouter<MsgQueue>>;

impl pallet_xcm::Config for Runtime {
	type RuntimeEvent = RuntimeEvent;
	type SendXcmOrigin = EnsureXcmOrigin<RuntimeOrigin, LocalOriginToLocation>;
	type XcmRouter = XcmRouter;
	type ExecuteXcmOrigin = EnsureXcmOrigin<RuntimeOrigin, LocalOriginToLocation>;
	type XcmExecuteFilter = Everything;
	type XcmExecutor = XcmExecutor<XcmConfig>;
	type XcmTeleportFilter = Nothing;
	type XcmReserveTransferFilter = Everything;
	type Weigher = FixedWeightBounds<UnitWeightCost, RuntimeCall, MaxInstructions>;
	type UniversalLocation = UniversalLocation;
	type RuntimeOrigin = RuntimeOrigin;
	type RuntimeCall = RuntimeCall;
	const VERSION_DISCOVERY_QUEUE_SIZE: u32 = 100;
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
	type AuthorizedAliasConsideration = polkadot_sdk::polkadot_sdk_frame::traits::Disabled;
}

// --- pallet-rights-client (sending side; ParaB uses it to reach ParaA) ---

parameter_types! {
	pub RightsChain: Location = Location::new(1, [Parachain(100)]);
	pub SelfLocation: Location =
		Location::new(1, [Parachain(mock_message_queue::ParachainId::<Runtime>::get().into())]);
	pub ExecutionFee: Asset = (Parent, 50_000u128).into();
	pub const RightsPalletIndex: u8 = 5;
	pub const QueryTimeout: u64 = 100;
	pub const ClientOperator: AccountId = AccountId32::new([0xEE; 32]);
	pub const ClientPalletId: frame_support::PalletId = frame_support::PalletId(*b"ccrms/cl");
}

impl pallet_rights_client::Config for Runtime {
	type NotifyCall = RuntimeCall;
	type ResponseOrigin = pallet_xcm::EnsureResponse<Everything>;
	type EscrowCurrency = Balances;
	type RightsChain = RightsChain;
	type RightsPalletIndex = RightsPalletIndex;
	type SelfLocation = SelfLocation;
	type ExecutionFee = ExecutionFee;
	type QueryTimeout = QueryTimeout;
	type Operator = ClientOperator;
	type PalletId = ClientPalletId;
	type ClientWeightInfo = pallet_rights_client::weights::SubstrateWeight<Runtime>;
	#[cfg(feature = "runtime-benchmarks")]
	type BenchmarkHelper = ClientBenchHelper;
}

#[cfg(feature = "runtime-benchmarks")]
pub struct ClientBenchHelper;
#[cfg(feature = "runtime-benchmarks")]
impl pallet_rights_client::BenchmarkHelper<RuntimeOrigin> for ClientBenchHelper {
	fn prepare_delivery() {}
	fn response_origin(responder: Location) -> RuntimeOrigin {
		pallet_xcm::Origin::Response(responder).into()
	}
}

construct_runtime! {
	pub enum Runtime {
		System: frame_system,
		Balances: pallet_balances,
		MsgQueue: mock_message_queue,
		XcmPallet: pallet_xcm,
		Nfts: pallet_nfts,
		ContentRights: pallet_content_rights,
		RightsClient: pallet_rights_client,
		ForeignAssets: pallet_assets,
	}
}

pub fn new_ext(para_id: u32) -> sp_io::TestExternalities {
	let mut t = frame_system::GenesisConfig::<Runtime>::default()
		.build_storage()
		.unwrap();

	pallet_balances::GenesisConfig::<Runtime> {
		balances: vec![
			(AccountId32::from([1u8; 32]), 1_000_000_000_000),
			(AccountId32::from([2u8; 32]), 1_000_000_000_000),
			(AccountId32::from([3u8; 32]), 1_000_000_000_000),
			// The fixed-rate exchange account, which sells the native token for Ether.
			(ExchangePot::get(), 1_000_000_000_000),
		],
		dev_accounts: None,
	}
	.assimilate_storage(&mut t)
	.unwrap();

	let mut ext = sp_io::TestExternalities::new(t);
	ext.execute_with(|| {
		System::set_block_number(1);
		MsgQueue::set_para_id(para_id.into());
		// Register Ether as a sufficient foreign asset (production: sudo or genesis).
		frame_support::assert_ok!(ForeignAssets::force_create(
			RuntimeOrigin::root(),
			EtherLocation::get(),
			AccountId32::from([1u8; 32]),
			true,
			1,
		));
	});
	ext
}
