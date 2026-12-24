# Build and test VIckiMOD

Use Windows x64, the MSVC x64 C++ build tools and Windows SDK, rustup and Python 3.11 or newer. Work from the `main` branch. [rust-toolchain.toml](../rust-toolchain.toml) pins the Rust toolchain. [Cargo.lock](../Cargo.lock) pins dependencies. The normal build and test suite runs without the game, a VIcki checkout, a live installation or any downloaded mod packs.

For your own plugin, follow [Getting started](sdk-getting-started.md).
The [Workshop](../examples/vickimod-workshop/) and [payment permit](../examples/payment-permit/)
examples have separate workspaces. Run their tests independently.
Use `cargo test --locked -p vickimod-sdk --doc` to check the SDK guide examples.

Build player packages with the default Core features. The
[`vickimod-core/validation` feature](sdk-readiness.md#build-and-runtime-gates)
is reserved for copied profiles. The [Playground controller](playground.md#validation-and-tooling)
uses a separate target directory. Never stage a validation DLL for players.

## Run the release checks

```powershell
rustup target add x86_64-unknown-linux-musl
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
python -I -B tools/test_build_interior_catalog.py
python -I -B -m unittest discover -s scripts
python -I -B scripts/build_public.py
```

The last command builds a fresh release target and writes Core and nine plugin ZIPs, the combined ZIP, checksums, release notes, `vickimod-index.json` and `vicki-mod.json` (both unsigned) in `dist/preview/`. The manifest covers VIckiMOD Core, VIckiMOD Vehicles and VIckiMOD Interiors. It pins that exact ZIP and both platform builds of the vehicle importer and catalog generator. The builder uses Rust’s bundled linker and the musl target for Linux x64. Placement corrections are compiled into VIckiMOD Catalog. No game files are needed. Keep the manifest beside its matching ZIP for launcher review. See [release rehearsal and signing](releasing.md#rehearse-locally).

For manual setup, verify the checksum, extract the archive and follow [installation](installation.md). An offline build needs the pinned toolchain and cached dependencies. Use `cargo fetch --locked` while connected, then set `$env:CARGO_NET_OFFLINE = 'true'` if needed.

## Check the Windows host integration

VIckiMOD Core and the Windows Vehicles plugin use the [bundled VIcki host API](../crates/vicki-mod-api). The SDK and both standalone examples build without a second checkout. Cache dependencies with `cargo fetch --locked` before working offline. When updating the ABI, copy the complete `crates/vicki-mod-api/src` directory from the matching VIcki revision and test both projects together.

See [save validation](save-validation.md) to exercise VIckiMOD Core, Interiors and Properties together with synthetic VIcki events.

### VIckiMOD Vehicles

Run `cargo test --locked -p vickimod-vehicles --lib host::tests::host_profiles` on Windows. The [test](../plugins/vickimod-vehicles/src/host/tests.rs) uses a fresh process for each profile to cover a legacy loader, missing services, defaults, custom switches, invalid input and all providers off. It verifies provider selection, subscription and offer counts without game assets.

For a real [host v1](https://github.com/lugS0/VIcki/blob/main/docs/mod-host.md) check, compare the same import on an isolated installation before and after applying [provider settings](07-optional-plugins.md#vicki-provider-settings). Inspect a known label and a control, both model detail levels and texture appearance. Verify that a VIckiMOD prompt still shows the configured display name with `game_text` off. The [host entry point](../plugins/vickimod-vehicles/src/host.rs) reads the switches once before VIcki discovers providers. Its callbacks report diagnostics only. VIckiMOD Core registers the display-name lookup independently.

## Build and check the vehicle importer

The standalone `vickimod-logos` importer runs on Windows and Linux x64. Both use the same Rust archive reader, patch decoder, texture checks and catalog writer. The game's plugin entry points and file handle callbacks are Windows-only. The current launcher uses the host's importer for new installs and repairs. Older packages without the Linux importer allow verified reuse on Linux.

On Windows, build the two release executables with the pinned toolchain. Use the musl target for a self-contained Linux executable. Cargo may report that it skipped the `cdylib` on this target because the Windows plugin and CLI share a package.

~~~powershell
rustup target add x86_64-unknown-linux-musl
cargo build --release --locked -p vickimod-vehicles --bin vickimod-logos
cargo build --release --locked -p vickimod-vehicles --bin vickimod-logos --target x86_64-unknown-linux-musl --config 'target.x86_64-unknown-linux-musl.linker="rust-lld"'
~~~

On Linux x64, the native build command is `cargo build --release --locked -p vickimod-vehicles --bin vickimod-logos`. For a normal import, see [full v1.7 import](07-optional-plugins.md#full-v17-import-without-driving).

### Verify output and compare generation times

Run the [local check](../scripts/check_vehicle_import.py) on each host with the same stock game build, v1.7 ZIP and optional names list. This check works with Python 3.10 or newer and needs about 3.1 GiB free under `target/`. The standalone importer itself needs no Python.

~~~powershell
python -I -B scripts/check_vehicle_import.py --importer target/release/vickimod-logos.exe --game-dir $Game --logos-zip $ReleaseZip --names $VehicleListMarkdown
~~~

~~~sh
python3 -I -B scripts/check_vehicle_import.py --importer target/x86_64-unknown-linux-musl/release/vickimod-logos --game-dir "$game" --logos-zip "$release_zip" --names "$vehicle_list"
~~~

For a native Linux build use `target/release/vickimod-logos`. Omit `--names` on both hosts to check the second supported inventory. The check times process startup through the last write and exit. It then hashes each output, includes the credits from the ZIP as the launcher does, and checks the file count, byte total and sorted SHA-256 list against the reviewed inventory. The temporary profile is removed after the check.

Run one import at a time. Record whether Linux is using local storage or a Windows drive mounted in WSL. Reading the large archives across that filesystem boundary can substantially affect the result.

## Developer staging

For work on a plugin, stage into an empty, disposable folder. The staging script removes unselected managed ASIs and replaces files at its destination. Its default selection is Interiors and Properties. Public packages keep all nine plugins in `optional/`.

```powershell
cargo build --locked --release --workspace
.\scripts\stage-mods.ps1 -SkipBuild -TargetModsDir 'target\review\mods' -Plugins @('vickimod_interiors','vickimod_vehicles')
```

The [SDK](../crates/vickimod-sdk/src/abi.rs) and [core](../crates/vickimod-core/src/host.rs) share ABI v7. The optional [feature services](../crates/vickimod-sdk/src/features.rs) are a separate interface. Build the entire workspace together when either interface changes.

## Local catalog tests

Build VIckiMOD Catalog in release mode. It scans local archives in parallel and merges records in archive order to preserve placement IDs. Use `--jobs 4` to match the launcher. For synthetic records, pass `--summary-json FILE` in place of `--game-dir`. The optional `--start` and `--limit` flags restrict diagnostic scans to a byte window. Keep partial catalogs separate from playable installs.

```powershell
cargo build --locked --release -p vickimod-catalog
.\target\release\vickimod-catalog.exe generate --game-dir $Game --jobs 4 --out catalog/generated/interiors_catalog.json
cargo test --locked -p vickimod-interiors generated_catalog_ -- --ignored
```

To refresh an older catalog while preserving placement IDs, use a separate output and review it before replacing a working profile.

```powershell
.\target\release\vickimod-catalog.exe generate --enrich-existing catalog/generated/interiors_catalog.json --refresh-locations "$Game\common.rpf" --out target/refreshed/interiors_catalog.json
```

### Compare the native and reference generators

The [Python implementation](../tools/build_interior_catalog.py) remains a development reference. For this check only, supply a trusted local copy of the [Mandy tools](https://github.com/bogusz58/mandy/tree/19d5f83cd5e22408f4fc7b010428889e1422fde8/tools). The comparison runs each generator separately on the same archives with the same worker count. It includes process startup, generation and writing both reports, then compares every JSON value and list position without a numeric tolerance. Formatting and object key order are ignored. Outputs stay in a temporary folder.

```powershell
python -I -B scripts/compare_catalog.py --game-dir $Game --mandy-tools-dir $MandyTools --jobs 4
```

Repeat with `--rust-first` to check for differences from filesystem caching. The scanner follows the RPF9 resource and placement formats documented by Mandy in `world_index.py`, `world_census.py`, `world_archetypes.py` and `world_interior_names.py` (GPL-3.0). Its implementation is in [vickimod-interior-catalog](../crates/vickimod-interior-catalog/src/).

Keep changes to individual locations in `catalog/overrides/`. The generated catalog, review list, local vehicle imports, caches and saves stay out of Git. The broader ignored tests need particular local files and game versions. Run only the tests for which you have the matching inputs.

## Existing local and private bundles

The older [repacker](../scripts/pack_vickimod.py) consumes a previously staged `dist/` inventory and per-file `SHA256SUMS.txt`. This includes a local generated catalog, Interiors and Vehicles in `mods/`, seven ASIs in `optional/`, two tools, notices and the original setup notes. A fresh checkout, plugin staging or a public preview alone cannot supply this inventory.

```powershell
python -I -B scripts/pack_vickimod.py
python -I -B scripts/pack_vickimod.py --friends --mods-only --profile target/vehicle-profile
python -I -B scripts/pack_vickimod.py --friends
```

The first command recreates the staged local ZIP. The other two use the [complete v1.7 import](07-optional-plugins.md#full-v17-import-without-driving) with the matching vehicle list. They write private bundles to the parent workspace's `dist/friends/`. The importer profile defaults to the sibling `vicki-runtime/mods/vickimod/`. Use `--release` to override the local `target/Vrais-Logos-Voitures-1.7.zip` credits source. The combined bundle also requires a matching mod-free Lean VIcki share (`vicki-share-amd-nvidia.zip`) and checksum in the parent `dist/`. The combined ZIP is named `vicki-vickimod-win64.zip`. Keep these outputs private.

[Release process](releasing.md) · [Back to VIckiMOD](../README.md)

## Check clock ownership with VIcki

Run `cargo test --locked -p vickimod-core --lib -- host::clock::` for [ownership and callback tests](../crates/vickimod-core/src/host/clock.rs). The private `vickimod_core_clock_v1` handshake keeps the plugin ABI at v7. Core still samples the clock, dispatches plugin ticks, pauses scripts before loading and saves its sidecar. The handshake does not identify the active save.

Use a disposable profile and restart between checks. Load one `vickimod_core.dll` at startup. Check `mods/vickimod/logs/vickimod_core.log` alongside the runtime log.

- With the optional weather fix off, expect Core's ordinary clock detour count. Two sites cover save and load. A third supplies overtime ticks only if the primary bridge is unavailable.
- With `LARP_WEATHER_FIX=1` and compatible builds, expect VIcki to report all eleven weather sites installed, then Core to report `VIcki owns clock detours` and either `CheatsUpdate` or `overtime fallback`. Check for a single tick stream, sidecar updates after saving and script pauses during reload.
- If installation fails cleanly, Core uses the ordinary checks. When pairing this Core with an older runtime, keep the weather fix off to avoid competing for the same sites. A newer runtime skips the optional fix if an older Core needs the sites.
- With `VICKIMOD_CORE_NO_HOOKS=1`, Core installs no hooks and receives no clock notifications. A successful weather install alone gives no evidence of Core callbacks.

Run both weather settings separately on Windows and through Proton before claiming gameplay compatibility.

### Observe clock boundaries during save diagnostics

Start a compatible VIcki build with `VICKI_TRACE_SAVE_SLOTS=1` in a disposable profile. The runtime can register a process-lifetime observer through `vickimod_core_clock_trace_v1` before mapping the title. Leave the optional weather fix off to exercise Core's own hooks. Check the runtime trace for installation success (8) or failure (9), load entry (5) and return (6), and save return (4). These are the private event codes. Core passes no save buffers, slot names or return values to the observer.

When VIcki owns the hooks, it traces the clock boundaries directly. The Core observer stays silent. A clock callback alone cannot establish which world the title entered. Slot selection and sidecar writes retain their existing behavior.
