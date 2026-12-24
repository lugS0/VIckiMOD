# VIckiMOD SDK support matrix

Use [Getting started](sdk-getting-started.md) to build a first plugin.
For existing code, see [migration](sdk-migration.md) and the
[API reference](sdk-reference.md).

Build native plugins for Windows x64. Use the SDK, Core and examples from
the same revision. The Rust API can change independently of the binary
interface. Native economy validation currently targets game build 1.0.2.1.
The Linux x64 release tools prepare data for plugins. They do not provide a
native Linux Core ABI.

## Choose a target

This describes the source tree. An older release can expose fewer
extensions. **Only the Core v7 binary layout is treated as stable here.**
Rust helper signatures, host services, game adapters and saved component
formats have their own compatibility rules.

| Interface | Availability | What a plugin should do |
| --- | --- | --- |
| [Core and plugin tables](../crates/vickimod-sdk/src/abi.rs) | Windows x64 ABI 7 | Connect through `vickimod_core_api_v1`. Require ABI 7 and preserve callback layouts. |
| [Capabilities](../crates/vickimod-sdk/src/capabilities.rs), [frame and station helpers](../crates/vickimod-sdk/src/world.rs) | SDK helpers | Probe after connecting to Core. Check fresh frame data before exposing an action. |
| [Game saves](save-validation.md) | Optional VIcki and Core integration | Register before the first load. Keep changes in memory until the game saves. |
| [Native map](native-map-areas.md) and [interaction observations](phase-7.md#evidence-rules) | Optional Core services | Check visibility and input separately. |
| [Accounts](native-economy.md), [inventory](inventory-api.md) and payment observations | Experimental reads | Check ownership and completeness. A resolved service can return unavailable data. |
| [Native model registration](native-archetypes.md) | Experimental VIcki opt-in | Use trusted, uniquely named prop pairs and `VICKI_NATIVE_ASSETS=1`. Confirm the exact model's status. |
| [Named sites](entity-components.md), placement plans and [asset catalogs](additive-assets.md) | Offline SDK logic | Validate data and model names. Compilation creates a plan without placing a game entity. |
| [Live prop instances and streaming](entities.md) | Validation Core only | Use stock test or registered models. Match key, serial, model and pose. |
| [Checkout](payment-api.md), inventory writes and [physical loot](world-loot.md) | Validation Core only | Use a copied profile. Verify the receipt before delivery and retain uncertain outcomes across reloads. |
| [Playground and MCP](playground.md), [Workshop](../examples/vickimod-workshop/) and [permit example](../examples/payment-permit/) | Developer examples and tools | Exclude from player packages. Use synthetic events or an isolated validation profile. |

Resolve versioned extensions independently. A successful connection to
Core v7 does not guarantee that a particular extension is present or that
its write gates are open. Disable the dependent feature when unavailable.

### Interpret capability flags

`Capabilities::detect()` inspects a resident Core without loading a DLL
or requesting a game action. It returns all false without a compatible
Core. Probe after connecting or when optional services become available.
Cache the result for diagnostics and resolve the typed service for use.

| Flags | What they establish |
| --- | --- |
| `core`, `save_events` | ABI 7 is resident. The second flag also requires a requested save handoff and its registration export. Check registration success separately. |
| `interactions`, `map_areas`, `map_updates` | The interaction read, area creation and area update entry points respectively. |
| `native_assets`, `entities` | The host model-status query and the keyed Core entity service respectively. Query each model and each instance separately. |
| `accounts`, `buckme`, `payments` | Account, posting and debit observations. `payments` alone cannot authorize checkout. |
| `cash`, `buckme_requests`, `transaction_types` | Cash service, checking requests and local merchant registration. Each operation can still be refused. |
| `inventory`, `discovery`, `content`, `physical_loot` | Loot observations, inventory rows, the content registry and physical pickup service respectively. Verify completeness and ownership at use time. |
| `bag_trials` | Both the BagsV3 and DirectV2 trial services resolve. Reading discovery rows alone requires neither trial service. |

## Build and runtime gates

The normal Core build excludes experimental write access. The separate
`vickimod-core/validation` Cargo feature enables validation code. The runtime
still checks the profile, supported game adapter, service settings and
current player state. Use the [managed controller](https://github.com/lugS0/VIcki/blob/main/docs/playground-mcp.md)
to build and stage the validation copy. A process environment flag cannot
enable these experiments in a normal Core binary.

In player builds, the getters for `vickimod_core_cash_v1`,
`vickimod_core_buckme_requests_v1`, `vickimod_core_loot_bags_v3`,
`vickimod_core_loot_direct_v2`, `vickimod_core_loot_trial_v1` and
`vickimod_core_loot_world_v1` return null. Use the typed resolver even when
a symbol exists. Account and inventory reads use separate services.

Keep production artifacts separate. Build the player package with
[the public builder](building.md#run-the-release-checks) and inspect the
archive and checksums. Never distribute a validation Core, a copied save,
generated test assets, a local bridge or its credentials with a mod.

## Offline checks

With the [build prerequisites](building.md) and cached dependencies, run
these commands from the VIckiMOD checkout in PowerShell.

```powershell
$env:CARGO_NET_OFFLINE = 'true'
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked -p vickimod-sdk --doc
cargo test --locked --manifest-path examples/payment-permit/Cargo.toml
cargo test --locked --manifest-path examples/vickimod-workshop/Cargo.toml
cargo run --locked -p vickimod-sdk --example additive_assets
cargo build --locked -p vickimod-core -p vickimod-interiors -p vickimod-properties
cargo test --locked -p vickimod-core --test save_events -- --ignored --exact native_handoff
cargo check --locked --target x86_64-unknown-linux-musl -p vickimod-catalog -p vickimod-vehicles --bins
python -I -B tools/test_build_interior_catalog.py
python -I -B -m unittest discover -s scripts
```

The workspace suite checks [v7 offsets and sizes](../crates/vickimod-sdk/tests/abi_v7.rs)
and compiles the Rust examples in the linked SDK guides. The two
standalone examples have separate Cargo workspaces. The DLL handoff test loads debug
builds in disposable child processes with synthetic host services.
Packaging fixtures exercise the reviewed file lists with developer binaries
present alongside player files.

Before distribution, [rehearse the release](releasing.md) with actual
archives, run the Linux tools on Linux, and test in-game. Verify visible
prompts, collection, transaction history and save restoration independently.
Compiling a guide or accepting a command cannot establish those outcomes.
