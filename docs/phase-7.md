# Phase 7 validation and API work

Use [Playground](playground.md) and the [VODKA MCP bridge](https://github.com/lugS0/six-vodka/blob/custom-pack/docs/playground-mcp.md)
for repeatable experiments on a backed-up copy. Preserve the host ABI and
keep write experiments disabled on ordinary installations.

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
