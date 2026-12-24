# Native economy validation

On Windows with game build 1.0.2.1, set `VICKIMOD_ECONOMY_TRACE=1` to enable
the **Economy** and **Evidence** tabs in F11 and the VIckiMOD Core trace. This switch alone
enables observation only. Leave it unset for ordinary play.

Cash and checking writes below require a [validation Core](sdk-readiness.md#build-and-runtime-gates)
and a copied profile. In player builds the account observations can still
resolve independently of the cash and checking request tables.

## Economy SDK

Use [vickimod_sdk::economy::Economy](../crates/vickimod-sdk/src/economy.rs) in
Windows plugins after VIckiMOD Core loads. The Core v7 table and the existing
account, loot and cash v1 layouts stay unchanged. The optional payments
v1 extension supplies single-debit observations. Older plugins can keep
resolving the original exports separately.

```rust
#[cfg(windows)]
fn inspect() -> Option<()> {
    let api = vickimod_sdk::economy::Economy::resolve()?;
    let view = api.snapshot()?;
    if view.accounts.chequing.balance >= 0 {
        println!("Shared BuckMe {}", view.accounts.chequing.balance);
    }
    if let Some(bag) = view.bag {
        println!("Bag {:08X}, table total {:?}", bag.inventory, api.reference_total(&bag));
        for stack in bag.contents().unwrap_or_default() {
            let item = api.item(stack.item);
            let name = item.as_ref().and_then(|i| i.name()).unwrap_or("Unknown");
            println!("{:08X} {} x{}", stack.item, name, stack.count);
        }
    }
    Some(())
}
```

Resolve once and refresh the view when the UI updates. An unavailable
account or a transition across the read returns `None`. Missing loot or
cash extensions leave account reads usable. The view excludes observations
for a different actor. The reads are independent and can span game ticks.
Never use a view or a repeated settlement as a payment receipt.

| Player action | SDK access | Limits |
|---|---|---|
| Inspect money | `snapshot()?.accounts` | Negative fields are unknown. Cash belongs to the current actor. |
| Identify loot | `item(id)`, `reference_total(&bag)` | Unknown prices, invalid stacks or overflow return no total. |
| Carry or sell | `snapshot()?.bag`, `.settlement` | Validation observations only. A repeated read can show the same settlement. |
| Adjust cash | `cash_quote()`, `request_cash(quote, delta)`, `poll_cash(ticket)` | Restricted validation profile, fresh quote, explicit confirmation and the [cash rules](#optional-cash-api-for-vickimod-plugins) below. |
| Request a checking payment | `buckme::requests` | The player confirms in Core. The [opt-in agent](playground.md#managed-validation) has a separate request table. |
| Collect one item at a marker | `loot_spawn::trial` | Playground only. Requires one visibly held bag and separate input. |
| Place a site or try a temporary pickup | [World loot](world-loot.md) | The native visual requires independent confirmation. |
| Spawn a filled native bag or send a phone transfer request | Unavailable | Requires additional native verification. |

## BuckMe payment investigation

Use `Economy::last_debit()` or the optional
[payments v1 export](../crates/vickimod-sdk/src/payments.rs) during validation.
One observed purchase can subtract funds from two internal stacks. The
extension returns positive parts in report order and a single transaction
ID. `Debit::amount()` verifies that they sum to the observed decrease.
The helper checks the current actor and balance. Never pay out, deliver
an item or retry a charge based on this evidence.

```rust
#[cfg(windows)]
fn inspect_payment(api: &vickimod_sdk::economy::Economy) -> Option<()> {
    let d = api.last_debit()?;
    if d.method == vickimod_sdk::payments::CHEQUING {
        println!("BuckMe {} deducted {} in {} parts", d.transaction, d.amount()?, d.stacks);
    }
    Some(())
}
```

The debit is unavailable if several monetary reports share a sample,
a currency location is unfamiliar, an account disagrees, or the actor
or save context changes. A later sample can repeat the same ID.
`last_settlement` remains a separate account observation and may combine
multiple purchases. It can also represent an NPC sale.

| Observed transaction on 1.0.2.1 | Evidence |
|---|---|
| Tyrone, Weed | Ten items staged 6,000, then one transfer raised chequing from 489,814 to 495,814. |
| Zenon's Pawn Shop | A sniper cost 1,850. Prestige Firearms used the same item ID `CF5303F3`, source 7 and reason. Those fields cannot identify the shop. |
| Vehicle repair | A separate wallet debit of 220 had reason `598EF90A`. Chequing stayed at 493,964. |
| Motorcycle registration | The Balsero registration debited 10,150 and 350 in one transaction with reason `0881C14E`. Chequing ended at 483,464. BuckMe displayed **Unknown**. |

The phone recorded the $1 and $5 credits and debits as **Unknown**.
VIckiMOD Delivery credited $5 and VIckiMOD Garage debited $5. Both had matching
native reports, and checking returned to its starting balance. The phone
provides the amount notification. VIckiMOD keeps receipt metadata for SDK
consumers and the inspector without showing a duplicate popup.
The reason `0881C14E` also appeared in a named vehicle sale. A reason alone
cannot establish the merchant. No verified phone target registry has been
identified. Avoid repurposing a real merchant or replacing the generic label.

## Checking and phone history

The optional [BuckMe extension](../crates/vickimod-sdk/src/buckme.rs) exposes
`Economy::last_posting()` and `Economy::bank_trial()`. Use `Posting::delta()`
for the signed net movement. Keep the actor, transaction and companion ID
when comparing reports. A repeated snapshot can refer to the same event.
`shop_hint()` uses recent shop context and can be stale. Only the phone UI
confirms the displayed name. `Plan::preview` checks the projected balance
against the current chapter capacity without creating a transaction.

| In-game observation | How to interpret the reports |
|---|---|
| Vice Auto Customs upgrades | Nine charges totalled 29,180. Similar amounts alone cannot identify a shop. |
| Pay 'n' Spray vehicle sale | A 5,250 credit and a 25 fee matched one 5,225 phone entry. Require both reports and the net checking change. |
| Mixed bag sold to Yasmani | Separate credits of 5,400, 1,500 and 2,490 settled 9,390. The settlement total can span several phone entries. |

### Local one-dollar trial

Only a disposable [Playground](playground.md) session with the cash validation
conditions below and `VICKIMOD_BUCKME_UNIT_TEST=1` can enable the **BuckMe** tab.
Enable the extra flag only for the child game process. The native 1.0.2.1
inventory calls and planners are fingerprinted. PengVIn and VISE provided
reference points for examining the credit path. The debit uses the title's
removal descriptor and the existing checking item. Both paths ask the title
for an explicit checking slot and repeat the query on confirmation.
The native planners can list several storage paths for one dollar. Core
ignores rows with zero quantity and requires exactly one remaining row
with one unit in a known checking slot. A debit also requires an existing
item. Extra allocations, unknown destinations or an invalid list stop
the trial. In that case the log records the returned slot IDs and amounts
for the inline list. The F11 tab distinguishes routing failures from
an account limit or insufficient funds.

In stable free roam, use **Right** for +1 or **Left** for -1. Check the
preview and press **Enter** separately within eight seconds. Back cancels.
An actor, world, balance or tab change invalidates the preview. Each direction
allows one submission per process. No automatic retries or compensating
transactions run. Check the phone after each attempt before continuing.
The generic reasons may produce a missing or unnamed entry. Stop on a
mismatch. A game save can retain changes in the validation profile.

`native_bank_test` logs each transition. Status 0 means unavailable, 1 blocked,
2 preview, 3 pending, 4 matched native report and balances, 5 uncertain and
locked, 6 cancelled and 7 queued. The submit observer must see the exact returned ID.
The inventory report can carry that same ID or, for a one-change trial,
the first child ID. The observed +1 credit returned `00140000`, reported
`00140100` and showed **Unknown +$1** in the phone. For that form Core also
checks the actor, transaction type, direction and currency tags. Both
forms require a single signed checking row and unchanged side balances.
The trace retains both IDs. A duplicate, lost event or save transition
while confirmation is pending locks further submissions. An already
matched trial survives a subsequent autosave in the F11 inspector.
### Requesting a checking payment

The [type registry](../crates/vickimod-sdk/src/buckme/types.rs) supplies the name
and icon metadata for VIckiMOD receipts. The phone chooses its own presentation. Core
accepts up to 32 immutable, namespaced records per process. Re-registering an
identical record returns the same label. Zero indicates a conflict, invalid
fields or a full registry. The label identifies a display type, never a caller.
Choose a built-in default, storefront, payment or garage glyph.

```rust
use vickimod_sdk::buckme::*;

fn delivery(key: u64, actor: u32) -> Option<u64> {
    let kind = TransactionType::new("vickimod_playground.delivery", "VIckiMOD Delivery", ICON_PAYMENT)?;
    let label = (transaction_types()?.register)(kind);
    let request = Request::new(key, actor, 5, label, "Delivery payment", ICON_PAYMENT)?;
    let token = (requests()?.request)(request);
    (token != 0).then_some(token)
}
```

Use a distinct nonzero key for each logical payment under a label. The same
key and payload yield the original token even after cancellation. Changed
payloads are rejected. Positive whole dollars credit checking and negative
amounts debit it. The [request table](../crates/vickimod-sdk/src/buckme/service.rs)
accepts $1 and, with `VICKIMOD_BUCKME_PRESETS=1` in the validation child, $5 and $25.
It shares the one-submission limit per direction with the manual shortcuts.
Core validates the current actor, account capacity, world and native route.

Poll `(api.poll)(token)` on later ticks. A zero receipt token means unavailable.
Only the player can approve this API's requests in **BuckMe**. Allow 30 seconds to reach the tab
and eight seconds for a fresh confirmation after the preview. Wait for
`MATCHED` before granting anything. Treat `UNCERTAIN` as potentially spent
and stop. Never use a different key to retry an ambiguous request. Receipts
are session-local. Savings tests and native phone transfer requests are unavailable.

The managed Playground profile can expose `buckme::playground`. The agent
can request a test payment and review only its own token. The token and
sequence must match the same preview over two consecutive Playground polls.
Changing focus, entering a menu, losing the account snapshot or changing
the target before dispatch cancels the trial. Use the regular request
table to read receipts. Both paths share the same payment limits.

### Adding or removing items

Enable `VICKIMOD_LOOT_UNIT_TEST=1` in the validation child. [Loot Lab](../plugins/vickimod-playground/src/collection.rs)
uses the [optional direct API](../crates/vickimod-sdk/src/loot_spawn/trial.rs).
Up and Down select an item. Left and Right cycle through +1, +2, +5, +10,
-1, -2, -5, -10 and the optional +1 station. Enter previews the destination.
Wait until both quantities appear, release Enter, then press it again within
eight seconds. Losing focus, changing tabs or switching saves cancels a direct
preview. Station mode uses the loot control after closing F11.

Equip one or two standard (`970D49AE`) or fillable bags (`0F8B3AA4`) in
outdoor free roam. The optional BagsV3 extension uses equipment slots A
(2A0DE6F6) and B (42ED18B0) under ADD53A2D. A dash means the slot is
absent or unavailable. Zero means a verified bag has none of that item.
The object model and object inventory handle are unnecessary.

On the Target row, use Left and Right to choose Auto, A or B. Auto accepts
one exact native allocation. Choosing A or B restricts the direct trial to
that slot. A different route appears under Game and sends nothing. The
station always uses Auto. To preview without submitting, press Enter
once on an item, read the Game slot and quantity, then use an arrow to
cancel. Removal must leave at least one unit in the routed stack.

Core binds the quote to the player, save, balances, equipment, parent
identities and stacks, then repeats the native plan before dispatch.
A matching submission and report must agree with the exact change to
that slot. Every other stack must remain unchanged. Stop on uncertainty.
The modes share a limit of one submission per direction. The MCP inventory
view includes equipment, item order, route, reason and retained add/remove
receipts under pickup. Counts in each receipt follow A, B order. Missing
observations use -1. Native identities remain private to Core.
See `native_loot_test` in Core logs and `pickup` in bridge inventory.
The game can save changes to the copied profile.

## Planning lootable props and filled bags

[VIckiMOD Interiors](../plugins/vickimod-interiors/src/gameplay.rs) uses authored
locations, a looted-slot mask and its own counters. Generated loot anchors
have `prop_hash = 0`. Reuse a position with `Plan::at_interior` and choose
an explicit catalog item. A model, a loot configuration and an inventory
item are separate identities. A cash value cannot select a model or count.

The [loot plan helper](../crates/vickimod-sdk/src/loot_spawn.rs) validates input
only. No plan submits a native call. A mod can describe one prop, an empty
bag or a bag with exact contents. It can also copy a confirmed manifest
with `Plan::from_bag` without copying the original entity or inventory ID.
Use `preview` to check the catalog and `matches_bag` for a contents comparison.
`loot_spawn::observe()` returns recent evidence. Core correlates a configuration
and accepted registration only on the same entity within two seconds.
The resulting scalar evidence cannot recreate an object. Ownership, pickup,
inventory attachment and failed-spawn cleanup still require verification.

```rust
use vickimod_sdk::{loot::{Stack, WEED}, loot_spawn::Plan, math::Vec3};
fn prepare(api: &vickimod_sdk::economy::Economy, at: Vec3)
    -> Result<Plan, vickimod_sdk::loot_spawn::Error> {
    let plan = Plan::filled(at, &[
        Stack { item: WEED, count: 10 },
        Stack { item: 0x961EDE90, count: 2 },
    ])?;
    plan.check_catalog(|id| api.item(id))?;
    Ok(plan)
}
```

Counts must be positive and fit a signed 32-bit quantity after merging
identical IDs. The helper accepts up to 20 input rows so a snapshot can
represent the result. Actual game capacity is unknown. Catalog checks
accept jewelry, marked bills and narcotics. A future executor needs to
verify a fresh world entity, its own inventory, exact contents, native
pickup behavior and cleanup on failure before enabling respawns. Do not
mark a slot collected or credit the legacy bag from a prepared plan.

## Manual wallet tests

Use the [save validation setup](save-validation.md) with disposable copies
of game saves. Keep an independent backup. A native cash change can persist
in a game save, including an autosave. Core does not create a wallet sidecar,
run tests at startup, reverse a transaction automatically or expose money
operations without manual confirmation. Property trades and synthetic payouts stay disabled.

Cash controls require all of the following when the bridge starts.

- Set `VICKIMOD_ECONOMY_CASH_TEST=1` in addition to the trace switch.
- Use `VICKI_EXPERIMENTAL_SAVE_EVENTS=1`, `VICKI_MOD_SAVES=1` and
  `VICKIMOD_CORE_SAVE_PROFILE=7d`.
- The validation folder must be named `validation-7d` alongside the runtime
  directory. Both `VICKI_VALIDATION_DATA_DIR` and `LARP_DATA_DIR` must resolve
  to its `data` folder. Both corresponding `MODS_DIR` variables and the
  loaded `vickimod_core.dll` must resolve to its `mods` folder. No redirected
  directories. Check the launcher's Play plan before starting.

1. In free roam, compare **Cash** with the character's HUD. Use F11 and
   select **Money → Economy**. Wait a second for a fresh
   sample. Stop if the actor, cash or save is wrong or the tab says locked.
2. Use **Up/Down** to choose 1, 5, 25 or 100 units. Start with 5 for the
   save test. Tap **Right** to arm a credit. Wait for the prompt. Only if
   the HUD agrees, tap **Enter** separately within eight seconds. Backspace
   or closing F11 cancels. Check the HUD again and wait for the observed
   change. A native request ID alone does not establish success.
3. Use **Left** and then **Enter** for a separate debit of the same amount. Check
   both characters and compare the bank figures before and after. To test
   persistence, make a new manual save after the credit, reload it, then
   debit. Never overwrite the baseline.
4. For BuckMe use an ordinary in-game purchase or transfer and note its
   amount and transaction entry. The two protagonists share BuckMe. The
   cash inspector only changes the wallet. A quantity change cannot
   establish that the app posted a transaction.
5. If available, carry a bag for a few seconds, hand it off and note the
   contents and value displayed by the game. Compare with an ordinary object.

Changing tab, closing the inspector, losing focus, opening settings, a
changed actor, slot, save revision, balance or limit, or a gap in sampling
cancels an arm. A rejected request, inconsistent result or eight-second
timeout disables further requests for that run. Stop and keep the logs if
anything looks wrong. Never retry an uncertain debit.

## Comparing BuckMe and carried items

On **Evidence**, press **Enter** to mark a baseline. Wait for the prompt
to change, close F11 and make one ordinary in-game transfer or sale.
Reopen Evidence, wait for a new sample and press **Enter** again. Use
**Up/Down** to page. A missing sample, change of save revision, inventory,
actor or slot, or a five-minute timeout resets the comparison.

Check both protagonists in **Economy**. The wallet is character-specific,
BuckMe chequing is shared and the savings path is `54A4FBDB`. Savings
ownership is still unverified. No savings withdrawal is needed. Compare
an ordinary BuckMe payment with the amount, recipient and description
visible in the app. A net debit can include several actions. A cancelled
payment may never reach the inventory system.

With the isolated validation settings above, Core also observes inventory
reports and transaction metadata on the supported build. These two observers
forward the original call once and copy bounded numeric fields on return.
They send no payment requests. The game can accept metadata and still
reject a transaction. Only the app can confirm what appeared in its history.
If signatures do not match, the log records that the observers were skipped.
The Evidence tab retains the six most recent entries in the current context.

For bags, mark a pickup and compare **Evidence** with the game's own loot
label and estimate. If a buyer is available, mark a separate sale and
note the proceeds. A hash may identify the container itself. The cash
field on a carried entity is local to that object and can be zero or
unavailable even when the bag has contents. Its relationship to resale
value is unknown. A handoff across characters ends a comparison. The
trace keeps separate samples for each character.

## Read-only account API

The optional [accounts interface](../crates/vickimod-sdk/src/accounts.rs)
exports `vickimod_core_accounts_v1` without changing the existing v7 tables.
A first read requests game-thread samples even with diagnostics off.
Poll on later ticks. Reads use cached data and do not enable cash testing,
inventory observers or F11. No game pointers are returned.

```rust
#[cfg(windows)]
fn chequing_balance() -> Option<i64> {
    let api = vickimod_sdk::accounts::resolve()?;
    let sample = (api.read)();
    (sample.inventory != 0 && sample.chequing.balance >= 0)
        .then_some(sample.chequing.balance)
}
```

- Zero inventory means waiting or unavailable. Ignore the actor in that
  case. Otherwise it is the numeric campaign `OwnerId`. The cache expires
  after two seconds and is invalidated on actor or save context changes.
- Each of `cash`, `chequing` and `savings` supplies a path, ownership
  (`CHARACTER`, `SHARED`, `UNVERIFIED`), balance, capacity and available
  space in whole units. Negative amounts mean unknown. Zero space means
  the observed limit has been reached. The game can impose further rules.
- Read limits from the current sample. Never assume the same chapter cap
  across saves. A balance observation cannot authorize a purchase.

## Loot and settlement API

On Windows, VIckiMOD Core reads a localized item table and a separate value table
from the installed 1.0.2.1 `data.rpf` on its watcher thread. Set
`LARP_GAME_DIR` or use the launcher's configured game directory. An explicit
`LARP_GAME_LANGUAGE` takes priority over the launcher setting. Auto and
unknown locales fall back to English. Missing or incompatible tables leave
the corresponding names or values unavailable. The catalog does not write
any files. In F11, **Loot** lists the catalog and **Evidence** shows live
observations. Use Up/Down to page.

Resolve [the SDK interface](../crates/vickimod-sdk/src/loot.rs) separately from
the existing Core v7 tables. Catalog access works independently of F11.
The live bag and payment observations are experimental. Use the isolated
validation configuration described above for inventory reports.

```rust
#[cfg(windows)]
fn carried_items() -> Option<Vec<(u32, i64)>> {
    let api = vickimod_sdk::loot::resolve()?;
    let bag = (api.carried)();
    Some(bag.contents()?.iter().map(|s| (s.item, s.count)).collect())
}
```

- `(api.at)(index)` enumerates 47 entries starting at zero. A zero ID
  means unavailable or end. Retry later if Core is still starting.
  `(api.lookup)(id)` returns a copy with the localized label, a broad VIckiMOD
  category and a reference value. Use IDs for identity. Different items
  can share a label. A negative reference means unknown.
- `(api.carried)()` requires one recognized bag and a confirmed actor.
  `TREE` represents observed children in the player's equipment slots.
  `PICKUP` represents item additions following a bag addition within two
  seconds. `OBJECT` comes from a complete carried inventory index.
  `COLLECTION` tracks the observed creation of a fillable bag and additions
  whose reported totals agree with previous counts. The sources are
  alternatives and are never added together. An observed new bag can have
  nonzero inventory and zero length. `contents()` alone returns `None` for
  both empty and unavailable. Inspect the inventory and source as well.
  A temporary change of held object hides cached counts until the same
  inventory returns. Moving to storage ends the link. Reacquiring an item
  needs a new pickup report or a readable inventory. An unavailable
  snapshot never establishes that a container is empty. Ambiguous carries,
  changes of context, dropped events and expired samples invalidate cached
  observations. No bag state is saved to disk.
- `bag.comparisons()` applies unit prices observed in one Yasmani sale to
  the three known jewelry IDs only. The other two quotes are available
  only for the exact combined lot below. Unknown comparisons return -1.
  The game controls current dealer access, pricing and actual payment.
- `(api.last_settlement)()` reports the last matched chequing change in
  the current observation context. Kind zero means unavailable. It can
  span multiple reports. Purchases require matching item additions,
  currency deductions and the corresponding net balance change. The
  transaction field is the first matching purchase ID or the sale's final
  transfer ID. Read it as diagnostic evidence only. Never grant an item,
  authorize a purchase, retry a payment or infer a history entry from it.
  No BuckMe mutation, merchant selection or transfer request is exposed.

### Sale reconciliation

Core tracks staged awards, native transfers and checking balances separately.
Bag subtotals, transfer counts and phone entries can all differ. In a
three-bag sale the bags contributed 2,700, 3,900 and 3,000. The first
payment crossed a checking stack boundary. Two transfers of 838 and 962
reported the same resulting balance in one poll. The next transfer added
7,800. The phone showed two Yasmani entries of 1,800 and 7,800.

The tracker accepts a shared balance only when the next transfer in the
same poll completes it on the second known stack. It checks transaction
IDs, staging deductions, stack continuity, wallet and savings, and the
checking balance after each poll. A partial payment stays pending until
staging empties. A missing or inconsistent report cannot authorize delivery.
The SDK returns one settlement for the batch. Use the phone to verify
merchant names and individual history entries.

### Jewelry validation on 1.0.2.1

| ID | English label | Table | Observed Yasmani unit payout | Bag 1 | Bag 2 |
|---|---|---:|---:|---:|---:|
| `8F07F1C7` | Imitation Jewelry | 50 | 50 | 11 | 10 |
| `961EDE90` | Jewelry | 90 | 90 | 44 | 25 |
| `C7E59BAC` | Jewelry | 700 | 1,050 | 1 | 0 |

The table totals were 5,210 and 2,750. The first bag's extra 350 came
from the single `C7E59BAC` item. The combined buyer quotes were 8,310
for Yasmani, 5,730 for Tyrone and 2,790 for Dunk's Trailer. Only the
Yasmani payout was observed. Five item credits and two container removals
preceded one 8,310 transfer from the temporary balance into chequing.
The app displayed one Yasmani credit. Earlier, a 3,650 store debit
used two currency stacks and appeared as one Prestige Firearms entry.
These observations do not establish how to create a named history entry.

## Optional cash API for VIckiMOD plugins

[The SDK](../crates/vickimod-sdk/src/cash.rs) resolves `vickimod_core_cash_v1`
separately so plugins using the original Core ABI need no rebuild.
This experimental service is available for requests only in the isolated
validation setup with the Economy tab active and a verified wallet.
Existing property transactions remain disabled. No SDK call directly runs
title code. The sampling thread rechecks the quote, waits for a separate
confirmation in the foreground and submits at most one native request.

```rust
#[cfg(windows)]
fn request_debit(actor: vickimod_sdk::state::OwnerId, cost: i64) -> Option<u64> {
    let api = vickimod_sdk::cash::resolve()?;
    let quote = (api.quote)();
    if cost <= 0 || quote.actor != actor as u32 { return None; }
    let delta = cost.checked_neg()?;
    quote.resulting_cash(delta)?;
    let ticket = (api.request)(quote.token, delta);
    (ticket != 0).then_some(ticket)
}
```

- A zero token means unavailable. A nonzero token belongs to one actor,
  inventory and sample. It expires at the next sample or after two seconds.
  Credits use positive deltas. The validation maximum is 100 units in
  either direction. The live cap and available funds impose smaller bounds.
- Poll `(api.poll)(ticket)` on later ticks. Keep one ticket per intent.
  `QUEUED` and `CONFIRMING` precede execution. `SUBMITTED` includes a native
  inventory ID for the transaction. Only `OBSERVED` indicates an exact
  measured change. It says nothing about BuckMe history or durable saves.
- `CANCELLED` ends a request before submission. `UNCERTAIN` locks further
  tests for the session. `UNKNOWN` includes expired history. The last 32
  completed SDK requests are retained in memory. Never automatically retry,
  grant a purchase on submission, or treat a missing receipt as failure.
  Ticket IDs are local to this process. Closing the game discards them.

## Tracing loot creation and payments

In the isolated validation profile, the existing two inventory observers
run first. Nineteen [script observers](../crates/vickimod-core/src/economy/events/routes.rs)
check hashes, offsets and entry fingerprints. Four [lower-level observers](../crates/vickimod-core/src/economy/events/paths.rs)
check collection metadata, submission, lootable registration and the
nested application of entity flags. A failed check skips its group and
leaves earlier groups usable. Normal play does not enable these groups.

| Investigation | What to compare |
|---|---|
| 7D.19, bag contents | The prefilled container (`970D49AE`) and fillable container (`0F8B3AA4`) share a world model. Follow one inventory ID. Check additions by item ID, including distinct jewelry variants and marked bills. |
| 7D.20, loot creation | Compare `CREATE_PICKUP`, entity loot configuration and registration with add-by-GUID and collection calls during ordinary looting. An entity can predate a pickup. No handler here creates a prop on a plugin's behalf. |
| 7D.21, BuckMe | Compare buy-award and sell-item return IDs to report IDs, accepted metadata, balance changes and actual named history entries. Earnings and sale statistics are supporting evidence only. |
| 7D.22, plugin reads | Use the [SDK](#economy-sdk) to read the same observations without opening F11. |
| 7D.23, temporary props | An equipped tree can show counts with an ID pending. No bag handle is published until confirmed. A held prop at pickup is a candidate model only. |
| 7D.24, deferred dealer research | For ten Weed (`BEFB879F`), observed quotes were Tyrone 6,000, Yasmani 3,000 and Dunk 1,500. Only Tyrone was paid out. No pricing API or extrapolation was added. |
| 7D.25, BuckMe | Follow collection metadata, submission and application through the report ID. Compare any shop entry argument with the app. Never infer the merchant from timing alone. |
| 7D.26, world loot | Compare object models, configuration, registration, nested flags and actual pickup reports. Registration alone can mark an existing entity. |
| 7D.27, SDK | Check the optional debit read and dry-run bag manifest. No write is attempted by either. |

Route records are buffered independently. Match by revision, age and
transaction ID where available. Log line order alone cannot establish a
relationship. Native game code can bypass script entry points entirely.
A missing call is inconclusive. The buy and sale calls accept different
typed requests. Only recognized numeric fields are logged. No title
addresses, object handles or request buffers are saved by these observers.

## Reading the log

See `vickimod/logs/vickimod_core.log` next to the loaded DLL. `native_economy`
records changed samples and a 30-second heartbeat. `utc_ms` is Unix time in
milliseconds. `native_cash_test` records arming, cancellation, requests and
observed results. A half-second sample interval can miss short transitions.

| Field | Interpretation |
|---|---|
| `slot`, `actor`, `inventory` | Running slot label, confirmed protagonist and current inventory ID. The label can survive deletion while that world stays live. |
| `cash`, `bank_primary`, `bank_secondary`, `savings`, `stash` | Held quantities. Cash, primary bank and savings are the three named accounts. Secondary bank and stash are diagnostic fields. |
| Corresponding `_cap` fields | Possible limits from the previous quantity probe. They are never summed or used as balances. |
| `cash_test` | Availability of the native route or a reason for blocking it. |
| `filled_slots`, `carried`, `model`, `object_inventory` | Filtered slot count and first carried entity. The count excludes some entity types. |
| `contents` | Object inventory ID and model, then raw item hashes, quantities and slots. The reader checks up to six attached entities when multiple slots are filled and bounds traversal at 64 entries per inventory. Partial results cannot establish emptiness. No inferred prices. |
| `player_index`, `object_index` | Bounded views of the item table, storage root and inventory roots. Player rows are limited to currency and stacks of at least 1,000 units. Root records may be containers. Tree and index views can overlap. Never sum the views. |
| `route` | Up to eight additional registered candidate paths, with held amounts and possible limits. A speculative name must match a registered key before a query runs. |
| `inventory_record` | Optional last cached game inventory event, gated by listener type and ownership. It can lag, coalesce events or be absent. It is not a bank statement. |
| `native_inventory_event` | Transaction ID, report fields and item rows, or metadata acceptance and tags. Compare the first two tags across events. The report reason is separate. The combined field follows the game's listener and can differ from chequing. All 20 possible rows per report and 64 pending events. Look for `dropped`. |
| `inventory_submission`, `collection_metadata` | Transaction ID and scalar tags. Collection slots can be reused. |
| `transaction_path` | A script or submission result and nonempty report share a transaction ID, revision and epoch within two seconds. Missing calls, buffer loss or late reports can leave paths unmatched. |
| `origin`, `attributes`, `shop_arg` | Unverified numeric observations. No known statement-name mapping. |
| `debit_match` | A single confirmed balance decrease with the raw reason and stack amounts. |
| `loot_registration`, `loot_prop_candidate`, `bag_manifest` | Nested flags, possible world-model correlation and dry-run contents check. `paths_dropped` means observations were lost. |
| `route`, `returned_tx`, `accepted`, `request_fields` | Script call, signed result or acceptance flag if applicable, and selected numeric fields from a recognized request. `routes_dropped` indicates missing observations. |
| `bag_move`, `bag_detached`, `bag_link_reset` | Container movement, lost visibility or invalidated event state. |
| `bag_snapshot`, `loot_change` | Observed linked contents or individual item changes. |
| `shop_debit`, `bank_match` | Store deductions and matched net chequing movements. |
| `sale_item`, `sale_transfer`, `sale_settled`, `sale_unresolved` | Staged awards, internal transfers, a matched batch or an inconclusive sale. |
| `entity_loot` | Object ID, raw loot cash field and looted flag. No computed dealer price. |
| `native_comparison` | Adjacent changes and before/after marks. Partial indexes cannot establish removals. Small player stacks newly observed around a carry appear as candidates, with raw tags. Their connection to a bag is unconfirmed. |

Use the HUD and app to verify live limits, transaction descriptions,
loot classifications and sale values.

## Offline checks

The [reader](../crates/vickimod-core/src/economy.rs) verifies the hashes and
locations of ten queries, nineteen script handlers and the transaction metadata handler. It checks
two inventory manager references and the entry bytes of private 1.0.2.1
helpers. The title thread resolves the player inventory and
checks its owner, local player identity, wallet getter and default item
route before using the game's add or remove operation. The inspector only
accepts the exact requested change with the other observed quantities and
limits unchanged. It never writes a balance address.

Run `cargo test --locked -p vickimod-core --lib economy` for synthetic checks.
With a local `../GTA6.Xbox.v1.0.2.1/game_scarlett_master.exe`, add
`-- --include-ignored` to verify the image signatures and constants.
Offline tests do not execute title functions or establish their live effects.
