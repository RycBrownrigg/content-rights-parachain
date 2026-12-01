// XCM integration tests for cross-chain content rights management.
//
// Uses xcm-simulator to test full message routing between a mock relay chain
// and two parachains:
//   - ParaA (para 100): content-rights chain (registers content, manages rights)
//   - ParaB (para 200): consumer chain (sends XCM Transact to subscribe/purchase)
//   - AssetHub (para 1000): stands in for AssetHub, the reserve for Ether bridged
//     from Ethereum by Snowbridge; it forwards Ether to ParaA

pub mod parachain;
pub mod relay_chain;

use polkadot_sdk::{
	staging_xcm as xcm, staging_xcm_builder as xcm_builder,
	staging_xcm_executor as xcm_executor, *,
};
use xcm::latest::prelude::*;
use xcm_simulator::{decl_test_network, TestExt};

use sp_runtime::{traits::AccountIdConversion, AccountId32};

// Declare the mock relay chain
xcm_simulator::decl_test_relay_chain! {
	pub struct Relay {
		Runtime = relay_chain::Runtime,
		RuntimeCall = relay_chain::RuntimeCall,
		RuntimeEvent = relay_chain::RuntimeEvent,
		XcmConfig = relay_chain::XcmConfig,
		MessageQueue = relay_chain::MessageQueue,
		System = relay_chain::System,
		new_ext = relay_chain::new_ext(),
	}
}

// ParaA: content-rights parachain (para ID 100)
xcm_simulator::decl_test_parachain! {
	pub struct ParaA {
		Runtime = parachain::Runtime,
		XcmpMessageHandler = parachain::MsgQueue,
		DmpMessageHandler = parachain::MsgQueue,
		new_ext = parachain::new_ext(100),
	}
}

// ParaB: consumer parachain (para ID 200)
xcm_simulator::decl_test_parachain! {
	pub struct ParaB {
		Runtime = parachain::Runtime,
		XcmpMessageHandler = parachain::MsgQueue,
		DmpMessageHandler = parachain::MsgQueue,
		new_ext = parachain::new_ext(200),
	}
}

// AssetHub stand-in (para ID 1000): the reserve for Ether bridged from Ethereum.
xcm_simulator::decl_test_parachain! {
	pub struct AssetHub {
		Runtime = parachain::Runtime,
		XcmpMessageHandler = parachain::MsgQueue,
		DmpMessageHandler = parachain::MsgQueue,
		new_ext = parachain::new_ext(1000),
	}
}

decl_test_network! {
	pub struct MockNet {
		relay_chain = Relay,
		parachains = vec![
			(100, ParaA),
			(200, ParaB),
			(1000, AssetHub),
		],
	}
}

// --- Test helpers ---

const CREATOR: AccountId32 = AccountId32::new([1u8; 32]);
const BENEFICIARY: AccountId32 = AccountId32::new([2u8; 32]);

fn default_title() -> frame_support::BoundedVec<u8, frame_support::traits::ConstU32<128>> {
	b"Test Content".to_vec().try_into().unwrap()
}

/// Register content on ParaA and return the content_id.
fn register_content_on_para_a() -> u32 {
	ParaA::execute_with(|| {
		let content_id = pallet_content_rights::NextContentId::<parachain::Runtime>::get();
		frame_support::assert_ok!(
			pallet_content_rights::Pallet::<parachain::Runtime>::register_content(
				parachain::RuntimeOrigin::signed(CREATOR),
				[0u8; 32],        // metadata_hash
				default_title(),
				1_000,             // subscription_price
				100,               // ppv_price
				5_000,             // ownership_price
				100,               // period_length (blocks)
			)
		);
		content_id
	})
}

/// Get the sovereign account of a parachain on another chain.
fn sovereign_account_of(para_id: u32) -> AccountId32 {
	// Sovereign accounts for sibling parachains use Sibling prefix.
	polkadot_parachain_primitives::primitives::Sibling::from(para_id).into_account_truncating()
}

/// Fund a sovereign account on ParaA so it can pay for rights.
fn fund_sovereign_on_para_a(para_id: u32, amount: u128) {
	let sovereign = sovereign_account_of(para_id);
	ParaA::execute_with(|| {
		frame_support::assert_ok!(
			pallet_balances::Pallet::<parachain::Runtime>::force_set_balance(
				parachain::RuntimeOrigin::root(),
				sovereign.into(),
				amount,
			)
		);
	});
}

// --- P1.1: signed cross-chain users (DescendOrigin + HashedDescription) ---

const ALICE: AccountId32 = AccountId32::new([0xA1; 32]);
const BOB: AccountId32 = AccountId32::new([0xB0; 32]);

/// The account a user on a sibling parachain controls on ParaA, derived the
/// same way the runtime derives it: HashedDescription over the location
/// (1, [Parachain(para_id), AccountId32]).
fn derived_account_on_para_a(para_id: u32, user: &AccountId32) -> AccountId32 {
	use xcm_executor::traits::ConvertLocation;
	let id: [u8; 32] = user.clone().into();
	let location = Location::new(
		1,
		[Parachain(para_id), Junction::AccountId32 { network: None, id }],
	);
	xcm_builder::HashedDescription::<
		AccountId32,
		xcm_builder::DescribeFamily<xcm_builder::DescribeAllTerminal>,
	>::convert_location(&location)
	.expect("a sibling user location is describable; qed")
}

