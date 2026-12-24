# Checking and cash payments

Use [`vickimod_sdk::payments::Checkout`](../crates/vickimod-sdk/src/payments.rs) on Windows
to test purchases, rewards and full refunds in a disposable profile. Keep one
ledger per plugin from Core startup until shutdown. All amounts are whole game
dollars. The ledger never approves an order or switches to a different account.
Live requests require a [validation Core](sdk-readiness.md#build-and-runtime-gates).
Profile flags, confirmation steps, timeouts and limits still apply. See
[Workshop](../examples/vickimod-workshop/) for a purchase tied to a saved site.

## Purchase

Resolve `Checkout::resolve()` once after Core loads. Keep that instance in the
plugin's game-thread state. A missing service or unavailable account disables
the corresponding action. This example prepares a $5 purchase from checking.

```rust
use vickimod_sdk::{buckme, payments::{Checkout, Method, OrderId, Status}};

fn prepare_purchase(ledger: &mut Checkout, actor: u32, key: u64) -> Option<OrderId> {
    let request = buckme::Request::new(
        key, actor, -5, buckme::VICKIMOD_PROPERTIES, "Rental", buckme::ICON_GARAGE,
    )?;
    ledger.purchase(Method::Checking, request)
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

For character cash, use `Method::Cash`. A purchase requires a negative
delta. Use `ledger.reward(method, request)` for a positive delta.
`ledger.pending_ticket(order)` identifies a pending confirmation. After a
match, `ledger.receipt(order)` returns the operation and transaction proof,
including the original purchase ID for refunds. Reading this history
never consumes a settlement. Only `take_settlement` gates delivery.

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

## Managed Playground checkout

The [Playground booth](../plugins/vickimod-playground/src/permit.rs) exercises
both payment methods in a single validation run. Each protagonist can own a
curb permit for $1 from personal cash and a garage permit for $1 from shared
checking. Each permit grants a parking marker where it was purchased. Neither
changes vehicles, property ownership or the legacy wallet.

Enable `VICKIMOD_PLAYGROUND_PERMIT=1` in the copied, automated Playground profile
alongside synchronized saves, content tests and the existing native cash and
BuckMe test gates. Keep the one checking debit allowance for the garage.
The separate example plugin below is unnecessary for this procedure.

For direct MCP review, stand still with menus closed and use `reviewcash`
or `reviewbank` instead of placing a world offer. A `review` receipt from
the command means only that the next F11 will select the payment page.
Open F11 within 60 seconds without walking away. Wait for the $1 debit
preview. Press Enter once within eight seconds to approve, or close F11
to cancel the preview. Do not repeat a pending request. Use
`permitcancel` before opening F11 to withdraw the review.

For a world checkout in a managed Windows Playground session, use the
matching VIcki and VIckiMOD Core builds. Keep F11 closed throughout.

1. Stand still outdoors on foot with menus closed. Use `permitcash` or
   `permitbank` to place an offer 1.5 metres ahead. If you already own
   both permits, use `permitentry` to review a one-time $1 BuckMe entry fee.
   The entry test uses the same checking debit allowance and grants no
   permanent marker. MCP can place an offer or withdraw it with `permitcancel`.
   An unused offer expires after 60 seconds.
2. Keep the marker on screen. Tap and release **Loot** at the review prompt.
   Both configured keyboard bindings work. The controller shortcuts are
   **Y** on Xbox and **Triangle** on PlayStation. Wait for **Confirm $1**
   with the intended payment method and purpose. Tap Loot again to approve.
   To decline the preview use **Backspace**, **B** or **Circle**. If Loot
   uses Backspace, that key only activates Loot. Walk away to leave the
   interaction before confirmation. A hold cannot confirm a new prompt.
3. Check `diagnostics.permit` for `delivered` and the receipt. A permit
   changes the holder list. The entry fee leaves that list unchanged.
   A cash receipt includes a native transaction and matching wallet
   change. Checking also requires a matching native report. A pending
   request must finish in Core. Do not retry a locked purchase.
4. For a permit, use the displayed context control near the marker to check
   ownership. The nearest permit within 20 metres is shown to its owner.
   If both locations are in interaction range, one prompt covers both.
5. Save in game and reload that slot. Check `holders` in Lucia, Jason order,
   then switch characters and check the marker again. A save taken during
   payment records a lock for that permit. Restoring it never replays the
   order. Old saves without permits still load.

### Choosing nearby actions

Use [`world::select_station`](../crates/vickimod-sdk/src/world.rs) with enabled
pairs of station and priority for the same action. An expired or distant
station cannot win. Higher priorities win first, followed by shorter
distance and lower channel number. Call `interact_with` on the winner.
Submit other markers with input disabled or clear their channels.

Core's managed Loot path yields to external plugins watching Loot and
prioritizes permit reviews over nearby collection points. It requires
a projected DX12 prompt and a fresh physical input edge. Scripted MCP
gestures cannot activate the prompt. A successful draw submission cannot
prove the player saw the text. Changing character or save, leaving
interaction range or opening F11 cancels an unsubmitted review. If the
host has no physical input support, use `reviewcash` or `reviewbank` and
the F11 workflow above.

The [booth tests](../plugins/vickimod-playground/src/permit/tests.rs) exercise
the SDK ledger with synthetic account and payment services. Verify the
prompt, player input, balance change and restoration separately in game.

## Standalone developer example

The [parking permit example](../examples/payment-permit/src/lib.rs) sells a
personal marker for **$1 from shared checking**. Each protagonist can hold
one permit. It has no access to property records and never stores a vehicle
or changes ownership. The example has its own Cargo workspace and is excluded
from standard plugin builds and packages.

From the VIckiMOD repository, run the following commands on Windows.

```powershell
cargo test --locked --manifest-path examples/payment-permit/Cargo.toml
cargo build --locked --manifest-path examples/payment-permit/Cargo.toml
```

The [offline tests](../examples/payment-permit/src/tests.rs) inject synthetic
Core tables into the real SDK checkout and pass saved components through
the SDK's synchronous encoder and decoder. No live session is needed.

For a separate manual validation run, close the game and use only the copied
7d Playground profile. Put the built `examples/payment-permit/target/debug/vickimod_permit.dll`
in its validation mods folder as `vickimod_permit.asi`. Set
`VICKIMOD_PAYMENT_PERMIT_TEST=1` for that launch alone. The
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
