# VIckiMOD Workshop

This standalone Windows plugin runs a small storefront on the copied validation
profile. The player buys a $1 workshop pass through BuckMe and can then claim
one bag of three jewelry items. Only the buyer owns the pass, even when both
actors share the checking account.

The example uses the public VIckiMOD SDK and VIcki lifecycle. It has its own
Cargo workspace, namespace and save component. It has no dependency on
the Playground plugin, MCP, private native bindings or a live game during
offline tests. The current Core services require the managed validation
host for in-game use.

## Build and test

Run these commands in this directory with the repository's Rust toolchain
and cached dependencies.

```powershell
cargo test --offline --locked
cargo clippy --offline --locked --all-targets -- -D warnings
cargo build --offline --locked --release
```

The synthetic tests use in-memory service tables to exercise a streamed
counter, an unconfirmed purchase, cancellation, settlement, claim, save
and restore. They never submit a payment or spawn an item in the game.

## Install on a copied profile

1. Close the managed validation session before changing its plugins.
   For a custom counter, complete [the export and pinned build](NATIVE.md) first. Install `target/release/vickimod_workshop.dll` as `vickimod_workshop.asi` beside
   the matching `vickimod_core.dll` in the validation mods directory.
2. For the custom counter, enable
   `VICKI_NATIVE_ASSETS=1`. To try the flow without local assets, explicitly
   set `VICKIMOD_WORKSHOP_STOCK=1` before the first run on a fresh copy. Keep
   the same model for that save. The saved state verifies the scene and
   resolved model on restore.
3. Enable `VICKIMOD_WORKSHOP=1` for this validation process. Keep the managed
   profile's synchronized saves and validation flags enabled. The example
   checks `VICKIMOD_BUCKME_UNIT_TEST`, `VICKIMOD_LOOT_UNIT_TEST`, `VICKIMOD_ECONOMY_TRACE`, `VICKIMOD_PHYSICAL_BAG_PROBE`,
   `VICKIMOD_PHYSICAL_BAG_FILL` and `VICKIMOD_PHYSICAL_BAG_HANDOFF`. Core checks the
   isolated paths, session, build and required entity and loot services.
   Never set validation flags globally.
4. Find the `VIckiMOD Workshop registered` log entry. After loading a save,
   stay on foot outdoors with menus closed for four continuous seconds.
   This lets the game finish restoring the player and any saved vehicle
   before the counter streams in. The host logs changes in entity,
   prompt, order, ownership and delivery status.

## Try the storefront

Start outdoors on foot with menus closed, both bag slots empty, $1 in
checking and an unused validation debit. The helper in [lib.rs](src/lib.rs)
places the counter 3.85 m in front of `ANCHOR` at `HEADING`. Leave clear
ground between the player and the counter.

1. Stand still and press **Loot** at **Buy Workshop pass for $1**.
2. Within 30 seconds open **F11 → Money → BuckMe**. Wait for the
   **VIckiMOD Workshop** preview and check the amount. **Enter** approves
   the $1 debit. **Back** cancels. Only Core handles confirmation.
3. After a matched debit, close F11. Stand 3.5–5 m from the counter.
   The prompt requires a current observation of two empty bag slots.
   Press **Loot** on **Claim Workshop bag once**. Keep still while Core
   creates the bag, verifies its contents and attempts the handoff.
   Switching actors or leaving range withdraws the pending handoff.
4. Let the game save normally. Reload that slot to verify the buyer
   and spent claim remain recorded. Removing the plugin for a later
   session leaves the inactive component with the synchronized save.

The registered merchant name is local to VIckiMOD. The game's transaction
list may label the debit as Unknown. An accepted bag request spends
the single claim even if pickup fails. Check the delivery log separately
for confirmed equipment. A synchronous refusal before submission allows
another attempt. Unresolved payment snapshots restore locked.

## Adapt the example

Edit [workshop.json](workshop.json) and rebuild. The file is embedded in
the plugin. The sample explicitly permits one checking purchase for $1
and one known model. Review those constraints in [lib.rs](src/lib.rs)
before adapting prices or assets. Keep stable placement names and plan
a migration before changing an existing scene.

- [Entity components](../../docs/entity-components.md) covers access and
  saved state.
- [Native entities](../../docs/entities.md) covers streaming and leases.
- [Host integration](src/host.rs) shows save registration, manual prompts
  and transfer of a verified bag.