/// Set an account's balance on ParaA.
fn fund_on_para_a(who: &AccountId32, amount: u128) {
	ParaA::execute_with(|| {
		frame_support::assert_ok!(
			pallet_balances::Pallet::<parachain::Runtime>::force_set_balance(
				parachain::RuntimeOrigin::root(),
				who.clone(),
				amount,
			)
		);
	});
}

/// Send `call` to ParaA as a signed user on ParaB, through the ordinary
/// `polkadotXcm.send` extrinsic. pallet-xcm prepends DescendOrigin(AccountId32),
/// so ParaA sees the origin (1, [Parachain(200), AccountId32]) and both fees
/// and the dispatched call use that user's derived account, not ParaB's
/// sovereign account.
fn signed_send_from_para_b(sender: AccountId32, call: parachain::RuntimeCall) {
	let message: Xcm<()> = Xcm(vec![
		WithdrawAsset((Parent, 50_000u128).into()),
		BuyExecution { fees: (Parent, 50_000u128).into(), weight_limit: Unlimited },
		Transact {
			origin_kind: OriginKind::SovereignAccount,
			call: codec::Encode::encode(&call).into(),
			fallback_max_weight: None,
		},
	]);
	ParaB::execute_with(|| {
		frame_support::assert_ok!(
			pallet_balances::Pallet::<parachain::Runtime>::force_set_balance(
				parachain::RuntimeOrigin::root(),
				sender.clone(),
				1_000_000_000,
			)
		);
		frame_support::assert_ok!(parachain::XcmPallet::send(
			parachain::RuntimeOrigin::signed(sender),
			Box::new(xcm::VersionedLocation::from(Location::new(1, [Parachain(100)]))),
			Box::new(xcm::VersionedXcm::from(message)),
		));
	});
}

#[cfg(test)]
mod tests {
	use super::*;
	use codec::Encode;
	use frame_support::assert_ok;
	use xcm_simulator::TestExt;

	/// Test 1: Verify that XCM Transact from a sibling parachain
	/// correctly dispatches xcm_subscribe on the content-rights chain.
	#[test]
	fn xcm_transact_subscribe_from_sibling() {
		MockNet::reset();

		// Step 1: Register content on ParaA
		let content_id = register_content_on_para_a();

		// Step 2: Fund ParaB's sovereign account on ParaA
		fund_sovereign_on_para_a(200, 100_000);

		// Step 3: From ParaB, send XCM Transact to ParaA with xcm_subscribe
		ParaB::execute_with(|| {
			let call = parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_subscribe {
					content_id,
					beneficiary: BENEFICIARY,
				},
			);

			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution {
						fees: (Parent, 50_000u128).into(),
						weight_limit: Unlimited,
					},
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});

