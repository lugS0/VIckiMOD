# Phase 7 validation and API work

Use [Playground](playground.md) and the [VODKA MCP bridge](https://github.com/lugS0/six-vodka/blob/custom-pack/docs/playground-mcp.md)
for repeatable experiments on a backed-up copy. Preserve the host ABI and
keep write experiments disabled on ordinary installations.

## Validation entry points

Use [nearby observations](nearby.md) for carried objects, the validation camera
and previews. [World loot](world-loot.md) describes the receipt required to
consume a temporary placement. The [parking permit](payment-api.md) example
keeps checkout testing separate from existing properties. See the
[asset example](additive-assets.md) for provider preflight and the
[SDK support matrix](sdk-readiness.md) for compatibility checks.

## Development order

1. **7Q, Playground.** Run the automatic checks, inspect the evidence,
   exercise named actions and confirm cleanup. Record visual checks separately.
   Keep adding capabilities alongside the SDK services below.
2. **7L, inventory.** [Container discovery](inventory-api.md) identifies the
   equipped slots and verifies contents and ownership. Validate two loaded
   bags and a third bag type in the game. Defer empty-container allocation and
   transfers until a reliable native route is available.
3. **7M, loot.** [Single-unit stations](world-loot.md) require a verified
   receipt. Check collection, refusal, save and respawn in the game.
   Check the physical bag inventory separately from loose collection.
4. **7N, economy.** Exercise [checkout](payment-api.md) in a gameplay plugin
   across cancellation, save, delivery and reload. Keep legacy wallet users
   intact until settlement and migration are verified. Phone history labels,
   savings and transfer requests remain separate work.
5. **7O, native UI.** Use the [station interface](../crates/six-sdk/src/world.rs)
   for prompts. Confirm native input and rendering separately. Additional
   graphics use VODKA's D3D12 pass. Keep F11 for development.
6. **7P, additive assets.** Prove a new namespaced texture and static prop
   can coexist with stock resources before connecting custom inventory items,
   icons and localization. Test provider conflicts and missing assets.
7. **7R, SDK release.** Verify API compatibility and examples, separate
   supported and experimental features, rerun platform and package checks,
   and keep developer tools out of normal player installations.

## Combined Playground checks before release stabilization

- **7S** — Place a $1 offer and cancel it. Then review a fresh offer with
  the configured Loot key or Y/Triangle. Require a second press to pay.
  Compare the receipt and balance. A BuckMe statement name needs its own
  check in the phone app.
- **7T** — Check that the original physical pickup appears in slot 1.
  Use an empty slot for the jewelry recipe. Inspect its manifest, remove
  the test object and verify the original placement and timer still match.
  Only a game save persists edits.
- **7U** — Place two meshes on clear ground. Compare their ground samples,
  orientation, proximity and rendered pixels. Clear both and check that the
  renderer returns to idle. Physical collision remains separate work.
- **7V** — Run the named scene and vehicle scenarios in the managed copy.
  Record camera projection and entity evidence. Exercise entering, exiting
  and dropping a newly equipped trial bag separately. Compare archived
  results after a subsequent run.

## Current Windows validation results

- The managed camera responded in all four directions. The game created
  and removed temporary bag, Weed and marked-bills models. The two loose
  types had no exact pickup definition in a 768-entry registry sample.
  The models use a verified custom pickup with zero quantity. They do
  not prove that a physical pickup can deliver inventory.
- Managed loose collection verified removal of the spawned Weed object.
  Jason's equipped stack changed from 10 to 11 and back to 10. Both
  operations had distinct matching receipts. This exercises the direct
  request, leaving the manual two-press interaction to test separately.
- Three separate physical bags reported three Weed and two Marked Bills
  each in their own native inventories. The generic planner found no
  route. The directed contents transaction succeeded and inspection and
  owner removal passed twice. The third bag expired after 24 seconds
  and the owner confirmed removal. The game reused a transaction number
  across these inventories. Verify the current serial, inventory and
  contents instead of treating a number as a global receipt. Neither
  equipment slot was occupied during those tests.
- A saved placement survived a reload. A separate managed pickup put
  the whole bag in slot A with three Weed and two Marked Bills, left
  slot B empty and emptied the original storage. The title reported
  the same object, inventory and carrier across repeated samples.
  The equipped item differed from the ground model selector. The first
  confirmation timed out and the save retained its lock. With the updated
  check, a new pickup passed both confirmation samples. Early respawn was
  blocked. The cooldown survived two game saves and a separate bag appeared
  at the saved position exactly 60 game minutes after collection. It had
  its own three Weed and two Marked Bills while the first bag stayed equipped.
  The second bag expired and the game confirmed removal.
- Yasmani accepted the equipped contents along with two other bags. The
  phone showed 1,800 for marked bills and 7,800 for narcotics. The generated
  bag contributed 2,700 of the 9,600 total. The original tracker missed
  the split transfer. The [updated matcher](native-economy.md#sale-reconciliation)
  reproduces this settlement offline. In a later live run with one carried
  bag and one trunk bag, the matcher reconciled four checking credits to
  three phone entries of 700, 8,180 and 1,440. The total of 10,320 matched
  the buyer's quote and the change in checking.
- A temporary case was placed 3.5 m ahead. The approach moved the character
  into interaction range. Standalone prompt registration and release worked,
  but captures showed no native label. The default station uses native
  loot input with a Direct3D 12 caption. Captures show the cyan action
  marker, the HUD result from MCP inspection and gold preview warnings.
  Direct MCP inspection does not exercise the player's loot button.
- An empty equipment loadout refused collection and kept the site available.
  A simulated two-bag run verified the exact addition and removal in bag B,
  unchanged bag A and a 60-minute respawn timer. In the first live test
  the Weed count rose from 9 to 10. The older matcher rejected the direct
  item-credit kind and the suite stopped before removal. With the corrected
  matcher, the live MCP collection added one Weed to Jason's bag A
  (10 to 11) and removal returned it to 10. Both native reports matched.
  Bag B was empty. The site recorded a 60-minute respawn timer and was
  cleared before expiry. A later game save left both receipts available.
  With both slots occupied, the game chose A for a request targeting B,
  so the planner refused it. A subsequent request for A increased Weed
  from one to two and left the other tracked counts intact. The cooldown
  survived reload. After expiry and a process restart, site travel brought
  the player within 2.13 m. The physical object appeared automatically.
  MCP inspected one Weed from the saved recipe, a capture showed the prop
  and prompt, and the game verified timed removal. The next autosave kept
  the original collection time. This check did not collect another unit.
- Managed travel passed live for physical sites, both owned permit sites,
  direct coordinates, return and the native map waypoint. An autosave
  interrupted the first pin confirmation. A separate request after the
  save matched the native coordinates. Use known outdoor heights.
- A managed one-dollar checking credit and debit both matched the expected
  balances and transaction reports across a game save. The phone showed
  Unknown for the custom entries. Live DX12 captures show the $1 curb and
  garage review captions. Both offers cancelled through MCP with unchanged
  cash, checking and ownership. In a later run the player confirmed each
  purchase through F11. Both one-dollar debits settled and both permits
  survived reload and restart. The checking entry still showed Unknown.
  In a subsequent run, the player used the world prompt to review and
  confirm a one-time $1 checking fee without F11. One native receipt
  matched the debit. Cash and both existing permits stayed unchanged.
  Checking and both permits survived restart without a second debit.
  The controller path and the new fee's phone label need separate checks.
- The original loose site stayed available in slot 1 while slot 2 held a
  native bag with one each of Jewelry 961E, Jewelry C7E5 and Precious
  Jewelry. The game equipped it in A and started the second site's
  60-minute cooldown. The player dropped it from the second wheel page.
  Both slots were empty afterward. A single Drop press had no effect.
  Use the standalone `watchdrop` observation for subsequent runs.
  After a restart the second slot had 29 game minutes remaining.
  At expiry it was selected automatically. The game created a bag at
  the stored position with all three jewelry items. Inspection and timed
  removal passed without another pickup. Slot 1 remained available.
- MCP exited the initial parked car, spawned a replica of the observed
  model, entered the exact new entity and exited it. The original ID
  stopped resolving after removal, but a car was still visible there.
  Treat release of an ID and visual removal as separate checks. Avoid
  driving a replica on a profile you intend to keep. A separate unoccupied
  replica disappeared from the scene and its ID stayed absent. A 3.5 m
  approach point kept the player off the trunk.
- The local archive rehearsal passed with developer tools excluded. The
  additive asset example resolves plugin data offline. The managed
  renderer accepts a namespaced textured mesh on DLSS and FSR. Software
  rendering tests check normal and reversed depth. Live captures on the
  reversed-depth path showed the textured case from two angles, partial
  occlusion by a column and a pedestrian, and successful removal. The
  early material looked too dark in daylight. A subsequent run with
  revised shading showed two crates with independent orientations and
  surface normals. Focus, inspection and withdrawal passed. The scene
  detected the player's lower body inside a crate and cleared the overlap
  on departure. See the native tests below for collision and streaming.

## Phase 7U native objects

1. Core exposes the optional `six_core_objects_v1` service only to a managed
   validation session. Use `six_sdk::native_objects::resolve()` and keep the
   returned serial for the current process. A queued request still needs
   streaming, an owning script, a completed creation task and a matching
   entity readback.
2. The VODKA validation host can register one separate drawable and type
   store. The plugin refuses a custom spawn until the store reports loaded.
3. The [authoring example](native-archetypes.md) creates the local test
   fixture. Its physics bounds require a physical contact test in game.
4. Inspect a frozen crate and open it from 3.4–4.8 m away for one
   temporary native bag. Opening consumes the attempt even if the result
   becomes uncertain. The normal physical pickup and cleanup paths apply.
5. Retain a frozen placement with `keepobject`. The next successful game
   save captures the pose, model choice and opened flag. No game handle,
   streaming index or task is serialized. After the entity is removed,
   use `restoreobject` nearby to instantiate it explicitly, or
   `forgetobject` to clear the in-memory plan. The ordinary test lease
   expires after 55 seconds. Cleanup requires the original owner and
   repeated evidence that the object is gone.

### Managed Windows checks on 1.0.2.1

Both the stock and custom suites passed spawn, focus, inspection, transform
and verified removal. The custom case appeared with its own SIX lettering.
An initial collision filter let the player fall through. With the corrected
filter the player stood about 0.94 m higher on the 0.93 m case. The stock
wooden crate provided a control at the same location. This checks support
from above. Vehicle impacts and side contacts still need separate tests.

Opening the case produced a bound native bag with three Weed and two
Marked Bills. The game reported both the bag and crate removed. A copied
autosave retained the opened flag. Recreating the case in a new session
did not grant a second bag. The test also covered removal by timeout and
leaving the area. The type store itself stays resident until exit.

## Combined validation session

For two independently managed props, follow the [entity API guide](entities.md).
This check uses the registered models and leaves inventory and payments alone.

1. Use the managed `native_object` suite for a stock model, then
   `custom_object` for the registered model. Capture a separate
   `spawncustom` run to check appearance and physical contact.
2. Exercise cancellation with `permit_review`. This leaves the two
   [permit offers](payment-api.md#managed-playground-checkout) available.
   Reserve checking and cash debits for the player's in-game confirmations.
3. With two loaded bags, use `keeppropa` or `keeppropb` and the in-game
   loot control twice. Verify the selected stack gained one unit with
   the other bag unchanged. The native planner can refuse the requested
   route. A refusal should leave the pickup available.
4. Save after delivery and collection, then reload and check ownership,
   slot contents and remaining cooldown. Observe the next spawn after
   60 game minutes. Check any buyer sale against inventory reports, the
   checking delta and phone entries separately.

Direct inventory trials and physical pickup share one addition per run.
Do not spend that addition before the manual interaction. A buyer may
settle a sale on one checking stack, so a repeat sale cannot guarantee
coverage of the split-transfer case.

## Evidence rules

An accepted request may still fail. Test against a new receipt or the actual
state transition. A marker submission does not establish visibility. A model
can exist without any loot. A payment can settle while its phone label remains
unknown. Never resubmit an uncertain payment or award on timeout.

For a native interaction, call `Station::interact_with` on the game tick
with a plain label and an `Interaction` variant. The SDK selects the matching
control and glyph for loot, pickup, talk, context or secondary context.
Withdraw the station when leaving the world. Use a distinct channel per
active station. The optional `six_sdk::interactions::read()` copies up to
eight active channels and up to four actions and four indicators per channel.
Check the partial flag. This read does not clear input latches. Inspect the
same submissions through `playground_interactions` during validation.
