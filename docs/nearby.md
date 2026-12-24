# Nearby validation evidence

In [managed Playground](playground.md#managed-validation), read the latest
observations on a live frame. Use the same position and actor as the frame.

```rust
use vickimod_sdk::{loot::nearby, world::Frame};

fn inspect(frame: Frame) {
    if let Some(camera) = nearby::camera() {
        println!("Gameplay director at {camera:?}");
    }
    if let Some(rows) = nearby::observe(frame.position, u32::from(frame.actor)) {
        for row in rows {
            println!("{} {:?} {:?}", row.source, row.model, row.distance_m);
        }
    }
}
```

Both helpers are read-only. They require the managed copied profile,
economy tracing and a recognized game build. An older or inactive Core
returns no data. The gameplay director reports a local translation. Do not subtract it from world coordinates. It
does not report the direction of view or prove visibility.

## Interpreting observations

Core publishes up to eight rows. Ownership evidence takes priority
over script requests. A model is a hexadecimal string to preserve all
64 bits in clients that use floating-point numbers. A pickup definition
and an inventory item use separate registries.

| Source | Evidence |
|---|---|
| `carried_object` | The title reported an object carried by the active actor. Core samples the live model and position on the title thread. `has_inventory` means the game validated an inventory on that object. It gives no equipment slot or ownership of any particular stack. |
| `carried_other` | The first carried entity did not pass the object check. Coordinates remain unavailable. |
| `preview` | The owning script confirmed a pickup object within the last 750 ms. Coordinates and optional model are the creation arguments. Appearance and contents still require separate checks. |
| `pickup_request` | A script requested a pickup at the given coordinates. No proof of creation, persistence or collection. |
| `object_request` | A script requested an object with this model and position. It may have no loot behavior. |

The sampler runs approximately every half second. Samples expire in
1.5 seconds and are invalidated by context changes. Core keeps up to 48
recent requests for eight seconds, sorted for display within 30 metres.
`present` is null for requests, even when a nearby physical object has a
matching model. A preview can also appear in the request trace.

An empty result only means these sources supplied no recent observations.
This is not an enumeration of every object already loaded in the area.
No pointer or entity handle is exported. For verified stack targeting
use the [equipped inventory API](inventory-api.md).