		// Step 4: Verify subscription was created on ParaA for the beneficiary
		ParaA::execute_with(|| {
			let sub = pallet_content_rights::Subscriptions::<parachain::Runtime>::get(
				content_id,
				&BENEFICIARY,
			);
			assert!(sub.is_some(), "Beneficiary should have a subscription");

			let sub = sub.unwrap();
			assert_eq!(sub.expiry_block, 1 + 100); // block 1 + period 100

			// Verify the sovereign account does NOT have a subscription
			let sovereign = sovereign_account_of(200);
			let sovereign_sub = pallet_content_rights::Subscriptions::<parachain::Runtime>::get(
				content_id,
				&sovereign,
			);
			assert!(sovereign_sub.is_none(), "Sovereign account should NOT have a subscription");
		});
	}

	/// Test 2: Cross-chain ownership purchase via XCM Transact.
	#[test]
	fn xcm_transact_purchase_ownership_from_sibling() {
		MockNet::reset();

		let content_id = register_content_on_para_a();
		fund_sovereign_on_para_a(200, 100_000);

		ParaB::execute_with(|| {
			let call = parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_purchase_ownership {
					content_id,
					beneficiary: BENEFICIARY,
				},
			);

			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution {
						fees: (Parent, 50_000u128).into(),
						weight_limit: Unlimited,
					},
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});

		ParaA::execute_with(|| {
			assert!(
				pallet_content_rights::Ownership::<parachain::Runtime>::get(
					content_id,
					&BENEFICIARY,
				)
				.is_some(),
				"Beneficiary should own the content"
			);

			let sovereign = sovereign_account_of(200);
			assert!(
				pallet_content_rights::Ownership::<parachain::Runtime>::get(
					content_id,
					&sovereign,
				)
				.is_none(),
				"Sovereign account should NOT own the content"
			);
		});
	}

	/// Test 3: Cross-chain view pack purchase via XCM Transact.
	#[test]
	fn xcm_transact_purchase_views_from_sibling() {
		MockNet::reset();

		let content_id = register_content_on_para_a();
		fund_sovereign_on_para_a(200, 100_000);

		ParaB::execute_with(|| {
			let call = parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_purchase_views {
					content_id,
					beneficiary: BENEFICIARY,
					num_views: 5,
				},
			);

			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution {
						fees: (Parent, 50_000u128).into(),
						weight_limit: Unlimited,
					},
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});

		ParaA::execute_with(|| {
			let pack = pallet_content_rights::ViewPacks::<parachain::Runtime>::get(
				content_id,
				&BENEFICIARY,
			);
			assert!(pack.is_some(), "Beneficiary should have a view pack");
			assert_eq!(pack.unwrap().views_remaining, 5);
		});
	}

	/// Test 4: Cross-chain subscription renewal via XCM Transact.
	#[test]
	fn xcm_transact_renew_subscription_from_sibling() {
		MockNet::reset();

		let content_id = register_content_on_para_a();
		fund_sovereign_on_para_a(200, 200_000);

		// First subscribe
		ParaB::execute_with(|| {
			let call = parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_subscribe {
					content_id,
					beneficiary: BENEFICIARY,
				},
			);

			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution {
						fees: (Parent, 50_000u128).into(),
						weight_limit: Unlimited,
					},
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});

		// Advance past expiry on ParaA
		ParaA::execute_with(|| {
			frame_system::Pallet::<parachain::Runtime>::set_block_number(101);
		});

		// Now renew
		ParaB::execute_with(|| {
			let call = parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_renew_subscription {
					content_id,
					beneficiary: BENEFICIARY,
				},
			);

			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution {
						fees: (Parent, 50_000u128).into(),
						weight_limit: Unlimited,
					},
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});

		ParaA::execute_with(|| {
			let sub = pallet_content_rights::Subscriptions::<parachain::Runtime>::get(
				content_id,
				&BENEFICIARY,
			);
			assert!(sub.is_some(), "Subscription should still exist");
			assert_eq!(sub.unwrap().expiry_block, 101 + 100, "Expiry should be renewed from block 101");
		});
	}

	/// Test 5: XCM Transact fails if content doesn't exist.
	#[test]
	fn xcm_transact_subscribe_nonexistent_content() {
		MockNet::reset();
		fund_sovereign_on_para_a(200, 100_000);

		ParaB::execute_with(|| {
			let call = parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_subscribe {
					content_id: 999, // doesn't exist
					beneficiary: BENEFICIARY,
				},
			);

			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution {
						fees: (Parent, 50_000u128).into(),
						weight_limit: Unlimited,
					},
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});

		// Subscription should NOT exist
		ParaA::execute_with(|| {
			assert!(
				pallet_content_rights::Subscriptions::<parachain::Runtime>::get(
					999,
					&BENEFICIARY,
				)
				.is_none(),
				"No subscription should be created for non-existent content"
			);
		});
	}

	/// Test 6: Verify that the relay chain can also send Transact to the parachain.
	#[test]
	fn relay_transact_to_parachain() {
		MockNet::reset();

		let content_id = register_content_on_para_a();

		// Fund relay's sovereign account on ParaA
		// ParentIsPreset derives the account from b"Parent" with trailing zeros
		ParaA::execute_with(|| {
			use codec::Decode;
			let relay_sovereign = AccountId32::decode(
				&mut sp_runtime::traits::TrailingZeroInput::new(b"Parent"),
			)
			.expect("infinite input; qed");
			frame_support::assert_ok!(
				pallet_balances::Pallet::<parachain::Runtime>::force_set_balance(
					parachain::RuntimeOrigin::root(),
					relay_sovereign,
					100_000,
				)
			);
		});

		// Send Transact from relay to ParaA (with paid execution)
		Relay::execute_with(|| {
			let call = parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_subscribe {
					content_id,
					beneficiary: BENEFICIARY,
				},
			);

			assert_ok!(relay_chain::XcmPallet::send_xcm(
				Here,
				Parachain(100),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution {
						fees: (Parent, 50_000u128).into(),
						weight_limit: Unlimited,
					},
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});

		ParaA::execute_with(|| {
			let sub = pallet_content_rights::Subscriptions::<parachain::Runtime>::get(
				content_id,
				&BENEFICIARY,
			);
			assert!(sub.is_some(), "Beneficiary should have a subscription from relay Transact");
		});
	}

	/// Test 7 (P1.1): a signed user on ParaB holds ownership through their
	/// derived account on ParaA and transfers it with xcm_transfer_ownership.
	/// The Finding B check (authorizer == from) holds remotely because the
	/// dispatch origin and `from` are the same HashedDescription-derived account.
	#[test]
	fn xcm_signed_user_transfers_own_ownership() {
		MockNet::reset();

		let content_id = register_content_on_para_a();
		let alice_on_a = derived_account_on_para_a(200, &ALICE);
		assert_ne!(alice_on_a, ALICE, "derived account differs from the raw key");
		assert_ne!(alice_on_a, sovereign_account_of(200), "and from ParaB's sovereign");
		// Two messages x 50_000 fees, plus the 5_000 ownership price.
		fund_on_para_a(&alice_on_a, 200_000);

		// Step 1: Alice buys ownership for her own derived account.
		signed_send_from_para_b(
			ALICE,
			parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_purchase_ownership {
					content_id,
					beneficiary: alice_on_a.clone(),
				},
			),
		);
		ParaA::execute_with(|| {
			assert!(
				pallet_content_rights::Ownership::<parachain::Runtime>::get(content_id, &alice_on_a)
					.is_some(),
				"Alice's derived account should own the content"
			);
		});

		// Step 2: Alice transfers it to BENEFICIARY, from ParaB.
		signed_send_from_para_b(
			ALICE,
			parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_transfer_ownership {
					content_id,
					from: alice_on_a.clone(),
					to: BENEFICIARY,
				},
			),
		);
		ParaA::execute_with(|| {
			assert!(
				pallet_content_rights::Ownership::<parachain::Runtime>::get(content_id, &BENEFICIARY)
					.is_some(),
				"BENEFICIARY should now own the content"
			);
			assert!(
				pallet_content_rights::Ownership::<parachain::Runtime>::get(content_id, &alice_on_a)
					.is_none(),
				"Alice's derived account should no longer own it"
			);
			let authorized_by_alice = parachain::System::events().iter().any(|r| {
				matches!(
					&r.event,
					parachain::RuntimeEvent::ContentRights(
						pallet_content_rights::Event::CrossChainOwnershipTransferred {
							authorizer, ..
						}
					) if *authorizer == alice_on_a
				)
			});
			assert!(authorized_by_alice, "transfer should record Alice's derived account as authorizer");
		});
	}

	/// Test 8 (P1.1): a different signed user on ParaB cannot transfer
	/// Alice's ownership. Bob's message executes under Bob's own derived
	/// account (his fee is withdrawn), so the rejection comes from the
	/// Finding B check in the pallet, not from the XCM barrier.
	#[test]
	fn xcm_signed_user_cannot_transfer_others_ownership() {
		MockNet::reset();

		let content_id = register_content_on_para_a();
		let alice_on_a = derived_account_on_para_a(200, &ALICE);
		let bob_on_a = derived_account_on_para_a(200, &BOB);
		assert_ne!(alice_on_a, bob_on_a, "different users derive different accounts");
		fund_on_para_a(&alice_on_a, 200_000);
		fund_on_para_a(&bob_on_a, 100_000);

		// Alice owns the content through her derived account.
		signed_send_from_para_b(
			ALICE,
			parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_purchase_ownership {
					content_id,
					beneficiary: alice_on_a.clone(),
				},
			),
		);

		// Bob, also on ParaB, tries to move Alice's ownership to himself.
		signed_send_from_para_b(
			BOB,
			parachain::RuntimeCall::ContentRights(
				pallet_content_rights::Call::xcm_transfer_ownership {
					content_id,
					from: alice_on_a.clone(),
					to: bob_on_a.clone(),
				},
			),
		);

		ParaA::execute_with(|| {
			assert!(
				pallet_content_rights::Ownership::<parachain::Runtime>::get(content_id, &alice_on_a)
					.is_some(),
				"Alice should still own the content"
			);
			assert!(
				pallet_content_rights::Ownership::<parachain::Runtime>::get(content_id, &bob_on_a)
					.is_none(),
				"Bob should not own the content"
			);
			let any_transfer = parachain::System::events().iter().any(|r| {
				matches!(
					&r.event,
					parachain::RuntimeEvent::ContentRights(
						pallet_content_rights::Event::CrossChainOwnershipTransferred { .. }
					)
				)
			});
			assert!(!any_transfer, "no cross-chain transfer should have happened");

			// The message passed the barrier and ran under Bob's derived account:
			// its 50_000 fee was withdrawn from that account (no refund instruction).
			assert_eq!(
				pallet_balances::Pallet::<parachain::Runtime>::free_balance(&bob_on_a),
				50_000,
				"Bob's message should have executed under his derived account"
			);

			// The call Bob's Transact dispatched, made directly with the same
			// origin, fails with the Finding B error.
			frame_support::assert_noop!(
				pallet_content_rights::Pallet::<parachain::Runtime>::xcm_transfer_ownership(
					parachain::RuntimeOrigin::signed(bob_on_a.clone()),
					content_id,
					alice_on_a.clone(),
					bob_on_a.clone(),
				),
				pallet_content_rights::Error::<parachain::Runtime>::Unauthorized
			);
		});
	}
}

