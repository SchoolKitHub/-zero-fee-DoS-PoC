/// PoC: Zero-Fee BuyItem DoS
///
/// BUG: execute_buy_item() in marketplace/src/execute.rs always adds a BankMsg::Send
/// for the marketplace fee, even when the fee is zero (fee_bps = 0). CosmWasm rejects
/// BankMsg::Send with zero-amount coins, causing ALL direct purchases (BuyItem and
/// FinalizeFor) to fail when the marketplace is configured with fee_bps = 0.
///
/// The inconsistency is proven by the fact that execute_approve_sale() in the same file
/// correctly handles zero fees with an `if !marketplace_fee_amount.is_zero()` guard,
/// but execute_buy_item() does not have this guard.
///
/// Similarly, execute_accept_offer() and execute_accept_collection_offer() also
/// correctly handle zero fees.
///
/// IMPACT: Smart contract unable to operate (Medium severity per Immunefi rules).
/// Any marketplace deployed with fee_bps = 0 (a valid configuration since validation
/// only checks fee_bps <= 10_000) cannot process direct purchases. The BuyItem and
/// FinalizeFor entry points are completely broken.

use crate::tests::test_helpers::*;
use cosmwasm_std::coin;
use cw721_base::msg::ExecuteMsg as Cw721ExecuteMsg;
use cw_multi_test::{BankSudo, Executor, SudoMsg};
use serde_json::json;
use xion_nft_marketplace::msg::{ExecuteMsg, InstantiateMsg};

/// Helper: Create a marketplace with fee_bps = 0
fn setup_zero_fee_marketplace(app: &mut cw_multi_test::App, manager: &cosmwasm_std::Addr) -> cosmwasm_std::Addr {
    let marketplace_code_id = app.store_code(marketplace_contract());

    let config_json = json!({
        "manager": manager.to_string(),
        "fee_recipient": manager.to_string(),
        "sale_approvals": false,
        "fee_bps": 0,          // <-- Zero fee: valid config, but breaks BuyItem
        "listing_denom": "uxion"
    });

    let instantiate_msg = InstantiateMsg {
        config: serde_json::from_value(config_json).unwrap(),
    };

    app.instantiate_contract(
        marketplace_code_id,
        manager.clone(),
        &instantiate_msg,
        &[],
        "test-marketplace-zero-fee",
        None,
    )
    .unwrap()
}

/// TEST 1: BuyItem fails when fee_bps = 0
///
/// This demonstrates that the marketplace cannot process direct purchases
/// when configured with zero fees. The transaction reverts because
/// execute_buy_item() unconditionally adds a BankMsg::Send for the
/// marketplace fee (0 amount), which CosmWasm rejects.
#[test]
fn test_buy_item_fails_with_zero_fee_bps() {
    let mut app = setup_app();
    let minter = app.api().addr_make("minter");
    let seller = app.api().addr_make("seller");
    let buyer = app.api().addr_make("buyer");
    let manager = app.api().addr_make("manager");

    let asset_contract = setup_asset_contract(&mut app, &minter);
    let marketplace_contract = setup_zero_fee_marketplace(&mut app, &manager);

    // Mint NFT to seller
    mint_nft(&mut app, &asset_contract, &minter, &seller, "token1");

    // Seller approves marketplace
    let approve_msg = Cw721ExecuteMsg::Approve {
        spender: marketplace_contract.to_string(),
        token_id: "token1".to_string(),
        expires: None,
    };
    app.execute_contract(seller.clone(), asset_contract.clone(), &approve_msg, &[])
        .unwrap();

    // Create listing - this succeeds
    let price = coin(100, "uxion");
    let list_msg = ExecuteMsg::ListItem {
        collection: asset_contract.to_string(),
        price: price.clone(),
        token_id: "token1".to_string(),
        reserved_for: None,
    };
    let result = app.execute_contract(seller.clone(), marketplace_contract.clone(), &list_msg, &[]);
    assert!(result.is_ok(), "Listing should succeed even with fee_bps=0");

    // Extract listing ID
    let events = result.unwrap().events;
    let listing_id = extract_listing_id_from_events(&events);

    // Fund the buyer
    app.sudo(SudoMsg::Bank(BankSudo::Mint {
        to_address: buyer.to_string(),
        amount: vec![coin(10000, "uxion")],
    }))
    .unwrap();

    // BuyItem - THIS SHOULD WORK but FAILS due to zero-amount BankMsg::Send
    let buy_msg = ExecuteMsg::BuyItem {
        listing_id: listing_id.clone(),
        price: price.clone(),
    };

    let result = app.execute_contract(
        buyer.clone(),
        marketplace_contract.clone(),
        &buy_msg,
        std::slice::from_ref(&price),
    );

    // The buy FAILS because execute_buy_item unconditionally adds:
    //   BankMsg::Send { amount: vec![Coin { denom: "uxion", amount: Uint128(0) }] }
    // CosmWasm rejects sending zero coins.
    assert!(
        result.is_err(),
        "BUG CONFIRMED: BuyItem fails with fee_bps=0 due to zero-amount BankMsg::Send"
    );

    let err = result.unwrap_err();
    let err_str = err.root_cause().to_string();
    println!("Error when buying with fee_bps=0: {}", err_str);

    // Verify the error is specifically about invalid coins (zero amount)
    assert!(
        err_str.contains("invalid coins") || err_str.contains("0uxion") || err_str.contains("empty"),
        "Error should be about zero/invalid coins, got: {}",
        err_str
    );
}

