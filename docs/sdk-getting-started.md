# Build a VIckiMOD gameplay plugin

Start with the [Workshop example](../examples/vickimod-workshop/). It is an
independent Rust project that depends on the public VIckiMOD SDK. You can
build and test it without starting the game. Running its interactions
requires a separate validation installation.

For a plugin that only needs host services or asset registration, start
with the [VIcki Modding API](https://github.com/lugS0/VIcki/blob/main/docs/modding-api.md).
For a gameplay plugin, use the [support matrix](sdk-readiness.md) to check
each required service before choosing a deployment target.

## Build the example

Use Windows x64, the MSVC and Windows SDK tools, and the [pinned Rust
toolchain](../rust-toolchain.toml). From the VIckiMOD repository root,
run the following in Developer PowerShell.

```powershell
$example = 'examples/vickimod-workshop/Cargo.toml'
cargo fetch --locked --manifest-path $example
cargo test --offline --locked --manifest-path $example
cargo build --offline --locked --release --manifest-path $example
```

Skip the fetch if dependencies are already cached. Workshop has its own
lockfile and workspace. With Cargo's default output location the build
produces `examples/vickimod-workshop/target/release/vickimod_workshop.dll`. Use
`cargo metadata --no-deps --format-version 1 --manifest-path $example`
to check `target_directory` if you use a shared build cache.

Read the [plugin entry point](../examples/vickimod-workshop/src/host.rs) and
follow its initialization, tick and save callbacks. Look for four boundaries.

1. Connect to Core and check ABI 7. Resolve optional services separately.
2. Read a fresh frame. Offer one prompt for the nearest eligible prop.
3. Require explicit approval and a matched settlement before granting
   ownership. The owner can then claim one bag with a separate interaction.
4. Keep the ownership and delivery state in memory. Hand it to Core when
   the game saves. Rebuild live bindings on restore.

## Start your own plugin

Use a unique lowercase filename, plugin ID, UI channel and entity
namespace. Start with one read-only feature. This helper runs from a
registered tick and returns an actor and position when the frame is usable.

```rust
use vickimod_sdk::{abi::{GameClockSnapshot, VickiModCoreApiV1}, math::Vec3, world::Frame};

fn location(api: &VickiModCoreApiV1, clock: GameClockSnapshot) -> Option<(u8, Vec3)> {
    let frame = Frame::read(api, clock)?;
    if frame.clock_paused || frame.mission {
        return None;
    }
    Some((frame.actor, frame.position))
}
```

When a sample is unavailable, clear the previous prompt and skip that
tick. Recheck the actor before using any cached ownership or inventory.
Keep file I/O and expensive initialization outside tick callbacks.

For a sibling project, point the dependency at your checkout. Adjust the
relative path to match your project and record the VIckiMOD commit you
tested. Check the library and example licenses before distributing a fork.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
vickimod-sdk = { path = "../vickimod/crates/vickimod-sdk" }
```

Build the plugin as a Windows DLL. Stage a copy with the `.asi` extension
alongside the matching `vickimod_core.dll` in an isolated mods folder. Keep
only one loadable copy and enable native mods for that test. Restart
after changes. Check `vickimod/logs/vickimod_core.log` under that folder for
registration and version errors.

## Test the full interaction

Workshop uses experimental native writes. Use a backed-up copy with a
[managed validation build](playground.md#validation-and-tooling). A
normal player Core cannot run this exercise. Follow the
[example instructions](../examples/vickimod-workshop/) for its flags and
fixture. Set `VICKIMOD_WORKSHOP=1` for the validation process. Start with
`VICKIMOD_WORKSHOP_STOCK=1` to use the stock test crate. For the custom
`vickimod_workshop_counter`, follow the [native asset guide](../examples/vickimod-workshop/NATIVE.md)
and enable `VICKI_NATIVE_ASSETS=1` with stock mode off. Keep the same
model for the life of this save.

Test a cancellation first. Approving the pass spends **$1 from the
copied game's checking account**. Check the debit, the owner, the
physical bag and its contents separately. Save through the game, reload
and verify that the site cannot charge the owner or issue the bag twice.
Stop if any receipt is uncertain. Keep the validation DLLs and generated
assets out of player packages.

Continue with the [API reference](sdk-reference.md), [named prop
sites](entity-components.md) and [migration guide](sdk-migration.md).
