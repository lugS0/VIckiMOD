# Additive assets in the VIckiMOD SDK

The [asset catalog](../crates/vickimod-sdk/src/assets.rs) lets a tool or plugin
prepare original textures, static meshes and plain labels under its own names.
Labels can use VIcki's additive label interface. The managed Playground
also has a validation-only path for drawing a static textured mesh through
VIcki's Direct3D 12 renderer. The experiment leaves stock resources and
game archives intact and has no overlay fallback.

## World objects belong to the game

Use the game's native creation and streaming paths for objects, vehicles,
props and pickups. For a stock model, request the model, create the entity
and verify its identity before attaching gameplay behavior. For a new model,
first register a distinct streaming entry and archetype as described
[below](#native-streaming-boundary). Let the game handle visibility, lighting,
collision and entity lifetime. Report an unsupported asset if registration
or creation fails.

Reserve direct DX12 drawing for UI and developer visualization. The
legacy Playground `spawncrate` command is a mesh preview. A successful draw or overlap query
cannot establish that a game entity exists. Never substitute a preview
for a failed native spawn.

## Try the offline example

Run these commands from VIckiMOD with the workspace dependencies available.

```powershell
cargo run --locked --offline -p vickimod-sdk --example additive_assets
cargo test --locked --offline -p vickimod-sdk --lib assets::
cargo test --locked --offline -p vickimod-playground --lib props::
```

The [parking sign](../crates/vickimod-sdk/examples/additive_assets.rs) has four
vertices, two triangles and an original checkerboard. An item uses that
texture for both the sign and its icon. The example saves a site in memory
and verifies that the site cannot resolve while the texture provider is
absent. It then adds that provider, restores the same bytes and resolves
the item through the VIckiMOD content record format. No game files are needed.

## Provider contract

- Create a catalog per tool or plugin. Pass known reserved JOAAT IDs to
  `Catalog::new`. There is no automatic stock catalog scan. A successful
  check covers only the supplied IDs and the packs in that catalog.
- Call `add("booth", ...)` with keys such as `booth.sign`. The namespace
  identifies the provider by convention. It does not authenticate the
  publisher. A wrong namespace, invalid asset, duplicate key, reserved
  hash or collision rejects the entire batch and preserves earlier entries.
  The catalog accepts at most 1,024 entries and 64 MiB of logical payload.
- Texture rows are tightly packed RGBA8, top row first, with straight alpha.
  Dimensions range from 1 through 4,096. Meshes contain finite position and
  UV values, a 16-bit triangle index list and a full texture key. Validation
  checks buffer shape and index bounds and rejects zero-area triangles.
  The author owns scale, winding, materials and geometric quality.
- Resolve the [content definition](world-loot.md) through `bind` after loading
  all providers and again after restoring a placement. Keep it dormant on
  missing references or a type mismatch. Save stable content IDs only.
  A valid binding does not imply that an item can enter a native inventory.
- Candidate stem hashes use lowercase JOAAT after replacing the period with
  an underscore. This catches ambiguous names such as `shop_a.item` and
  `shop.a_item`. These hashes must never be used as native handles.

### Temporary providers

`Catalog::mount` registers a nonempty batch under an unused namespace.
Retain the returned `Provider` handle until the last consumer stops using
it. `add` cannot extend a mounted namespace. Call `unmount(&provider)`
after the renderer confirms removal to release the names, hashes and
payload budget. A stale handle cannot unload a replacement or a namespace
in another catalog. Dropping the handle alone keeps the registration.
An item that uses a missing texture stays dormant until its next successful
binding. The local catalog cannot revoke data already copied by VIcki.

```rust
use vickimod_sdk::assets::{Asset, Catalog, Texture};

let mut catalog = Catalog::new([]);
let icon = Texture { width: 1, height: 1, rgba: vec![248, 166, 39, 255] };
let pack = catalog.mount("port", [("port.flag".into(), Asset::Texture(icon))]).unwrap();
assert!(catalog.texture("port.flag").is_ok());
assert!(catalog.unmount(&pack));
assert!(catalog.texture("port.flag").is_err());
```

## Additive label provider

`label_name("booth.title")` produces `MOD_BOOTH_TITLE`. The SDK limits the
result to 48 bytes to fit a VIckiMOD content definition. Use a catalog containing
only the current plugin's offers when implementing the VIcki export.

```rust
use vickimod_sdk::assets::{Asset, Catalog, Emit, Read, Reader};
use std::{ffi::c_void, sync::OnceLock};

static LABELS: OnceLock<(Catalog, Reader)> = OnceLock::new();

/// # Safety
/// VIcki supplies the collector, its context and a resident reader.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vicki_labels_v1(
    ctx: *mut c_void, emit: Emit, read: Read,
) -> bool {
    let mut catalog = Catalog::new([]);
    let title = Asset::Label("Parking pass".into());
    if catalog.add("booth", [("booth.title".into(), title)]).is_err() {
        return false;
    }
    let Some(reader) = (unsafe { catalog.offer_labels(ctx, emit, read) }) else {
        return false;
    };
    LABELS.set((catalog, reader)).is_ok()
}

fn available_after_startup() -> bool {
    LABELS.get().is_some_and(|(c, r)| r.matches(c, "MOD_BOOTH_TITLE"))
}
```

The host decides whether to accept the complete batch. The reader checks
the shared mod catalog after startup. A successful read cannot prove that
the game requested the label or displayed it. The game searches its own
tables first. The offline ABI test supplies local collector callbacks.

## World prop validation

The [Playground scene](../plugins/vickimod-playground/src/props.rs) queries
the optional `world_props` v1 service. Use the managed validation launcher
with `VICKIMOD_PLAYGROUND_AUTOMATION=1`, `VICKIMOD_CORE_SAVE_PROFILE=7d` and
`VICKI_WORLD_PROPS=1`. A missing service disables the test.

1. Stand still outside in free roam facing clear ground. Request
   `spawncrate` for one case or `spawncrates` for a pair. The
   [original case](../plugins/vickimod-playground/src/props/crate_mesh.rs)
   uses `vickimod_playground.crate` and a 256 × 256 RGBA8 atlas named
   `vickimod_playground.crate_skin`. The scene centre is 3.5 m ahead. The pair
   stands 2.08 m apart with separate orientations and surface samples.
   Check `ground` after submission. Only `native` means every base obtained
   a nearby height and upward normal from the game. A missing service, steep
   slope, distant level or failed query uses `estimated` for the whole scene,
   0.95 m below the player origin. Ground sampling checks the base centre
   and cannot detect obstructions, steps or overhangs across its footprint.
2. Read `diagnostics.props`. The `drawn` state requires a matching serial,
   at least one recorded dispatch and a depth mode of 1 or 2. Request
   `inspectcrate` to record that observation. A dispatch does not prove
   any pixels passed depth. Compare captures from two angles and with a
   nearer object between camera and case to check position and occlusion.
3. Compare `instances` with the capture. Approach within 1.6 m of a case
   and use Loot to inspect the nearest one. The `nearest` and `selected`
   fields use zero-based indices. Inspecting the whole batch over MCP
   leaves `selected` alone. Check `distance_m` and `overlap` to distinguish
   a point inside the oriented volume from one outside it.
4. Request `clearcrate`. Verify `removed` and take another capture. The
   client checks that the host slot is empty before unloading the catalog.
   A failed cleanup blocks further spawns until removal is confirmed.

One scene lasts at most 60 seconds. A world reset, change of actor,
mission, interior, vehicle, loss of frame data or travel beyond 30 m
ends the preview. A short host timeout protects against missed updates.
There are no save records, inventory contents or physical pickup handles
for this visual probe. The inspection trigger does not block movement.

### Batching and surface alignment

[Scene transforms](../crates/vickimod-sdk/src/assets/scene.rs) use metres and
Z-up surface normals. `Instance::on_surface` projects the heading onto the
local surface. `Instance::point` and `distance_to_box` use the same basis
as the mesh. `batch` bakes several placements of one model into a single
local mesh. Submit it at the chosen origin with zero heading. The managed
pass accepts up to 1,024 vertices and 512 triangles within 5 m of the
origin on each axis, UVs in [0,1], and one opaque atlas up to 256 × 256.
Each pixel competes against both the game depth buffer and other faces
in this batch. Crossing the near plane with any vertex can hide the whole
batch. The fixed directional light and sky fill approximate daylight.
They do not track the game's lights or shadows.

### Native streaming boundary

Use [native prop registration](https://github.com/lugS0/VIcki/blob/main/docs/native-streaming.md)
for new physical objects. The existing [replacement hook](https://github.com/lugS0/VIcki/blob/main/apps/larp/src/mods/assets/stream.rs)
uses a stock collection handle and cannot allocate an independent model.
The preview renderer draws diagnostic meshes only.

On the supported Windows adapter a trusted provider can supply independent
`.zdr` and `.ztyp` pairs through `vicki_native_assets_v1` when
`VICKI_NATIVE_ASSETS=1` is set. Check `vicki_native_asset_status_v1` for
the exact model. The [native archetype experiment](native-archetypes.md)
and [Workshop recipe](../examples/vickimod-workshop/NATIVE.md) show authoring
and verification.

For live instances in a validation profile, resolve
[`native_objects::entities()`](entities.md). RAGE handles rendering and
collision for the actual objects. Verify each creation and removal
independently. The custom type stays resident for the process lifetime.