/// TEST 2: Same listing works with non-zero fee_bps (control test)
///
/// This proves BuyItem works correctly when fee_bps > 0,
/// confirming the bug is specifically in the zero-fee path.
#[test]
fn test_buy_item_works_with_nonzero_fee_bps() {
    let mut app = setup_app();
    let minter = app.api().addr_make("minter");
    let seller = app.api().addr_make("seller");
    let buyer = app.api().addr_make("buyer");
    let manager = app.api().addr_make("manager");

    let asset_contract = setup_asset_contract(&mut app, &minter);
    // Use the standard marketplace with fee_bps=250
    let marketplace_contract = setup_marketplace_contract(&mut app, &manager);

    mint_nft(&mut app, &asset_contract, &minter, &seller, "token1");

    let approve_msg = Cw721ExecuteMsg::Approve {
        spender: marketplace_contract.to_string(),
        token_id: "token1".to_string(),
        expires: None,
    };
    app.execute_contract(seller.clone(), asset_contract.clone(), &approve_msg, &[])
        .unwrap();

    let price = coin(100, "uxion");
    let list_msg = ExecuteMsg::ListItem {
        collection: asset_contract.to_string(),
        price: price.clone(),
        token_id: "token1".to_string(),
        reserved_for: None,
    };
    let result = app.execute_contract(seller.clone(), marketplace_contract.clone(), &list_msg, &[]);
    assert!(result.is_ok());

    let events = result.unwrap().events;
    let listing_id = extract_listing_id_from_events(&events);

    app.sudo(SudoMsg::Bank(BankSudo::Mint {
        to_address: buyer.to_string(),
        amount: vec![coin(10000, "uxion")],
    }))
    .unwrap();

    let buy_msg = ExecuteMsg::BuyItem {
        listing_id: listing_id.clone(),
        price: price.clone(),
    };

    let result = app.execute_contract(
        buyer.clone(),
        marketplace_contract.clone(),
        &buy_msg,
        std::slice::from_ref(&price),
    );

    assert!(
        result.is_ok(),
        "CONTROL: BuyItem works fine with fee_bps=250"
    );
}

/// TEST 3: FinalizeFor also fails with fee_bps = 0
///
/// FinalizeFor uses the same execute_buy_item() codepath, so it's equally affected.
#[test]
fn test_finalize_for_fails_with_zero_fee_bps() {
    let mut app = setup_app();
    let minter = app.api().addr_make("minter");
    let seller = app.api().addr_make("seller");
    let buyer = app.api().addr_make("buyer");
    let recipient = app.api().addr_make("recipient");
    let manager = app.api().addr_make("manager");

    let asset_contract = setup_asset_contract(&mut app, &minter);
    let marketplace_contract = setup_zero_fee_marketplace(&mut app, &manager);

    mint_nft(&mut app, &asset_contract, &minter, &seller, "token1");

    let approve_msg = Cw721ExecuteMsg::Approve {
        spender: marketplace_contract.to_string(),
        token_id: "token1".to_string(),
        expires: None,
    };
    app.execute_contract(seller.clone(), asset_contract.clone(), &approve_msg, &[])
        .unwrap();

    let price = coin(100, "uxion");
    let list_msg = ExecuteMsg::ListItem {
        collection: asset_contract.to_string(),
        price: price.clone(),
        token_id: "token1".to_string(),
        reserved_for: None,
    };
    let result = app.execute_contract(seller.clone(), marketplace_contract.clone(), &list_msg, &[]);
    assert!(result.is_ok());

    let events = result.unwrap().events;
    let listing_id = extract_listing_id_from_events(&events);

    app.sudo(SudoMsg::Bank(BankSudo::Mint {
        to_address: buyer.to_string(),
        amount: vec![coin(10000, "uxion")],
    }))
    .unwrap();

    // FinalizeFor - same codepath as BuyItem
    let finalize_msg = ExecuteMsg::FinalizeFor {
        listing_id: listing_id.clone(),
        price: price.clone(),
        recipient: recipient.to_string(),
    };

    let result = app.execute_contract(
        buyer.clone(),
        marketplace_contract.clone(),
        &finalize_msg,
        std::slice::from_ref(&price),
    );

    assert!(
        result.is_err(),
        "BUG CONFIRMED: FinalizeFor also fails with fee_bps=0"
    );
}