// --- pallet-rights-client: complete message, outcome report, compensation ---

#[cfg(test)]
mod client_tests {
	use super::*;
	use frame_support::{assert_noop, assert_ok};
	use pallet_rights_client::RightsRequest;
	use xcm_simulator::TestExt;

	const USER: AccountId32 = AccountId32::new([0xC1; 32]);
	const OPERATOR: AccountId32 = AccountId32::new([0xEE; 32]);
	const ESCROW: u128 = 1_000;
	const FEE: u128 = 50_000;
	const SOVEREIGN_FUNDS: u128 = 1_000_000_000;

	fn balance_on_b(who: &AccountId32) -> u128 {
		ParaB::execute_with(|| pallet_balances::Pallet::<parachain::Runtime>::free_balance(who))
	}

	fn balance_on_a(who: &AccountId32) -> u128 {
		ParaA::execute_with(|| pallet_balances::Pallet::<parachain::Runtime>::free_balance(who))
	}

	/// Fund USER on ParaB, ParaB's sovereign account on ParaA, and send `request`
	/// through pallet-rights-client. Returns the query ID.
	fn send_request(request: RightsRequest) -> u64 {
		fund_sovereign_on_para_a(200, SOVEREIGN_FUNDS);
		ParaB::execute_with(|| {
			assert_ok!(pallet_balances::Pallet::<parachain::Runtime>::force_set_balance(
				parachain::RuntimeOrigin::root(),
				USER,
				1_000_000,
			));
			assert_ok!(parachain::RightsClient::request(
				parachain::RuntimeOrigin::signed(USER),
				request,
				ESCROW,
			));
			let query_id = pallet_rights_client::Pending::<parachain::Runtime>::iter_keys()
				.next()
				.expect("request is pending until the report arrives");
			query_id
		})
	}

