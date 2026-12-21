# Build and test Six Mods

Use Windows x64, the MSVC x64 C++ build tools and Windows SDK, rustup and Python 3.11 or newer. Work from the `main` branch. [rust-toolchain.toml](../rust-toolchain.toml) pins the Rust toolchain. [Cargo.lock](../Cargo.lock) pins dependencies. The normal build and test suite runs without the game, a Six VODKA checkout, a live installation or any downloaded mod packs.

## Run the release checks

```powershell
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
python -I -B tools/test_build_interior_catalog.py
python -I -B -m unittest discover -s scripts
python -I -B scripts/build_public.py
```

The last command builds a fresh release target and writes a ZIP, checksum, release notes and an unsigned `vodka-mod.json` in `dist/preview/`. The manifest covers Six Core and Six Vehicles. It pins that exact ZIP and its `tools/six-logos.exe`. Keep the manifest beside its matching ZIP for launcher review. See [manifest generation and optional signing](releasing.md#launcher-manifest-and-optional-signing).

For manual setup, verify the checksum, extract the archive and follow [installation](installation.md). An offline build needs the pinned toolchain and cached dependencies. Use `cargo fetch --locked` while connected, then set `$env:CARGO_NET_OFFLINE = 'true'` if needed.

## Developer staging

For work on a plugin, stage into an empty, disposable folder. The staging script removes unselected managed ASIs and replaces files at its destination. Its default selection is Interiors and Properties. Public packages keep all nine plugins in `optional/`.

```powershell
cargo build --locked --release --workspace
.\scripts\stage-mods.ps1 -SkipBuild -TargetModsDir 'target\review\mods' -Plugins @('six_interiors','six_vehicles')
```

The [SDK](../crates/six-sdk/src/abi.rs) and [core](../crates/six-core/src/host.rs) share ABI v7. The optional [feature services](../crates/six-sdk/src/features.rs) are a separate interface. Build the entire workspace together when either interface changes.

## Local catalog tests

For a new catalog, supply the full local Mandy tools directory as described in [installation](installation.md#prepare-interiors-and-vehicles). The scanner reads large files. Use `--jobs 4` to limit the number of workers. The generator also accepts an existing compatible catalog or an offline summary.

```powershell
python -I -B tools/build_interior_catalog.py --game-dir $Game --mandy-tools-dir $MandyTools --jobs 4 --out catalog/generated/interiors_catalog.json
cargo test --locked -p six-interiors generated_catalog_ -- --ignored
```

To refresh an older catalog while preserving placement IDs, use a separate output and review it before replacing a working profile.

```powershell
python -I -B tools/build_interior_catalog.py --enrich-existing catalog/generated/interiors_catalog.json --refresh-locations "$Game\common.rpf" --out target/refreshed/interiors_catalog.json
```

Keep changes to individual locations in `catalog/overrides/`. The generated catalog, review list, local vehicle imports, caches and saves stay out of Git. The broader ignored tests need particular local files and game versions. Run only the tests for which you have the matching inputs.

## Existing local and private bundles

The older [repacker](../scripts/pack_six_mods.py) consumes a previously staged `dist/` inventory and per-file `SHA256SUMS.txt`. This includes a local generated catalog, Interiors and Vehicles in `mods/`, seven ASIs in `optional/`, two tools, notices and the original setup notes. A fresh checkout, plugin staging or a public preview alone cannot supply this inventory.

```powershell
python -I -B scripts/pack_six_mods.py
python -I -B scripts/pack_six_mods.py --friends --mods-only --profile target/vehicle-profile
python -I -B scripts/pack_six_mods.py --friends
```

The first command recreates the staged local ZIP. The other two use the [complete v1.7 import](07-optional-plugins.md#full-v17-import-without-driving) with the matching vehicle list. They write private bundles to the parent workspace's `dist/friends/`. The importer profile defaults to the sibling `vodka-runtime/mods/six_mods/`. Use `--release` to override the local `target/Vrais-Logos-Voitures-1.7.zip` credits source. The combined bundle also requires a matching mod-free Lean VODKA share and checksum in the parent `dist/`. Keep these outputs private.

[Release process](releasing.md) · [Back to Six Mods](../README.md)