/// TEST 4: execute_approve_sale correctly handles zero fees (inconsistency proof)
///
/// When sale_approvals is enabled, the same marketplace with fee_bps=0 can
/// successfully process sales through ApproveSale because that codepath
/// has the `if !marketplace_fee_amount.is_zero()` guard.
///
/// This proves the inconsistency between execute_buy_item and execute_approve_sale.
#[test]
fn test_approve_sale_works_with_zero_fee_bps() {
    let mut app = setup_app();
    let minter = app.api().addr_make("minter");
    let seller = app.api().addr_make("seller");
    let buyer = app.api().addr_make("buyer");
    let manager = app.api().addr_make("manager");

    let asset_contract = setup_asset_contract(&mut app, &minter);

    // Create marketplace with fee_bps=0 AND sale_approvals=true
    let marketplace_code_id = app.store_code(marketplace_contract());
    let config_json = json!({
        "manager": manager.to_string(),
        "fee_recipient": manager.to_string(),
        "sale_approvals": true,   // Enable approval flow
        "fee_bps": 0,             // Zero fee
        "listing_denom": "uxion"
    });
    let instantiate_msg = InstantiateMsg {
        config: serde_json::from_value(config_json).unwrap(),
    };
    let marketplace_contract = app
        .instantiate_contract(
            marketplace_code_id,
            manager.clone(),
            &instantiate_msg,
            &[],
            "test-marketplace-zero-fee-approval",
            None,
        )
        .unwrap();

    mint_nft(&mut app, &asset_contract, &minter, &seller, "token1");

    let approve_msg = Cw721ExecuteMsg::Approve {
        spender: marketplace_contract.to_string(),
        token_id: "token1".to_string(),
        expires: None,
    };
    app.execute_contract(seller.clone(), asset_contract.clone(), &approve_msg, &[])
        .unwrap();

    // Create listing
    let price = coin(100, "uxion");
    let list_msg = ExecuteMsg::ListItem {
        collection: asset_contract.to_string(),
        price: price.clone(),
        token_id: "token1".to_string(),
        reserved_for: None,
    };
    let result = app.execute_contract(seller.clone(), marketplace_contract.clone(), &list_msg, &[]);
    assert!(result.is_ok());

    let events = result.unwrap().events;
    let listing_id = extract_listing_id_from_events(&events);

    // Fund the buyer
    app.sudo(SudoMsg::Bank(BankSudo::Mint {
        to_address: buyer.to_string(),
        amount: vec![coin(10000, "uxion")],
    }))
    .unwrap();

    // BuyItem creates a pending sale (because sale_approvals=true)
    let buy_msg = ExecuteMsg::BuyItem {
        listing_id: listing_id.clone(),
        price: price.clone(),
    };
    let result = app.execute_contract(
        buyer.clone(),
        marketplace_contract.clone(),
        &buy_msg,
        std::slice::from_ref(&price),
    );
    assert!(result.is_ok(), "BuyItem with sale_approvals creates pending sale (no fee BankMsg yet)");

    // Extract pending sale ID
    let events = result.unwrap().events;
    let pending_sale_event = events
        .iter()
        .find(|e| e.ty == "wasm-xion-nft-marketplace/pending-sale-created")
        .expect("pending sale event should be emitted");
    let pending_sale_id = pending_sale_event
        .attributes
        .iter()
        .find(|a| a.key == "id")
        .expect("id attribute should exist")
        .value
        .clone();

    // ApproveSale - this SHOULD SUCCEED because it has the is_zero() guard
    let approve_sale_msg = ExecuteMsg::ApproveSale {
        id: pending_sale_id,
    };
    let result = app.execute_contract(
        manager.clone(),
        marketplace_contract.clone(),
        &approve_sale_msg,
        &[],
    );

    assert!(
        result.is_ok(),
        "INCONSISTENCY PROVEN: ApproveSale works with fee_bps=0, but BuyItem does not. \
         ApproveSale has `if !marketplace_fee_amount.is_zero()` guard; BuyItem lacks it."
    );
}
