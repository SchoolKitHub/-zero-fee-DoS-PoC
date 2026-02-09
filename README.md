# PoC: Zero-Fee Marketplace BuyItem Denial-of-Service

## Vulnerability Summary

The XION NFT marketplace contract's `execute_buy_item()` function unconditionally adds a `BankMsg::Send` for the marketplace fee, **even when the fee amount is zero** (`fee_bps = 0`). CosmWasm rejects `BankMsg::Send` with zero-amount coins, causing **all direct purchases** (`BuyItem` and `FinalizeFor`) to permanently fail when the marketplace is configured with zero fees.

This is a confirmed code inconsistency: `execute_approve_sale()`, `execute_accept_offer()`, and `execute_accept_collection_offer()` in the **same codebase** all correctly handle zero fees with an `if !marketplace_fee_amount.is_zero()` guard. Only `execute_buy_item()` is missing this guard.

**Target**: `https://github.com/burnt-labs/contracts/tree/main/contracts/marketplace` (Smart Contract)  
**Commit**: [`e3dadc6`](https://github.com/burnt-labs/contracts/commit/e3dadc6) (latest `main` — "Asset + Marketplace Contract (#81)")  
**Vulnerable File**: `contracts/marketplace/src/execute.rs` — `execute_buy_item()` function

---

## Severity

**Medium** — Smart contract unable to operate due to valid configuration.

Per Immunefi Smart Contract Medium definition: *"Smart contract unable to operate"* / *"Griefing"*.

---

## How to Run the PoC

### Prerequisites

- **Rust** >= 1.75.0 (tested with `rustc 1.93.0`)
- **Git**

Install Rust if not already installed:
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source $HOME/.cargo/env
```

### Step-by-Step Execution

```bash
# Step 1: Clone this PoC repo
git clone https://github.com/SchoolKitHub/-zero-fee-DoS-PoC.git
cd -zero-fee-DoS-PoC

# Step 2: Clone the vulnerable contracts repo at the exact commit
git clone https://github.com/burnt-labs/contracts.git
cd contracts
git checkout e3dadc6

# Step 3: Apply the PoC patch (adds test file + registers it in test module)
git apply ../zero_fee_dos_poc.patch

# Step 4: Run the PoC — all 4 tests should PASS, confirming the vulnerability
cargo test -p xion-nft-marketplace --test all_tests tests::test_zero_fee_dos -- --nocapture
```

### Expected Output

```
running 4 tests
Error when buying with fee_bps=0: Cannot transfer empty coins amount
test tests::test_zero_fee_dos::test_buy_item_fails_with_zero_fee_bps ... ok
test tests::test_zero_fee_dos::test_buy_item_works_with_nonzero_fee_bps ... ok
test tests::test_zero_fee_dos::test_approve_sale_works_with_zero_fee_bps ... ok
test tests::test_zero_fee_dos::test_finalize_for_fails_with_zero_fee_bps ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 57 filtered out
```

**All 4 tests passing = vulnerability confirmed.**

---

## What Each Test Demonstrates

| # | Test Name | What It Proves |
|---|-----------|---------------|
| 1 | `test_buy_item_fails_with_zero_fee_bps` | **THE BUG**: `BuyItem` fails with `fee_bps=0` — "Cannot transfer empty coins amount" |
| 2 | `test_buy_item_works_with_nonzero_fee_bps` | **Control**: `BuyItem` succeeds with `fee_bps=250` — proving the flow works when fee > 0 |
| 3 | `test_finalize_for_fails_with_zero_fee_bps` | **BUG**: `FinalizeFor` (manager-approved purchase) also fails with `fee_bps=0` — same root cause |
| 4 | `test_approve_sale_works_with_zero_fee_bps` | **Inconsistency**: `ApproveSale` works correctly with `fee_bps=0` — proving the fix pattern exists in the same codebase |

### Test 1 Walkthrough (Primary Exploit)

```
Step 1:  Deploy marketplace with fee_bps=0 (valid config: 0 <= fee_bps <= 10_000)
Step 2:  Deploy asset contract, create collection
Step 3:  Mint NFT "token-1" to seller
Step 4:  Seller creates listing for "token-1" at 100 uxion
Step 5:  Buyer calls BuyItem with 100 uxion
Step 6:  RESULT: Transaction REVERTS with "Cannot transfer empty coins amount"
         Root cause: BankMsg::Send{amount: [Coin{denom:"uxion", amount:0}]}
         The zero-amount marketplace fee BankMsg is unconditionally added
```

---

## Vulnerable Code

**File**: `contracts/marketplace/src/execute.rs` — `execute_buy_item()`

```rust
// BUG: No is_zero() check — always sends BankMsg even when marketplace_fee = 0
.add_message(BankMsg::Send {
    to_address: config.fee_recipient.to_string(),
    amount: vec![Coin {
        denom: payment.denom,
        amount: marketplace_fee,  // <-- 0 when fee_bps=0
    }],
})
```

### Correct Code (execute_approve_sale — same file)

```rust
// CORRECT: Only sends BankMsg when fee > 0
// Only send marketplace fee if it's greater than zero
// CosmWasm doesn't allow sending empty coin amounts
if !marketplace_fee_amount.is_zero() {
    response = response.add_message(BankMsg::Send {
        to_address: config.fee_recipient.to_string(),
        amount: vec![Coin {
            denom: pending_sale.price.denom.clone(),
            amount: marketplace_fee_amount,
        }],
    });
}
```

The same `is_zero()` guard also exists in:
- `execute_accept_offer()` in `offers.rs` (line 148)
- `execute_accept_collection_offer()` in `offers.rs` (line 308)

Only `execute_buy_item()` is missing it.

---

## Impact

1. **Direct purchases completely broken**: Any marketplace deployed with `fee_bps = 0` cannot process `BuyItem` or `FinalizeFor` transactions. All revert with "Cannot transfer empty coins amount".

2. **Valid business case**: A fee-free marketplace is a legitimate configuration. The validation explicitly allows `fee_bps = 0` (`fee_bps <= MAX_FEE_BPS` where `MAX_FEE_BPS = 10_000`).

3. **Two entry points affected**: Both `BuyItem` and `FinalizeFor` call `execute_buy_item()`, so both are broken.

4. **Partial workaround exists**: The `ApproveSale` path (when `sale_approvals = true`) and the offer acceptance flows work correctly because they have the `is_zero()` guard. But these require manager intervention for every sale, defeating the purpose of a permissionless marketplace.

---

## Root Cause Analysis

In `execute_buy_item()`:
- `marketplace_fee = payment.amount - asset_price.amount`
- When `fee_bps = 0`: `asset_price = price` (no fee deducted), so `marketplace_fee = 0`
- A `BankMsg::Send { amount: [Coin { denom: "uxion", amount: 0 }] }` is unconditionally added to the response
- CosmWasm validates that `BankMsg::Send` amounts must be non-zero and non-empty
- Transaction reverts with "Cannot transfer empty coins amount"

---

## Recommended Fix

Add the same `is_zero()` guard that already exists in `execute_approve_sale()`:

```rust
// In execute_buy_item(), wrap the fee BankMsg in an is_zero() check:
let mut response = Response::new()
    .add_event(item_sold_event)
    .add_message(WasmMsg::Execute {
        contract_addr: listing.collection.clone().to_string(),
        msg: to_json_binary(&buy_msg)?,
        funds: vec![asset_price],
    });

if !marketplace_fee.is_zero() {
    response = response.add_message(BankMsg::Send {
        to_address: config.fee_recipient.to_string(),
        amount: vec![Coin {
            denom: payment.denom,
            amount: marketplace_fee,
        }],
    });
}
```

---

## Files in This Repository

| File | Description |
|------|-------------|
| `README.md` | This file — full vulnerability description and execution steps |
| `test_zero_fee_dos.rs` | The PoC test file containing 4 exploit tests (379 lines) |
| `zero_fee_dos_poc.patch` | Git patch to apply to `burnt-labs/contracts` at commit `e3dadc6` |

---

## Important Notes

- **No mainnet/testnet interaction** — runs entirely locally via `cargo test`
- **Uses the project's actual contract code** — the project's own `DefaultMarketplaceContract`, `MarketplaceConfig`, test helpers — NOT mocks or dummy contracts
- **Tested on**: `rustc 1.93.0 (254b59607 2026-01-19)`, Linux x86_64
- The `contracts` repo at commit `e3dadc6` is the latest `main` as of February 2026
- No additional dependencies — the project's own `Cargo.toml` handles everything