	fn no_trapped_assets_on_a() -> bool {
		ParaA::execute_with(|| {
			!parachain::System::events().iter().any(|r| {
				matches!(
					r.event,
					parachain::RuntimeEvent::XcmPallet(pallet_xcm::Event::AssetsTrapped { .. })
				)
			})
		})
	}

	/// Success: CCRMS issues the right to the user's own key, refunds unused
	/// fees to ParaB's sovereign account, and reports success; ParaB releases the
	/// escrow to the operator.
	#[test]
	fn client_request_success_reports_and_releases_escrow() {
		MockNet::reset();
		let content_id = register_content_on_para_a();
		let query_id = send_request(RightsRequest::Subscribe { content_id });

		ParaA::execute_with(|| {
			assert!(pallet_content_rights::Subscriptions::<parachain::Runtime>::get(
				content_id, &USER
			)
			.is_some());
		});
		// Price 1,000 paid; of the 50,000 fee only the weight actually used is kept.
		let sovereign = sovereign_account_of(200);
		let spent = SOVEREIGN_FUNDS - balance_on_a(&sovereign);
		assert!(spent >= 1_000 && spent < 1_000 + FEE, "surplus fee refunded; spent {spent}");
		assert!(no_trapped_assets_on_a());

		ParaB::execute_with(|| {
			assert!(pallet_rights_client::Pending::<parachain::Runtime>::get(query_id).is_none());
			assert!(parachain::System::events().iter().any(|r| matches!(
				&r.event,
				parachain::RuntimeEvent::RightsClient(
					pallet_rights_client::Event::OutcomeReported { success: true, .. }
				)
			)));
		});
		assert_eq!(balance_on_b(&OPERATOR), ESCROW);
		assert_eq!(balance_on_b(&USER), 1_000_000 - ESCROW);
	}

	/// Failure: the dispatched call fails on CCRMS (unknown content), CCRMS
	/// reports the error, and ParaB refunds the escrow to the user. Unused fees
	/// still return to the sovereign account rather than the asset trap.
	#[test]
	fn client_request_failure_refunds_user() {
		MockNet::reset();
		let query_id = send_request(RightsRequest::Subscribe { content_id: 999 });

		let sovereign = sovereign_account_of(200);
		let spent = SOVEREIGN_FUNDS - balance_on_a(&sovereign);
		assert!(spent < FEE, "only execution was paid; spent {spent}");
		assert!(no_trapped_assets_on_a());

		ParaB::execute_with(|| {
			assert!(pallet_rights_client::Pending::<parachain::Runtime>::get(query_id).is_none());
			assert!(parachain::System::events().iter().any(|r| matches!(
				&r.event,
				parachain::RuntimeEvent::RightsClient(
					pallet_rights_client::Event::OutcomeReported { success: false, .. }
				)
			)));
		});
		assert_eq!(balance_on_b(&USER), 1_000_000);
		assert_eq!(balance_on_b(&OPERATOR), 0);
	}

	/// The other request kinds reach the matching CCRMS extrinsic.
	#[test]
	fn client_views_and_ownership_requests() {
		MockNet::reset();
		let content_id = register_content_on_para_a();
		send_request(RightsRequest::PurchaseViews { content_id, num_views: 3 });
		send_request(RightsRequest::PurchaseOwnership { content_id });
		ParaA::execute_with(|| {
			let pack =
				pallet_content_rights::ViewPacks::<parachain::Runtime>::get(content_id, &USER)
					.unwrap();
			assert_eq!(pack.views_remaining, 3);
			assert!(pallet_content_rights::Ownership::<parachain::Runtime>::contains_key(
				content_id, &USER
			));
		});
		assert_eq!(balance_on_b(&OPERATOR), 2 * ESCROW);
	}

