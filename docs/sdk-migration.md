# Upgrade an existing VIckiMOD plugin

Upgrade in a disposable profile. Back up the whole game data directory,
mods, settings and matching runtime before loading a save. Use a new
session for each combination of Core, SDK and host. Keep a copy of the
old binaries and save formats together for rollback.

## Check compatibility first

- **Already on ABI 7** — keep the existing `PluginVTableV1` and
  `VickiModCoreApiV1` layouts. The new capabilities helper resolves optional
  services. Adding it requires recompiling the Rust plugin. Existing v7
  binaries can keep using their existing interfaces.
- **Older binary** — rebuild from source against the [current
  tables](../crates/vickimod-sdk/src/abi.rs). Check each function signature,
  ownership rule and callback. Changing only the version field can leave
  the binary calling the wrong function.
- **VIcki-only provider** — keep the versioned host exports you need.
  Add VIckiMOD Core only for a gameplay dependency. A launcher version, game
  build, Core ABI and save schema answer different compatibility questions.

Test without each optional dependency. Feature detection should disable
the dependent action while leaving independent features available.
See the [support matrix](sdk-readiness.md) and [API reference](sdk-reference.md).

## Move state into game saves

1. Keep your registration name stable. Version your component separately
   from the binary. Validate the entire decoded value before applying it.
2. In synchronized mode register restore and capture callbacks through
   [`save_events`](sdk-reference.md#save-callbacks). Keep a single in-memory
   state and let a successful game save select its destination. Remove
   sidecar writes on ticks, commits, shutdown and slot changes in this mode.
3. Define explicit handling for a new component, a known old schema and
   unknown or invalid data. Reject unsupported input. Core does not import
   old JSON sidecars into synchronized saves. Preserve originals for a
   separately reviewed conversion.
4. Exercise load A, cancel a save, save to B, reload each and delete the
   running slot. Its current state should survive in memory until the next
   save, load or exit. An actual restore replaces runtime bindings even on
   a same-slot reload. See the [save checklist](save-validation.md).

## Replace one feature at a time

| Existing implementation | Migration | Check before enabling |
| --- | --- | --- |
| Legacy wallet calls | Read [native accounts](sdk-reference.md#read-cash-and-shared-checking). Keep synthetic balances separate. | Never convert an old wallet into a native credit automatically. Check both actors and unavailable data. |
| Immediate debit and reward | Use a [checkout ledger](payment-api.md) and a persistent pending state in validation. | Cancel first. Confirm one payment and one delivery. Restart with a pending order and verify it stays locked. |
| Item selection by display name or bag model | Match [actor, slot, container and item](inventory-api.md). | Test two occupied bags and a refused route. Leave unrelated stacks intact. |
| Mesh preview as an interaction target | Register a [native model](native-archetypes.md) or select the supported stock crate. Bind behavior to the verified [entity](entities.md). | Test absence, wrong model, collision, cleanup and replacement serial. A renderer preview is useful for diagnosis only. |
| `vickimod_core_objects_v1` single-instance service | Assign each placement a stable nonzero key under one plugin namespace. Use `native_objects::entities()` and `WorldStream`. | Remove the old live instance first. Confirm the same model and a new serial after returning to the site. |
| Ad hoc ownership or loot flags | Use a [named site](entity-components.md) and keep its component state separate from the streamed placement. | Validate configuration fingerprints. Preserve claims across stream-out, cooldown and restart. |

When changing a scene, map old names, models and ownership explicitly.
Never clear a consumed flag because a model failed to load. Persist the
authored anchor and validated state. Recreate handles, serials, timers
based on live clocks and outstanding callback data within the new process.
Persist remaining cooldown duration when applicable.

## Verify and roll back

Run the [offline checks](sdk-readiness.md#offline-checks) and test the
old and new plugin against separate copies of the same save. Check the
normal Core build with experimental actions unavailable. Rehearse changes
to money, inventory or live props only in [managed validation](playground.md).
For rollback, close the game and restore the matching backup as a unit.
An older plugin may be unable to interpret newly saved component data.
