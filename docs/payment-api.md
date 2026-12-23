# Checking and cash payments

Use [`six_sdk::payments::Checkout`](../crates/six-sdk/src/payments.rs) on Windows
to test purchases, rewards and full refunds in a disposable profile. Keep one
ledger per plugin from Core startup until shutdown. All amounts are whole game
dollars. The ledger never approves an order or switches to a different account.
Core's existing validation flags, confirmation steps, timeouts and limits apply.

## Purchase

Resolve `Checkout::resolve()` once after Core loads. Keep that instance in the
plugin's game-thread state. A missing service or unavailable account disables
the corresponding action. This example prepares a $5 purchase from checking.

```rust
use six_sdk::{buckme, payments::{Checkout, Method, OrderId, Status}};

fn prepare_purchase(ledger: &mut Checkout, actor: u32, key: u64) -> Option<OrderId> {
    let request = buckme::Request::new(
        key, actor, -5, buckme::SIX_PROPERTIES, "Rental", buckme::ICON_GARAGE,
    )?;
    ledger.prepare(Method::Checking, request)
}

fn ready_for_delivery(ledger: &mut Checkout, order: OrderId) -> bool {
    ledger.poll(order) == Some(Status::Matched)
        && ledger.take_settlement(order).is_some()
}
```

1. Choose a unique **nonzero** key for the logical action under your
   [registered label](merchant-validation.md). Keep this key across repeated
   button presses. The same key with different contents or a different method
   is rejected. The ledger retains up to 256 orders without eviction.
2. Show the offer. Call `ledger.cancel(order)` to drop a local preview or
   `ledger.submit(order)` to queue Core's confirmation. Submitting the same
   order again returns its current state. No second request is sent.
3. Poll on later ticks while pending. A missing receipt can mean contention.
   Continue reading the same ticket. After submission only Core can confirm a
   cancellation. Treat unresolved orders as potentially paid.
4. When delivery is possible, call `ready_for_delivery` and apply the purchase
   in that same tick only if it returns true. A settlement can be consumed
   once. The caller owns the item or property change and its persistence.
   Prepare any fallible work before consuming the settlement.

For character cash, use `Method::Cash`. For a reward, pass a positive delta.
Core checks the actor and a fresh one-use wallet quote for cash. The SDK
requires an observed wallet change and a native transaction. Checking also
requires Core's matched submission and report for that order. A standalone
balance change, a shop name or a recent debit cannot settle an order.

## Cancellation, refunds and reloads

If the purchase matched but the goods cannot be delivered, leave the
settlement unclaimed. Call `ledger.refund(order, refund_key)` with a fresh
key and submit the returned order through the same confirmation flow. The
refund reserves the original purchase, preserves its account, actor and
merchant, and credits exactly the purchase amount. An unavailable quote,
account limit or exhausted validation budget can prevent a refund.

Check `ledger.status(order)` for `Status::Refunded(refund_id)` after polling
the refund. The credit must have its own verified transaction. A confirmed
cancellation or rejection releases the reservation. An uncertain credit locks
both orders. Never automatically retry an uncertain payment or issue another
credit. A refund cannot deliver goods or reverse an already claimed order.

Call `ledger.invalidate()` **before processing a replacement world or loaded
save**, including a reload of the same slot. Keep the ledger alive to retain
used keys. It stores no files and cannot recover interrupted orders across a
process restart. Persist gameplay outcomes through the mod save service.
Do not replay orders from disk. The ledger cannot make a game transaction and
an arbitrary plugin effect atomic.

Use `ledger.proof(order)` for diagnostics. It can return a historical receipt
after invalidation. The phone can still display Unknown. For supported test
amounts and native confirmation details see [native economy](native-economy.md).

## Playable developer example

The [parking permit example](../examples/payment-permit/src/lib.rs) sells a
personal marker for **$1 from shared checking**. Each protagonist can hold
one permit. It has no access to property records and never stores a vehicle
or changes ownership. The example has its own Cargo workspace and is excluded
from standard plugin builds and packages.

From the Six Mods repository, run the following commands on Windows.

```powershell
cargo test --locked --manifest-path examples/payment-permit/Cargo.toml
cargo build --locked --manifest-path examples/payment-permit/Cargo.toml
```

The [offline tests](../examples/payment-permit/src/tests.rs) inject synthetic
Core tables into the real SDK checkout and pass saved components through
the SDK's synchronous encoder and decoder. No live session is needed.

For a separate manual validation run, close the game and use only the copied
7d Playground profile. Put the built `examples/payment-permit/target/debug/six_permit.dll`
in its validation mods folder as `six_permit.asi`. Set
`SIX_PAYMENT_PERMIT_TEST=1` for that launch alone. The
[host adapter](../examples/payment-permit/src/host.rs) checks the dedicated
executable, session, data and mod directories as well as synchronized saves.
The regular installation cannot activate the example. Keep the BuckMe
validation switch enabled and start with an unused debit allowance.

1. In outdoor free roam on foot, face a clear spot two metres ahead.
   Open **F11 → Mods → Parking** and press Enter to request a permit.
2. Open **Money → BuckMe** within 30 seconds. Check the signed amount and
   merchant. Leave the preview to cancel or press Enter to spend $1.
3. After confirmation, close F11. Approach the marker and use **Check permit**
   to receive a native notification. The marker appears within 60 metres for
   its owner. The Parking tab shows distance.
4. A normal game save captures the permit. Restoring an earlier slot restores
   that slot's state. A snapshot taken while a request is pending records
   `Unresolved` for that character. Loading it cannot issue a debit, grant a
   permit or submit a replacement order. Keep that slot for diagnostics and
   use an earlier clean test save to continue.

The in-game procedure is a validation plan. Offline tests cannot prove that
the native marker renders or the checking app displays the merchant name.
