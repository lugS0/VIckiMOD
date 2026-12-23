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
   Physical filled containers need an object-to-inventory binding first.
4. **7N, economy.** Exercise [checkout](payment-api.md) in a gameplay plugin
   across cancellation, save, delivery and reload. Keep legacy wallet users
   intact until settlement and migration are verified. Phone history labels,
   savings and transfer requests remain separate work.
5. **7O, native UI.** Use the [station interface](../crates/six-sdk/src/world.rs)
   for prompts. Confirm native input and rendering separately. Additional
   graphics need a D3D12 integration. Keep F11 for development.
6. **7P, additive assets.** Prove a new namespaced texture and static prop
   can coexist with stock resources before connecting custom inventory items,
   icons and localization. Test provider conflicts and missing assets.
7. **7R, SDK release.** Verify API compatibility and examples, separate
   supported and experimental features, rerun platform and package checks,
   and keep developer tools out of normal player installations.

## Current Windows validation results

- The managed camera responded in all four directions. Captures confirmed
  that the game rendered a temporary bag and removed it. The bag preview
  has no verified inventory binding. The loose Weed and Marked Bills
  previews could not resolve a unique definition in the loaded registry.
- A temporary case was placed 3.5 m ahead. The approach moved the character
  into interaction range. Inspecting displayed the registered contents on
  the HUD. The marker and loot prompt were submitted but absent from the
  captured frames. Verify native drawing and player input independently.
- An empty equipment loadout refused collection and kept the site available.
  A simulated two-bag run verified the exact addition and removal in bag B,
  unchanged bag A and a 60-minute respawn timer. An equipped bag is still
  needed for an in-game receipt.
- A managed one-dollar checking credit and debit both matched the expected
  balances and transaction reports across a game save. This does not verify
  the in-game merchant name, permit delivery or reload of a purchased permit.
- The local archive rehearsal passed with developer tools excluded. The
  additive asset example resolves plugin data offline. Native rendering of
  new models and textures is still open.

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
