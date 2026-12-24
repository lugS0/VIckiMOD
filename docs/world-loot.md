# World loot and container experiments

The optional interfaces in this build have different responsibilities.
A site can exist before anyone approaches it. A native inventory grant
requires a specific verified destination. Do not use the inventory grant
as the implementation of a site or as proof that a native pickup worked.

Use a [validation Core](sdk-readiness.md#build-and-runtime-gates) and
copied profile for native trials, physical pickups and inventory changes.
The [Workshop example](../examples/vickimod-workshop/) connects an owned site
to a single physical bag claim.

| Interface | Available behavior | Evidence still needed |
|---|---|---|
| [Inventory discovery](../crates/vickimod-sdk/src/loot/discovery.rs) | Observe equipment, children, item and slot IDs, parent relationships and counts. | Which empty entries can accept contents, capacity rules and routing for additional container types. |
| [Content registry and sites](../crates/vickimod-sdk/src/loot_spawn/content.rs) | Share VIckiMOD item and container definitions, validate contents, restore placements, track collection and game-time respawn. | Native item registration and binding to the title's inventory, icons and models. |
| [Native visual probe](../crates/vickimod-sdk/src/loot_spawn/world.rs) | Show a temporary bag model and verify removal. The loose Weed and Marked Bills tests found no unique pickup definition. | Visual probes alone do not establish contents or an award. |
| [Physical pickup](../crates/vickimod-sdk/src/loot_spawn/world/physical.rs) | Managed pickup, sale and timed respawn of a filled bag passed in-game. Targeted loose collection, reload, automatic respawn and inspection also passed. | Manual two-press interaction and broader item coverage. |
| [Inventory trial](../crates/vickimod-sdk/src/loot_spawn/trial.rs) | Target equipped inventory by verified slot and owner, independent of a two-ID bag list. | Whether a given item fits an observed bag and has one verified route. |
| [Loose item station](../crates/vickimod-sdk/src/loot_spawn/content/collection.rs) | Review an inventory route at a saved marker and consume the site on a verified receipt. | End-to-end validation of the new interaction in the game. |

## Defining content across mods

After Core loads, obtain `content::registry()`. The optional export is
`vickimod_core_content_v1`. Each immutable record uses a namespaced ASCII key.
A second identical definition is accepted. A different definition under the
same key is rejected. There are currently 64 slots including Core's six sample
items. Do not treat a key as caller authentication. Register only your own
definitions, then resolve dependencies at placement and after loading a save.

```rust
use vickimod_sdk::{loot_spawn::content::*, math::Vec3};

fn register_case(at: Vec3) -> Option<Site> {
    let db = registry()?;
    let case = Definition {
        id: "demo.case".into(),
        name: "Sample case".into(),
        native: 0,
        label: None,
        model: None,
        icon: None,
        kind: Kind::Container {
            capacity: 12,
            accepts: vec!["vickimod.loot".into()],
        },
    };
    if !db.add(&case) {
        return None;
    }
    let site = Site::new(at, Some(case.id), [("vickimod.loot_961ede90".into(), 3)]).ok()?;
    site.resolve(|key| db.lookup(key)).ok()?;
    Some(site)
}
```

For a loose stack, pass `None` as the container. For an empty container,
pass an empty item list. Counts are positive whole units and duplicate stacks
are combined with overflow checks. A missing dependency, disallowed group,
nested container or excessive quantity prevents materialization. The sample
case has a 12-unit **mod** limit. This says nothing about native capacity.

The [Playground example](../plugins/vickimod-playground/src/sites.rs) consumes
Core's items, contributes a token and a case, and binds a new plain label
through VIcki. The model reference selects a temporary bag display proxy.
Icon and other asset references are metadata for consumers. They do not load
texture files, register a new title item, or replace any existing assets.
Never derive an inventory hash by hashing a mod key. An inventory ID,
pickup definition, model, script handle and container are different things.

## Lifetime and saves

Keep each `Site` inside the owning mod's save component. Restore from the
current game slot and re-resolve definitions before showing a marker. A
missing provider leaves the saved site dormant. Never serialize a native
handle, an outstanding preview request or a pointer. The example preserves
one manually placed site using the existing synchronized callbacks. A new
placement replaces that site's data. Clear removes the site in memory.
Changes reach disk only with a game save. Loading the site never invokes
the native creation function automatically.

For a repeatable site set `respawn` in game minutes and call `collected`
only after independently confirmed collection. `available` takes the same
monotonic game-minute counter, including the day. A clock reversal cannot
prematurely restore the site. The validation visual awards no intentional
quantity and never marks the site collected.

## Optional single-unit collection

In a **copied validation profile**, opt in with `VICKIMOD_SITE_COLLECTION_TEST=1`
alongside the content and inventory test flags. This uses the game's loot
control at a marker and the same limited inventory service as Loot Lab. The
operation can change a save. It shares the single addition allowed in a process
with Loot Lab and the automation runner. Choose one addition path per launch.

1. Equip a bag and stand outdoors in free roam with no wanted level. Place a
   **new loose stack of one unit**. Existing plans, mixed and empty cases,
   custom items and larger stacks remain inspection-only. Temporary MCP
   placements accept inspection from the player and require a dedicated
   command for collection.
2. Close F11, approach within 2.5 metres and press the loot action to review
   the item. Wait for the prompt naming bag A or B. A declined route gives
   no item. Open a menu to abandon an unconfirmed quote.
3. Press the loot action again to request one addition. Core checks the route
   again. A matching report and an exact inventory change consume the site.
   Check `world_loot.collection`, `world_loot.site.collected_at` and the pickup
   receipts in the bridge. The marker returns after 60 in-game minutes.
   Respawning a marker does not reset Core's per-process trial allowance.

For a mod, keep one `content::Collection` beside each `Site` in the same
synchronized save component. Use `Site::available` before publishing the
marker. Call `Collection::arm` on the first interaction, `poll` on subsequent
ticks and `confirm` on a separate input after `Ready(slot)`. Use the same
game-minute counter for all three operations. The example uses the clock's
epoch seconds divided by 60. Serialize access with the save callback.

Only the sequence returned to that attempt can settle the placement.
An unexpected destination, changed peer bag, stale sequence or ambiguous
result after confirmation keeps it locked. A snapshot taken during submission
also restores locked. No native request, identifier or delayed retry travels
across a load. Inspect the cloned profile before continuing with a different
save. There is no compensating debit.

### Managed station trial

Use `VICKIMOD_SITE_COLLECTION_TEST=1` in a managed Playground launch on a cloned
save. Leave the menus closed and stand still outdoors with an equipped bag
that already contains at least one supported item.

1. `placeloose` creates a temporary plan about two metres ahead, separate from
   the saved placement. The trial prefers an item already in a verified bag.
   If none is available, it places an inspection sample of Weed.
2. Wait for `world_loot.in_range`. Compare `distance_m` with `radius_m`. A
   missing distance means the current position or placement is unavailable.
3. `collectsite` requests one addition. The same SDK station logic used by
   the loot button checks the route, waits for a review tick, confirms the
   quote and verifies the receipt. The managed test also requires an existing
   stack in the actual destination. It refuses saved sites and containers.
4. Read `world_loot.collection_result` and `collection_reason`. Only
   `confirmed` with a new `site.collected_at` means the stack was credited.
   `reviewing` and `submitted` are pending. On `refused` inspect the reason.
   On `locked` stop the trial. Compare both bags with the prior snapshot.
5. `respawn_in_minutes` counts down from the collection time using
   `game_minute`. Zero means the delay has elapsed. The temporary plan expires
   after 60 **real seconds** and can disappear before 60 **game minutes**
   pass. Use a saved station for a longer respawn test.
6. `clearsite` removes the temporary plan once the request settles and
   reveals the original placement. This does not undo inventory changes.
   A separate `removeunit` test can request removal of the verified addition
   if the same actor, stack, route and quantities are still available.

No physical bag is spawned by this sequence. A physical preview alone
provides no collection evidence.

## One-session validation

Use the [Playground profile](playground.md) with `VICKIMOD_CONTENT_TEST=1` and
`VICKIMOD_LOOT_UNIT_TEST=1` in the child process. Use a cloned save.

1. Try **Details → Inventory** with empty hands, then equip something.
   The Named view uses the local loot and equipment text catalogs. All
   includes unresolved items and IDs keeps the original identifiers.
   The optional SDK lookup in `discovery::names()` returns a copied label
   when available. This separate display lookup never adds a grantable item. The snapshot
   contains at most 96 entries. Partial observations and index-only rows
   cannot establish a complete tree. A node with children may be equipment.
2. Outdoors on foot, use **World Loot** to place a loose stack and an empty
   or mixed case. Left and Right on the first row choose the item. The third
   row adjusts its count in the case. The additional sample token also takes
   one unit. Try exceeding the limit and check that the prior site survives.
3. Optionally use an ordinary game save, clear the marker, then reload the
   saved slot. Check the restored site near its position.
4. **Preview model** is experimental. Remain stationary four metres from a site.
   Check the preview target. A change to the loose item selector
   takes effect when you place the site. The case uses a bag model even when
   empty. Press Enter twice within six seconds. Stay away until removal.
   The probe asks for zero quantity and requests a collection block once a
   streamed object exists. During streaming, unintended pickup is possible.
   An unsupported definition is a valid outcome. The bag proxy has no filled
   inventory. Only the owning script may remove the returned handle. Stop
   on uncertain cleanup. Repeated attempts are locked after an ambiguous loss.

The bridge's inventory view includes `inventory_tree`, `world_loot` and
the separate `pickup` trial. Use `native_world_preview` in Core's log
to compare requested items, resolved definitions, object detection and
cleanup. The bridge can request a temporary bag model through a dedicated
action. Inventory-only trials and the managed station share Core's limits.

The preview checks for one exact definition using the title resolver and
the returned key. For named candidates it checks both lowercase and original
case hashes. An ambiguous or unreadable match blocks creation.
If there are zero matches, the copied Playground profile can opt into
`VICKIMOD_LOOT_MODEL_PREVIEWS=1`. It must still resolve the exact generic custom
pickup uniquely. Weed and marked bills can then use fixed model overrides
with zero quantity. A preview grants no inventory by design. The
`preview.resolution` field in `playground_world` records the request serial,
match and conflict counts, selected definition, model and proxy flag.
Check actual presence and removal separately. The log shows the
probe results and a diagnostic sample of up to 128 keys per table. Primary
records may exist with inactive payloads. The fallback table can be empty
even when the primary table is populated. Neither sample authorizes spawning.
The Playground trace includes the last preview target and whether a result
is pending. The separate Loot Lab counter records isolated Enter presses
on that tab. Only a matching inventory report confirms a grant.

## Physical objects in managed Playground

Use the validation profile with automation, site collection and model
previews enabled. Ordinary previews stay separate. The experimental
[physical API](../crates/vickimod-sdk/src/loot_spawn/world/physical.rs)
accepts a checked manifest derived from `Plan::prop` or `Plan::filled`.
The current bag test uses three Weed and two Marked Bills. The test
container accepts up to 12 units. This limit belongs to the test and
does not describe an in-game carry limit.

Stand still outdoors and leave clear ground ahead. The object appears
2.25 m ahead. Stay within the 1–2.5 m interaction band. The game owns
the zero-quantity pickup. VIckiMOD owns the intended contents and keeps the
native handle private. The serial distinguishes successive spawns of
the same model. Opening a menu, a save transition, walking too close or
a 24-second timeout can withdraw the object.

- `spawnbag`, `inspectprop`, `clearprop` exercise bag placement,
  inspection and verified removal. Read `physical.bound` before
  interpreting the item list. A false value means the listed contents
  exist only in VIckiMOD. The optional `VICKIMOD_PHYSICAL_BAG_PROBE=1` checks the
  exact streamed object, requests a component once if needed and asks
  for allocation routes only on verified, non-player storage.
- The extra validation flag `VICKIMOD_PHYSICAL_BAG_FILL=1` permits one directed
  transaction only after this spawn created an inventory. Core requires
  the same owner and pickup, an empty object inventory distinct from the
  player, and a verified root. It targets the contents slot under that
  root. A transaction ID alone proves nothing. A later sample must match
  every requested stack and its parent before the prompt changes to
  **Inspect filled bag**. Losing the binding disables further attempts.
  Filling alone leaves the bag on the ground. Pickup requires a separate request.
- `spawnprop` chooses Weed or Marked Bills. Without equipment it can
  still place the model. Inspection never modifies inventory. The
  loot control reviews the loose item and a fresh press within five
  seconds requests a single unit. `collectprop` uses the same request
  without simulating a button press.
- `prop_pair` needs an existing stack and unused trials in both
  directions. The game must propose a compatible destination. Core
  checks a recent observation of that exact object and removes it
  through its script owner. Only verified removal allows the reviewed
  award to proceed. The suite checks the receipt and reverses the
  single unit in the same equipped slot. A missing object or ambiguous
  result must never trigger another award.

## Persistent physical sites and whole bags

The previous commands create temporary objects. Managed Playground also
provides four optional physical placements per game save, separate from the
ordinary site. Select an idle slot with `site1` through `site4`, then use
`keepprop` for a loose pickup, `keepbag` for three Weed and two Marked Bills
or `keepjewels` for one of each of three jewelry items. The jewelry recipe
still needs in-game verification. Changes join the next game save. An old
single placement becomes slot 1 with its cooldown and lock intact.

Each placement needs more than 12 metres of separation. There is one live
native pickup at a time. Withdraw it before switching slots. Automatic
respawn can select a nearby site in any slot. Check `physical.selected`
and `physical.site` before acting. The four entries in `physical.sites`
retain their independent positions, recipes and cooldowns. Forgetting one
placement leaves the others in their original slots.

Use `keeppropa` or `keeppropb` to restrict a new loose pickup to an
equipped position. These variants prefer an existing Weed or Marked
Bills stack unique to that position. The saved recipe includes the slot,
never an inventory handle. `Collection::arm_for_slot` requests that route
and refuses a different destination before removing the object. A
matching receipt must preserve both container IDs and every other count.
An untargeted `keepprop` keeps the original automatic route.

- `clearprop` withdraws the current object. `showprop` requests a fresh
  object at the same coordinates while 2 to 8 metres away. `forgetprop`
  removes an inactive, unlocked placement from the running state.
- On reload, after cooldown or after leaving the 8 m radius, stand still
  2 to 6 m from the site on foot for two seconds for automatic placement.
  Travel during cooldown is allowed. The owner recreates the object with
  a new serial and verifies the native contents again.
- The saved record contains the recipe, position, cooldown and collection
  lock. Each verified award starts a 60-game-minute cooldown. A save in
  the middle of dispatch records a lock. Never retry an uncertain award
  or remove its lock manually. Live handles never cross a save boundary.

For a managed respawn check, call `playground_teleport_to_site` with the
current session and `site=physical_site`. Wait for automatic placement.
Compare the saved coordinates and item with the live object, match the
physical and native serials within this session and run `inspectprop`.
Do not issue `showprop` during this check. A loose object's quantity comes
from the saved recipe. Inspecting it never credits a bag. After confirmed
removal, `playground_return_to_previous_position` can take the player back.

With `VICKIMOD_PHYSICAL_BAG_HANDOFF=1` in managed validation, stand in range
with empty hands and both bag slots free. Inspect a verified filled bag
and press loot again within five seconds to request pickup, or use
`takebag` separately over MCP. Only one offer is permitted per serial.
Core checks the actual object and its game-selected carry configuration.
Once control passes to the game, explicit and timed deletion are disabled.
A carry animation or a vanished prop cannot prove an award. Wait for the
same object and inventory, the player as carrier, the exact recipe counts
under the equipped bag and an empty detached inventory on repeat reads.
The ground model selector and equipped item can differ. The equipped
slot, container item, owner and child identities must stay consistent
across both reads.
Check `physical.handoff` and the equipped slots before proceeding.

## Display and pickup diagnostics

A [Station](../crates/vickimod-sdk/src/world.rs) belongs to a plugin channel.
Use a distinct channel for each concurrent interaction. Clear the station
on removal, world changes and shutdown. By default Core watches the game's loot control. Another watcher of the
same control blocks collection. The optional 1.0.2.1 probe
`VICKIMOD_STANDALONE_PROMPT_TEST=1` asks the game to own the in-range Playground
interaction. Core registers and withdraws it through the same script
owner. A change of wording requires a fresh press. Registration succeeded
in the live test, but the game did not show the requested label. Leave
the probe off for normal validation.

With `VICKI_WORLD_INDICATORS=1` in the 7d profile and a compatible host,
the game projects the Playground station positions. VIcki draws the
chevrons directly in its Direct3D 12 pass. They have no depth test, so
an obstruction can hide the target without hiding its marker. An in-range site has a short action label. A separate preview cue
marks the requested spawn point while the native monitor sees an object.
This point may differ from the final resting position of the model. F11 stays separate. Neither the indicator service nor
a screenshot of a prompt proves a collection.

For a placed case, check the distance and direction in World Loot. The
direction is relative to the character's heading. Close F11 and approach
within 2.5 metres. Use the loot
control to inspect the plan. The HUD shows the contents registered for
that placement. Inspecting leaves the save and both bags unchanged.
The MCP inventory response records the inspection count, range and latest
description under `world_loot`. Clear the placement when finished.

The worker scans both pickup tables on demand with a 4096-entry bound per
table. The registry snapshot includes possible inventory IDs in the prefix
of loaded records. A candidate alone cannot authorize a pickup. A native
preview needs an exact, unique match with the resolver and a matching
definition key. Creating arbitrary loose objects remains disabled because
their creation token has no verified conversion to a cleanup handle.
A filled site remains a manifest until a native container has a verified
inventory and its contents can be confirmed.

## Matching a collected unit

The planner and the receipt must agree on actor, item, owner, slot,
delta and final count. Core matches the generic item-credit operation
to kind `34D4637E` with code `C53CD33B`. Ordinary world looting uses
`97039A97` with the same code. The two events can look identical in the
bag. A BuckMe credit uses a different code and cannot confirm a loot
credit either. An ambiguous receipt locks the trial. Do not compensate
or repeat it automatically.