	/// Contrast: the three-instruction message used in the latency benchmark
	/// (no RefundSurplus/DepositAsset) leaves the unused fee in the asset trap.
	#[test]
	fn three_instruction_message_traps_unused_fee() {
		MockNet::reset();
		let content_id = register_content_on_para_a();
		fund_sovereign_on_para_a(200, SOVEREIGN_FUNDS);
		let call = parachain::RuntimeCall::ContentRights(
			pallet_content_rights::Call::xcm_subscribe { content_id, beneficiary: USER },
		);
		ParaB::execute_with(|| {
			assert_ok!(parachain::XcmPallet::send(
				parachain::RuntimeOrigin::root(),
				Box::new(xcm::VersionedLocation::from(Location::new(1, [Parachain(100)]))),
				Box::new(xcm::VersionedXcm::from(Xcm::<()>(vec![
					WithdrawAsset((Parent, FEE).into()),
					BuyExecution { fees: (Parent, FEE).into(), weight_limit: Unlimited },
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: codec::Encode::encode(&call).into(),
						fallback_max_weight: None,
					},
				]))),
			));
		});
		let spent = SOVEREIGN_FUNDS - balance_on_a(&sovereign_account_of(200));
		assert_eq!(spent, 1_000 + FEE, "the whole fee leaves the sovereign account");
		assert!(!no_trapped_assets_on_a(), "the unused fee is trapped");
	}

	/// Only a pallet-xcm response from the CCRMS chain can settle a request.
	#[test]
	fn client_outcome_requires_response_origin() {
		MockNet::reset();
		ParaB::execute_with(|| {
			assert_noop!(
				parachain::RightsClient::on_outcome(
					parachain::RuntimeOrigin::signed(USER),
					0,
					Response::DispatchResult(MaybeErrorCode::Success),
				),
				sp_runtime::DispatchError::BadOrigin
			);
			// A response origin from a chain other than CCRMS is rejected.
			let other: parachain::RuntimeOrigin =
				pallet_xcm::Origin::Response(Location::new(1, [Parachain(300)])).into();
			assert_noop!(
				parachain::RightsClient::on_outcome(
					other,
					0,
					Response::DispatchResult(MaybeErrorCode::Success),
				),
				pallet_rights_client::Error::<parachain::Runtime>::WrongResponder
			);
		});
	}

}

/// Ethereum full path: Ether that Snowbridge delivers to AssetHub is forwarded
/// to ParaA and pays for rights operations there.
#[cfg(test)]
mod ether_tests {
	use super::*;
	use codec::Encode;
	use frame_support::{assert_ok, weights::Weight};
	use xcm_simulator::TestExt;

	const ONE_ETHER: u128 = 1_000_000_000_000_000_000;
	const ETH_USER: AccountId32 = AccountId32::new([0xE7; 32]);
	const ETH_KEY: [u8; 20] = [0x42; 20];

	fn ether(amount: u128) -> Asset {
		(parachain::EtherLocation::get(), amount).into()
	}

	fn ether_balance_on_a(who: &AccountId32) -> u128 {
		ParaA::execute_with(|| {
			parachain::ForeignAssets::balance(parachain::EtherLocation::get(), who.clone())
		})
	}

	/// Sends `message` from AssetHub (para 1000) to ParaA, as AssetHub forwards
	/// Ether that Snowbridge delivered from Ethereum.
	fn send_from_asset_hub(message: Xcm<()>) {
		AssetHub::execute_with(|| {
			assert_ok!(parachain::XcmPallet::send_xcm(Here, (Parent, Parachain(100)), message));
		});
	}

	/// Snowbridge V1 `sendToken` to a parachain other than AssetHub ends with
	/// AssetHub sending this reserve-transfer message. ParaA must trust AssetHub
	/// as the reserve for Ethereum assets, buy execution with Ether, and credit
	/// the beneficiary in ForeignAssets.
	#[test]
	fn ether_reserve_transfer_from_asset_hub_is_credited() {
		MockNet::reset();
		send_from_asset_hub(Xcm(vec![
			ReserveAssetDeposited(ether(ONE_ETHER).into()),
			ClearOrigin,
			BuyExecution { fees: ether(ONE_ETHER / 1_000), weight_limit: Unlimited },
			DepositAsset { assets: Wild(AllCounted(1)), beneficiary: ETH_USER.into() },
		]));
		let credited = ether_balance_on_a(&ETH_USER);
		assert!(credited > ONE_ETHER - ONE_ETHER / 1_000, "Ether credited, less the execution fee");
		assert!(credited < ONE_ETHER, "the execution fee was paid in Ether");
	}

