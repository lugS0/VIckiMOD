# VIckiMOD SDK reference

Use this page to find the public Rust entry points and the corresponding
binary interfaces. See [Getting started](sdk-getting-started.md) for a
buildable plugin, [compatibility](sdk-readiness.md) for availability and
[migration](sdk-migration.md) when upgrading an existing plugin.

## Startup

1. Build a Windows x64 `cdylib`. Follow the [Workshop entry point](../examples/vickimod-workshop/src/lib.rs)
   for deferred initialization. Keep the plugin loaded throughout the session.
2. Call [`abi::connect_core_from_plugin`](../crates/vickimod-sdk/src/abi.rs) with
   a function address inside your own module. It resolves `vickimod_core_api_v1`
   and checks `VICKIMOD_CORE_ABI_VERSION`. Stop on error.
3. Check [`Capabilities::detect()`](../crates/vickimod-sdk/src/capabilities.rs)
   after connecting. Choose a reduced feature set if a service is absent.
   Check each operation's actual result even after a positive probe.
4. Give `PluginVTableV1` a unique, stable, NUL-terminated name and live
   callback data. Use `register_plugin` for a stateless plugin. When a
   stateful plugin participates in synchronized saves, use the
   [save registration path](#save-callbacks) once instead.

The v7 tables use C layout and `extern "system"` callbacks. Keep owned
state in the allocating module. Copy borrowed input before returning.
Ensure callbacks cannot unwind across the module boundary. Treat the
module lifetime, the world lifetime and each entity's lifetime separately.

## Read the current frame

| Task | SDK entry point | Check |
| --- | --- | --- |
| Observe player and clock | [`world::Frame::read`](../crates/vickimod-sdk/src/world.rs) in `on_tick` | Discard stale actor data when the frame is absent. Campaign actors are 0 for Lucia and 1 for Jason. |
| Offer one action | [`world::Station::new` and `interact_with`](../crates/vickimod-sdk/src/world.rs) | Use a unique channel and one eligible target. Call `clear` when it changes or loses focus. |
| Observe submissions | [`interactions::read`](../crates/vickimod-sdk/src/interactions.rs) | Check for partial data. A submitted prompt still needs a visibility and input test. |
| Show a map footprint | [`native_map::MapArea`](native-map-areas.md) | Check the result of `show`, `replace` and `hide`. |
| Query optional feature plugins | [`features::services`](../crates/vickimod-sdk/src/features.rs) | Handle missing story, navigation and vehicle-label providers. |
| Read equipped contents | [`loot::discovery::resolve` and `Snapshot::carriers`](inventory-api.md) | Keep slot, container and item IDs. A missing contents list means unknown. |
| Inspect observed nearby objects | [`loot::nearby::observe`](nearby.md) | Coverage is limited to tracked objects. |

### Read cash and shared checking

Use [`accounts::resolve`](../crates/vickimod-sdk/src/accounts.rs) for the
game's native balances. Pass in the capabilities detected at initialization
and the current frame's actor. The first read can request a sample for
a later tick. Refresh the capabilities once services finish loading.

```rust
use vickimod_sdk::{accounts, capabilities::Capabilities};

fn balances(caps: &Capabilities, actor: u8) -> Option<(i64, i64)> {
    if actor > 1 || !caps.accounts {
        return None;
    }
    let s = (accounts::resolve()?.read)();
    if s.inventory == 0 || s.actor != u32::from(actor)
        || s.cash.ownership != accounts::CHARACTER
        || s.chequing.ownership != accounts::SHARED
        || s.cash.balance < 0 || s.chequing.balance < 0 {
        return None;
    }
    Some((s.cash.balance, s.chequing.balance))
}
```

Amounts are whole dollars. Keep zero balances visible. Treat a negative
value as unknown. Capacity and available space are observations. A native
transaction can still be refused. Savings ownership remains unverified.

## Save callbacks

Check [`save_events::requested()`](../crates/vickimod-sdk/src/save_events.rs)
before opening files. For synchronized gameplay require `synchronized()`
and `registration()`. The latter resolves `vickimod_core_save_plugin_v1`. Pass
the v7 table and both callbacks before the first load. Core copies the
table and disables its legacy slot-change callback for this registration.
If registration fails, disable the stateful feature.

| Callback | Do | Avoid |
| --- | --- | --- |
| Restore | Decode borrowed bytes immediately. Empty input means a new component. Validate schema and identity before replacing state. | Treating malformed nonempty input as a fresh character. |
| Snapshot | Capture a consistent state, encode one JSON value and synchronously emit it once. Return false on failure. | Disk I/O, long waits, game calls or a second write after commit. |
| Tick | Process restored state and rebuild runtime bindings. Keep subsequent changes in memory. | Saving on a tick, actor switch, deletion or shutdown. |

See [synchronized saves](save-validation.md#game-synchronized-saves) for
the shared limits and strict versus warning behavior.

## Native props and gameplay actions

Model registration runs on the host. Live entity, payment and inventory
writes require a [validation Core](sdk-readiness.md). The corresponding
SDK types and planners are usable offline.

| Task | Entry point | Required evidence |
| --- | --- | --- |
| Register a model | [VIcki `vicki_native_assets_v1`](https://github.com/lugS0/VIcki/blob/main/docs/native-streaming.md) | The provider uses a separate host opt-in. Check the exact model's status before requesting it. |
| Create a physical prop | [`native_objects::entities()`](../crates/vickimod-sdk/src/native_objects.rs) and [`entities::Entity`](entities.md) | Match the current owner, key, serial and model. Require `snapshot().live()`. |
| Stream multiple props | [`entities::WorldStream`](entities.md#persistent-world-streaming) | Tick once per update. Use `nearest` to select one actionable entity. Drain before discarding live bindings. |
| Attach access and rewards | [`entities::components::compile`](entity-components.md) | Validate the whole scene against an explicit model resolver. Recheck `Site::valid` and actor access. |
| Register a merchant | [`buckme::transaction_types`](merchant-validation.md) | A local receipt identity does not guarantee a custom phone label. |
| Request a native payment | [`payments::Checkout`](payment-api.md) | Keep one ledger. Poll the same order and consume its matched settlement once. For paid sites, let `Site::settle` consume it. |
| Deliver a bag | [`loot_spawn::world::physical::resolve`](../crates/vickimod-sdk/src/loot_spawn/world/physical.rs) | Check the new physical serial and the native inventory against the manifest. Handoff requires separate verification. |

Keep uncertain operations locked across saves. Never replay a pending
debit, delivery or inventory reward after a timeout. See the
[Workshop plugin](../examples/vickimod-workshop/) for a complete flow.
