# Managed native entities

For JSON scenes with per-character access, purchases and a one-shot
bag, see [Named prop sites](entity-components.md).

Use the [native asset provider](native-archetypes.md) to register a prop model.
Use VIckiMOD Core's separate `vickimod_core_entities_v1` service to create physical
instances. The first adapter requires a [validation Core](sdk-readiness.md#build-and-runtime-gates)
in a managed Windows profile on the tested game version. It can create the stock test crate and registered
prop models. It does not manage vehicles, pedestrians or arbitrary world
entities. Keep the original single-object API for existing clients.

## Give each placement an identity

Pick a stable nonzero namespace for your plugin and a distinct nonzero key
for each placement. A key can be reused across different namespaces. The
namespace coordinates trusted plugins. It cannot isolate hostile code.
Eight keyed slots are shared across plugins. The original object service
has a separate slot.

```rust
use vickimod_sdk::{entities::{Entity, Placement, nearest}, math::Vec3, native_objects};
use std::time::Duration;

const OWNER: u64 = 0x676172616765;
fn create_case(key: u64, model: u64, point: Vec3) -> Option<Entity> {
    let service = native_objects::entities()?;
    let mut case = Entity::new(OWNER, Placement {
        key, model, point, heading: 0., frozen: true, radius: 3.,
        respawn_ms: Some(60_000), consumed: false, cooldown_ms: 0,
    })?;
    case.spawn(service).then_some(case)
}

fn tick(cases: &mut [Entity], active_time: Duration, player: Vec3) -> Option<u64> {
    let service = native_objects::entities()?;
    for case in cases.iter_mut() {
        case.poll(service, active_time);
    }
    nearest(player, cases.iter()).map(|case| case.placement().key)
}
```

Place a case on clear ground 2–8 m away in outdoor free roam. Poll all
instances once per tick, including pending removals. A successful request
means Core queued work. Check `snapshot().live()` before use. Core checks
the model and script owner and reads back the pose. A new spawn receives
a fresh serial even at the same key. An uncertain receipt blocks reuse.
Never retry a reward or guess a native handle.

## Bind an interaction

Use the selected key to choose a label and action. Pass the verified
position to `world::Station` and call `interact_with` only on the selected
station. Clear the old station when the winner changes or input becomes
unavailable. Distance ties favor the lower key. A radius of zero disables
interaction. [Playground's example](../plugins/vickimod-playground/src/entities.rs)
binds two case models to separate inspection counters.

## Save and restore

- Keep the live `Entity` in memory. Store `placement()` through your game
  save component only. Check restored keys, models and policies against
  your definitions before calling `Entity::new`. Discard old bindings on
  confirmed load. A character change or deleting the running save does
  not replace the world.
- `transform` changes position, heading and freeze state after native
  verification. `remove` retires an instance and preserves the placement.
  Temporary instances also retire after 55 seconds or when the player
  leaves the area. Use explicit nearby activation or opt into streaming.
- `consume` reserves the placement immediately. Confirm `REMOVED` before
  applying any effect. Rewards and transaction handling belong to the mod.
  With `respawn_ms: None`, consumption is permanent. Otherwise, pass only
  active gameplay time to `poll`. Remaining cooldown survives saves.
  Check `available()` and explicitly call `spawn` when appropriate.
  Restoring a consumed placement alone never recreates an object.

Use the Playground MCP suite `entity_pair` to exercise simultaneous props,
individual inspections, movement, consumption, cooldown and cleanup. For a
save test use `spawnpair`, `keeppair`, `inspectleft`, `consumeleft` and
`removepair`. Let the game save, then restore nearby with `restorepair`.
The right case should be present by itself. After the cooldown, use
`respawnleft`, `removepair` and `forgetpair`. Only a subsequent game save
persists that final cleanup.

## Persistent world streaming

Use `WorldStream` to manage a collection of placements from one namespace.
Construct it once when the game loads the plugin's save component. Pass
each eligible frame to `tick` and capture the placements when the game
saves. The stream automatically retires distant instances and recreates
eligible ones, including consumed props whose cooldowns have finished.
The plugin still owns the interaction and any rewards.

```rust
use vickimod_sdk::{entities::{WorldStream, Placement, nearest}, math::Vec3, native_objects};
use std::time::Duration;

fn load(plans: Vec<Placement>) -> Option<WorldStream> {
    // Validate model and key choices against your plugin's catalog first.
    WorldStream::new(0x676172616765, plans)
}

fn update(world: &mut WorldStream, player: Option<Vec3>, elapsed: Duration) -> Option<u64> {
    let api = native_objects::entities()?;
    world.tick(api, player, elapsed);
    nearest(player?, world.entities()).map(|entity| entity.placement().key)
}

fn save(world: &WorldStream) -> Vec<Placement> {
    world.placements().collect()
}
```

Use `world.get_mut(key)` to reach a specific entity. A confirmed removal
remains observable for at least one tick, including a zero-length cooldown.
Use `consume` for a depletion event. Simply removing an available instance
allows streaming to recreate it. To disable streaming, switch to calling
`world.poll(api, elapsed, true)` until all entities are inactive. Keep
uncertain receipts isolated. Never infer successful cleanup from a timeout.

| Condition | Automatic behavior |
| --- | --- |
| Eligible placement 2–8 m away horizontally, within 2 m vertically | Admit the nearest candidate, breaking ties by key. |
| Already live, outside the activation zone | Keep until over 12 m away or more than 4 m above or below. |
| Live and nearby | Renew the lease every 15 seconds without moving or replacing the prop. |
| No eligible player position | Poll existing receipts and suspend spawning and renewal. Core's 55-second safety timeout still applies. |
| Cooldown | Advance by the supplied active gameplay duration, including time away. Pass zero while paused. |
| Many nearby plans | Share eight Core slots across mods. Attempt at most one spawn every 200 ms per stream. Back off refused requests for two seconds. |

In Playground, run the `streaming` MCP suite for a temporary test. To keep
the demo active across a reload, use `spawnpair`, `keeppair`, then
`streampair` and wait for the game to save. Only opted-in placements
activate automatically after a load. The demo waits for four consecutive
seconds of eligible outdoor play on foot after a restore. This filters out
brief on-foot samples while the vehicle loads. Check `settling_ms` in
`playground_entities` for the remaining wait. Use `stopstream` to retire
instances and `forgetpair` to clear the retained plans. Wait for a game
save to persist cleanup.

## Validation results

The opt-in streaming test unloaded both cases beyond 12 m. On the return
trip only the closer case activated. It kept the same serial at about
10 m, and the second case joined it when the player returned to the
starting point. Both kept their serials past the original 55-second
timeout. After an autosave and restart, the cases stayed dormant in the
vehicle and reappeared on foot, including the edited pose. The automatic
cooldown check observed a fresh serial on the consumed case and the
original serial on its neighbour. The manual suite also passed after
streaming was disabled.

On Windows, MCP verified two simultaneous registered models. Moving the
flight case 0.65 m and rotating it 30 degrees left the supply case at its
original pose. Removing and restoring the pair during the four-second
cooldown kept the flight case absent. A full process restart from a game
autosave also restored only the supply case. Explicit respawn returned
the flight case at the moved pose.

The original single-object service then created a third prop using the
same model as the flight case. Both keyed cases remained available for
inspection after that third prop was removed. MCP checked the selected
interaction channel and label. Manual input and on-screen prompt visibility
still need a player check. The eight-slot capacity was tested offline.