	/// The message AssetHub sends for a Snowbridge V1 `sendToken` whose destination
	/// is ParaA (`DepositReserveAsset` in snowbridge-inbound-queue-primitives v1):
	/// the relay token for ParaA's execution fee travels with the Ether.
	#[test]
	fn snowbridge_v1_forwarded_message_is_accepted() {
		MockNet::reset();
		let fee: Asset = (Parent, 50_000u128).into();
		send_from_asset_hub(Xcm(vec![
			ReserveAssetDeposited(vec![fee.clone(), ether(ONE_ETHER)].into()),
			ClearOrigin,
			BuyExecution { fees: fee, weight_limit: Unlimited },
			DepositAsset { assets: Wild(AllCounted(2)), beneficiary: ETH_USER.into() },
			SetTopic([7u8; 32]),
		]));
		assert_eq!(ether_balance_on_a(&ETH_USER), ONE_ETHER);
		ParaA::execute_with(|| {
			assert!(parachain::Balances::free_balance(&ETH_USER) > 0, "unspent fee deposited");
		});
	}

	/// Ether from another chain is not accepted as reserve-backed: only
	/// AssetHub is trusted as the reserve.
	#[test]
	fn ether_from_other_chain_is_rejected() {
		MockNet::reset();
		ParaB::execute_with(|| {
			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					ReserveAssetDeposited(ether(ONE_ETHER).into()),
					ClearOrigin,
					BuyExecution { fees: ether(ONE_ETHER / 1_000), weight_limit: Unlimited },
					DepositAsset { assets: Wild(AllCounted(1)), beneficiary: ETH_USER.into() },
				]),
			));
		});
		assert_eq!(ether_balance_on_a(&ETH_USER), 0);
	}

	/// A user holding bridged Ether on ParaA, and no native token, swaps Ether
	/// for the native token at the fixed test rate and buys a view pack.
	#[test]
	fn bridged_ether_pays_for_view_pack() {
		MockNet::reset();
		let content_id = register_content_on_para_a();
		send_from_asset_hub(Xcm(vec![
			ReserveAssetDeposited(ether(ONE_ETHER).into()),
			ClearOrigin,
			BuyExecution { fees: ether(ONE_ETHER / 1_000), weight_limit: Unlimited },
			DepositAsset { assets: Wild(AllCounted(1)), beneficiary: ETH_USER.into() },
		]));
		let ether_before = ether_balance_on_a(&ETH_USER);

		ParaA::execute_with(|| {
			assert_eq!(parachain::Balances::free_balance(&ETH_USER), 0);
			let pot_native_before = parachain::Balances::free_balance(&parachain::ExchangePot::get());
			// 5 views at ppv_price 100, plus 1 for the existential deposit.
			let native_needed = 5 * 100 + 1;
			let (num, den) = parachain::EtherToNativeRate::get();
			let ether_needed = (native_needed * den).div_ceil(num);
			let program: Xcm<parachain::RuntimeCall> = Xcm(vec![
				WithdrawAsset(ether(2 * ether_needed).into()),
				ExchangeAsset {
					give: Wild(AllCounted(1)),
					want: (Parent, native_needed).into(),
					maximal: false,
				},
				DepositAsset { assets: Wild(AllCounted(2)), beneficiary: ETH_USER.into() },
			]);
			assert_ok!(parachain::XcmPallet::execute(
				parachain::RuntimeOrigin::signed(ETH_USER),
				Box::new(xcm::VersionedXcm::from(program)),
				Weight::from_parts(10_000_000_000, 1_000_000),
			));
			assert_eq!(parachain::Balances::free_balance(&ETH_USER), native_needed);
			assert_eq!(
				parachain::Balances::free_balance(&parachain::ExchangePot::get()),
				pot_native_before - native_needed
			);
			assert_eq!(
				parachain::ForeignAssets::balance(parachain::EtherLocation::get(), ETH_USER),
				ether_before - ether_needed,
				"only the Ether needed was spent; the rest came back"
			);
			assert_eq!(
				parachain::ForeignAssets::balance(
					parachain::EtherLocation::get(),
					parachain::ExchangePot::get()
				),
				ether_needed
			);

			assert_ok!(pallet_content_rights::Pallet::<parachain::Runtime>::purchase_views(
				parachain::RuntimeOrigin::signed(ETH_USER),
				content_id,
				5,
			));
			let pack = pallet_content_rights::ViewPacks::<parachain::Runtime>::get(content_id, &ETH_USER)
				.expect("view pack bought with bridged Ether");
			assert_eq!(pack.views_remaining, 5);
		});
	}

	/// The exchange fails, and nothing moves, when the Ether given does not
	/// buy the amount of native token wanted.
	#[test]
	fn exchange_with_too_little_ether_fails() {
		MockNet::reset();
		send_from_asset_hub(Xcm(vec![
			ReserveAssetDeposited(ether(ONE_ETHER).into()),
			ClearOrigin,
			BuyExecution { fees: ether(ONE_ETHER / 1_000), weight_limit: Unlimited },
			DepositAsset { assets: Wild(AllCounted(1)), beneficiary: ETH_USER.into() },
		]));
		let ether_before = ether_balance_on_a(&ETH_USER);
		ParaA::execute_with(|| {
			let pot_before = parachain::Balances::free_balance(&parachain::ExchangePot::get());
			let program: Xcm<parachain::RuntimeCall> = Xcm(vec![
				WithdrawAsset(ether(1_000_000).into()), // buys one native unit
				ExchangeAsset { give: Wild(AllCounted(1)), want: (Parent, 500u128).into(), maximal: false },
				DepositAsset { assets: Wild(AllCounted(2)), beneficiary: ETH_USER.into() },
			]);
			assert!(parachain::XcmPallet::execute(
				parachain::RuntimeOrigin::signed(ETH_USER),
				Box::new(xcm::VersionedXcm::from(program)),
				Weight::from_parts(10_000_000_000, 1_000_000),
			)
			.is_err());
			assert_eq!(parachain::Balances::free_balance(&ETH_USER), 0);
			assert_eq!(parachain::Balances::free_balance(&parachain::ExchangePot::get()), pot_before);
			assert_eq!(
				parachain::ForeignAssets::balance(parachain::EtherLocation::get(), ETH_USER),
				ether_before
			);
		});
	}

	/// The whole path in one message, in the form a Snowbridge V2 transfer
	/// takes once AssetHub forwards it: Ether arrives from AssetHub, the origin
	/// becomes the Ethereum user (UniversalOrigin + DescendOrigin, allowed by
	/// UniversalAliases), the Ether is exchanged, and the rights operation is
	/// dispatched as that user's derived account
	/// (ExternalConsensusLocationsConverterFor).
	#[test]
	fn ethereum_user_buys_views_in_one_message() {
		MockNet::reset();
		let content_id = register_content_on_para_a();
		let eth_user_location = Location::new(
			2,
			[
				GlobalConsensus(parachain::EthereumNetwork::get()),
				AccountKey20 { network: None, key: ETH_KEY },
			],
		);
		let derived = ParaA::execute_with(|| {
			use xcm_executor::traits::ConvertLocation;
			parachain::LocationToAccountId::convert_location(&eth_user_location)
				.expect("an Ethereum account converts to a local account")
		});
		let call = parachain::RuntimeCall::ContentRights(pallet_content_rights::Call::purchase_views {
			content_id,
			num_views: 3,
		});
		send_from_asset_hub(Xcm(vec![
			ReserveAssetDeposited(ether(ONE_ETHER).into()),
			BuyExecution { fees: ether(ONE_ETHER / 1_000), weight_limit: Unlimited },
			UniversalOrigin(GlobalConsensus(parachain::EthereumNetwork::get())),
			DescendOrigin([AccountKey20 { network: None, key: ETH_KEY }].into()),
			ExchangeAsset { give: Wild(AllCounted(1)), want: (Parent, 301u128).into(), maximal: false },
			DepositAsset { assets: Wild(AllCounted(2)), beneficiary: eth_user_location.clone() },
			Transact {
				origin_kind: OriginKind::SovereignAccount,
				call: call.encode().into(),
				fallback_max_weight: None,
			},
		]));
		ParaA::execute_with(|| {
			let pack = pallet_content_rights::ViewPacks::<parachain::Runtime>::get(content_id, &derived)
				.expect("the Ethereum user's derived account holds the view pack");
			assert_eq!(pack.views_remaining, 3);
			assert!(
				parachain::ForeignAssets::balance(parachain::EtherLocation::get(), derived.clone()) > 0,
				"unspent Ether is credited to the Ethereum user's derived account"
			);
		});
	}

	/// Without the UniversalAliases entry, a sibling other than AssetHub
	/// cannot claim to speak for Ethereum.
	#[test]
	fn only_asset_hub_may_alias_ethereum() {
		MockNet::reset();
		let content_id = register_content_on_para_a();
		let eth_user_location = Location::new(
			2,
			[
				GlobalConsensus(parachain::EthereumNetwork::get()),
				AccountKey20 { network: None, key: ETH_KEY },
			],
		);
		let derived = ParaA::execute_with(|| {
			use xcm_executor::traits::ConvertLocation;
			parachain::LocationToAccountId::convert_location(&eth_user_location).unwrap()
		});
		fund_on_para_a(&derived, 1_000_000);
		let call = parachain::RuntimeCall::ContentRights(pallet_content_rights::Call::purchase_views {
			content_id,
			num_views: 3,
		});
		fund_sovereign_on_para_a(200, 1_000_000);
		ParaB::execute_with(|| {
			assert_ok!(parachain::XcmPallet::send_xcm(
				Here,
				(Parent, Parachain(100)),
				Xcm(vec![
					WithdrawAsset((Parent, 50_000u128).into()),
					BuyExecution { fees: (Parent, 50_000u128).into(), weight_limit: Unlimited },
					UniversalOrigin(GlobalConsensus(parachain::EthereumNetwork::get())),
					DescendOrigin([AccountKey20 { network: None, key: ETH_KEY }].into()),
					Transact {
						origin_kind: OriginKind::SovereignAccount,
						call: call.encode().into(),
						fallback_max_weight: None,
					},
				]),
			));
		});
		ParaA::execute_with(|| {
			assert!(
				pallet_content_rights::ViewPacks::<parachain::Runtime>::get(content_id, &derived).is_none(),
				"ParaB is not trusted to alias Ethereum"
			);
		});
	}
}
