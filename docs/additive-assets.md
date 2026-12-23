# Additive assets in the Six SDK

The [asset catalog](../crates/six-sdk/src/assets.rs) lets a tool or plugin
prepare original textures, static meshes and plain labels under its own names.
Only the labels have a corresponding additive interface in VODKA today.
Textures and geometry remain in CPU memory. This experiment never changes a
stock texture, registers a native object, draws an overlay or writes a game
archive.

## Try the offline example

Run these commands from Six Mods with the workspace dependencies available.

```powershell
cargo run --locked --offline -p six-sdk --example additive_assets
cargo test --locked --offline -p six-sdk --lib assets::
```

The [parking sign](../crates/six-sdk/examples/additive_assets.rs) has four
vertices, two triangles and an original checkerboard. An item uses that
texture for both the sign and its icon. The example saves a site in memory
and verifies that the site cannot resolve while the texture provider is
absent. It then adds that provider, restores the same bytes and resolves
the item through the Six content record format. No game files are needed.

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
  checks buffer shape and index bounds. The author owns scale, winding,
  materials and geometric quality.
- Resolve the [content definition](world-loot.md) through `bind` after loading
  all providers and again after restoring a placement. Keep it dormant on
  missing references or a type mismatch. Save stable content IDs only.
  A valid binding does not imply that an item can enter a native inventory.
- Candidate stem hashes use lowercase JOAAT after replacing the period with
  an underscore. This catches ambiguous names such as `shop_a.item` and
  `shop.a_item`. These hashes must never be used as native handles.

## Additive label provider

`label_name("booth.title")` produces `MOD_BOOTH_TITLE`. The SDK limits the
result to 48 bytes to fit a Six content definition. Use a catalog containing
only the current plugin's offers when implementing the VODKA export.

```rust
use six_sdk::assets::{Asset, Catalog, Emit, Read, Reader};
use std::{ffi::c_void, sync::OnceLock};

static LABELS: OnceLock<(Catalog, Reader)> = OnceLock::new();

/// # Safety
/// VODKA supplies the collector, its context and a resident reader.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn vodka_labels_v1(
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

## Remaining rendering work

A native renderer still needs to upload textures and mesh buffers, manage
resource lifetimes, transform and draw the prop in the world, and verify
occlusion and cleanup. A true game object also needs a new streaming
identity, collision and gameplay bindings. The current VODKA model and
texture providers target existing resources and cannot supply those features.
