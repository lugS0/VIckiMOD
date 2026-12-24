# Six SDK compatibility

Build native plugins for Windows x64. Use the SDK, Core and examples from
the same revision. The Rust API can change independently of the binary
interface. Native economy validation currently targets game build 1.0.2.1.
The Linux x64 release tools prepare data for plugins. They do not provide a
native Linux Core ABI.

| Interface | Status | What a plugin should do |
| --- | --- | --- |
| [Core and plugin tables](../crates/six-sdk/src/abi.rs) | Stable x64 ABI 7 | Connect through `six_core_api_v1`, require ABI 7 and stop on mismatch. Preserve callback layouts. |
| [Game saves](save-validation.md) | Host dependent | Check host capabilities. Keep live changes in memory until a game save. Handle missing services or an older host explicitly. |
| [Native map](native-map-areas.md) and [station input](phase-7.md) | Optional | Check availability and actual input. A submitted marker alone proves neither visibility nor interaction. |
| [Accounts](native-economy.md) and [inventory](inventory-api.md) | Experimental observations | Treat missing samples as unavailable. Resolve the active actor, container and current stack again before any action. |
| [Checkout](payment-api.md) and [world loot](world-loot.md) | Experimental writes | Use the copied validation profile. Require a confirmed receipt before delivery. Keep uncertain results unresolved across reloads. |
| [Additive assets](additive-assets.md) | Experimental managed renderer and optional labels | Check provider conflicts and availability. The validation crate uses an optional VODKA D3D12 service with scene depth. Native object bindings are still open. |
| [Playground](playground.md), [nearby observations](nearby.md) and the [permit example](../examples/payment-permit/) | Developer tools | Leave these out of player packages. Use synthetic events or an isolated validation profile. |

Resolve versioned extensions independently. A successful connection to
Core v7 does not guarantee that a particular extension is present or that
its write gates are open. Disable the dependent feature when unavailable.

## Offline checks

With the [build prerequisites](building.md) and cached dependencies, run
these commands from the Six Mods checkout in PowerShell.

```powershell
$env:CARGO_NET_OFFLINE = 'true'
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --manifest-path examples/payment-permit/Cargo.toml
cargo run --locked -p six-sdk --example additive_assets
cargo build --locked -p six-core -p six-interiors -p six-properties
cargo test --locked -p six-core --test save_events -- --ignored --exact native_handoff
cargo check --locked --target x86_64-unknown-linux-musl -p six-catalog -p six-vehicles --bins
python -I -B tools/test_build_interior_catalog.py
python -I -B -m unittest discover -s scripts
```

The workspace suite checks [v7 offsets and sizes](../crates/six-sdk/tests/abi_v7.rs)
and compiles the Rust examples in the linked SDK guides. The payment
example uses a separate Cargo workspace. The DLL handoff test loads debug
builds in disposable child processes with synthetic host services.
Packaging fixtures exercise the reviewed file lists with developer binaries
present alongside player files.

Before distribution, [rehearse the release](releasing.md) with actual
archives, run the Linux tools on Linux, and test in-game. Verify visible
prompts, collection, transaction history and save restoration independently.
Compiling a guide or accepting a command cannot establish those outcomes.
