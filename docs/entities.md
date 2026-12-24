# Managed native entities

Use the [native asset provider](native-archetypes.md) to register a prop model.
Use Six Core's separate `six_core_entities_v1` service to create physical
instances. The first adapter supports Windows managed Playground sessions
on the tested game version. It can create the stock test crate and registered
prop models. It does not manage vehicles, pedestrians or arbitrary world
entities. Keep the original single-object API for existing clients.

## Give each placement an identity

Pick a stable nonzero namespace for your plugin and a distinct nonzero key
for each placement. A key can be reused across different namespaces. The
namespace coordinates trusted plugins. It cannot isolate hostile code.
Eight keyed slots are shared across plugins. The original object service
has a separate slot.

```rust
use six_sdk::{entities::{Entity, Placement, nearest}, math::Vec3, native_objects};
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
interaction. [Playground's example](../plugins/six-playground/src/entities.rs)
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
  leaves the area. Use explicit nearby activation for saved placements.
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

## Validation results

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
