# Optional VIckiMOD plugins

These plugins target game build 1.0.2.1 and [VIcki](https://github.com/lugS0/VIcki). For a public ZIP, start with [installation and local setup](installation.md). This guide covers settings, underlying tools and developer checks. Gameplay validation remains open.

| Component | Responsibility |
| --- | --- |
| [vickimod-core](../crates/vickimod-core/src/features/mod.rs) and [vickimod-sdk](../crates/vickimod-sdk/src/features.rs) | Versioned service table, game build checks, native calls, script scheduling, route snapshots, icon ownership, story state and a vehicle label provider. Existing ABI v7 stays intact. |
| [vickimod-gps](../plugins/vickimod-gps/src/lib.rs) | Player waypoint preferences, alternate endpoints and arrow spacing. |
| [vickimod-districts](../plugins/vickimod-districts/src/lib.rs) | District identities and exclusions for the game's own re-entry banner. |
| [vickimod-story](../plugins/vickimod-story/src/lib.rs) | Independent Jason, Lucia and relationship policies. |
| [vickimod-vehicles](../plugins/vickimod-vehicles/src/lib.rs) | Display names for VIckiMOD callers, vehicle textures, streamed detail pairs and vehicle metadata. |

The four ASIs register through `vickimod_core_features_v1`. Each service accepts a single provider for the process lifetime. An old core lacks the export. A failed site check disables the affected bridge. Check `mods/vickimod/logs/vickimod_core.log` for registration and bridge status separately. Restart to change providers or settings. A route consumer can call `Services::route_line` to copy the current tracked waypoint line, up to 384 points. No active VIckiMOD GPS route returns false.

## Build a separate review profile

Run from the repository root with the MSVC environment available. Staging removes unselected managed ASIs in the target, so use a dedicated directory.

```powershell
cargo build --offline --release --workspace
.\scripts\stage-mods.ps1 -SkipBuild -TargetModsDir 'target\feature-review\mods' -Plugins @('vickimod_interiors','vickimod_properties','vickimod_gps','vickimod_districts','vickimod_story','vickimod_vehicles')
```

The staging script defaults to Interiors and Properties. Files under [config/examples](../config/examples) become `*.example.json` in `mods/vickimod`. Copy a selected example to `<name>.json` there to activate its settings. Staging preserves active settings. Do not combine these ASIs with the original mods that own the same routes, banners, story stats or vehicle assets.

### Driving

[gps.json](../config/examples/gps.json) defaults to the game's time-based routing, one-way restrictions respected, better-side search enabled and native world chevrons while driving. It makes no global fastest-route guarantee. The route cost comparison available for the endpoint search is length. For routes of at least 150 m the plugin tests up to 16 points at 14 and 28 m around the pin. It needs at least 60 m and 10% savings, with distance and elevation checks at the arrival point. The visible pin stays in place. A busy trial slot cancels the search. Missions are excluded.

Set `shortest` for distance routing, `wrong_way` to allow travel against one-way rules, or `avoid_highways` for all vehicles. A missing no-highway route can retry with highways. Set `arrows` or `better_side` independently. Spacing accepts 5–50 m, reach 30–600 m, with up to 32 chevrons. Both zoom values use 30–300 percent, with 100 leaving the stock setting alone. The first version uses the route's elevation and stock icon materials. Automatic scooter detection, ground-normal sampling, animation and custom colors remain outside this pass.

### District banners

[districts.json](../config/examples/districts.json) accepts `exclude` as an array of hexadecimal district IDs. The default list has 48 entries. The hook runs after the game's entry eligibility check. Only a known already-discovered region can take the direct presentation path. The original path handles first discovery, missing records, excluded regions and unknown IDs. This uses the game's own art. The original timing and boundary quirks may still apply.

### Honor and love

**Use a disposable save.** The game can retain native stat changes in a save after the plugin is removed. With no `story.json` all three controls are off. The [example](../config/examples/story.json) enables `protect` for Jason, Lucia and love. Each can also be set to `off`. The separate `maximum` option requests +4 and zero breaking points for the selected character or the currently permitted relationship maximum.

Protection restores observed drops and follows improvements after a settling interval. It cannot prevent an event from firing before the next sample. It resets its baseline on world changes, missions and loading or fade transitions. Love uses whole points and respects the game's locks, suppression and cap. Pausing suspends checks. Registering VIckiMOD co-op suppresses story changes. There is no direct save editor or runtime menu in this version.

### Vehicles

#### VIcki provider settings

With [VIcki host v1](https://github.com/lugS0/VIcki/blob/main/docs/mod-host.md), you can switch individual parts of an existing vehicle import on or off without moving any files. All three options default to `true`. A normal installation needs no settings file.

Close the game. In the runtime data directory (`LARP_DATA_DIR` when supplied), create or edit `mod-plugins/plugin-vickimod_vehicles.asi/settings.json`. Keep any unrelated values already in the file. This example keeps the original game text and enables imported textures and models.

```json
{
  "schema": 1,
  "values": {
    "textures": true,
    "models": true,
    "game_text": false
  }
}
```

| Switch | What it controls |
| --- | --- |
| `textures` | Replacement texture ranges from `vehicle-textures.vickimod` |
| `models` | Streamed models and their decoded and loose metadata, kept together |
| `game_text` | In-game label replacements from `vehicle-assets/labels.json` |

Restart to apply changes. Missing keys use the defaults. A value of the wrong type disables the affected group with a warning. A damaged or unsupported document can disable all three. Correct the document or move it aside and restart. The plugin never rewrites it.

These switches only affect direct VIcki providers. VIckiMOD Core continues to serve display names to other VIckiMOD plugins using `vehicle-assets/models.json` and `vehicles.json`. Keep those files and your import in `mods/vickimod/` beside the runtime. To disable the whole plugin, disable or remove the ASI with the game closed.

Look for `VIckiMOD Vehicles providers` in the runtime log. The ready and shutdown messages count completed provider calls. A positive count alone cannot confirm a match in the game. Texture offers can arrive after ready. If all three switches are off, initialization declines provider registration and there are no lifecycle messages.

Older runtimes and external ASI loaders can skip the host entry point. They ignore these switches and retain their existing provider support. Use a matching host v1 build for the switches to take effect.

#### Full v1.9 import without driving

Build the [standalone importer](building.md#build-and-check-the-vehicle-importer) on Windows or Linux x64. Use a local copy of the [v1.9 release](https://github.com/robin00795/gta6-real-car-logos/releases/tag/v1.9) and its [vehicle list](https://github.com/robin00795/gta6-real-car-logos/blob/v1.9/docs/VEHICLES.md). Run from the VIckiMOD checkout with a fresh output directory.

```powershell
$Output = Join-Path $PWD 'target/vehicle-profile'
.\target\release\vickimod-logos.exe --offline $ReleaseZip $GameDirectory $Output $VehicleListMarkdown
```

With a native Linux build, use the same inputs and preserve the original case of game paths.

~~~sh
./target/release/vickimod-logos --offline "$release_zip" "$game" target/vehicle-profile "$vehicle_list"
~~~

The standalone offline importer also accepts the original v1.7 pack for older profiles. To get the v1.9 changes, import the new ZIP and install the updated Vehicles plugin.

The last argument supplies the 168 display names for VIckiMOD callers. Game text comes directly from the package even when this argument is omitted. An explicit `vehicles.json` takes precedence for matching VIckiMOD model IDs. Saves retain the original IDs.

The [shared reader](../crates/vickimod-core/assets/src/lib.rs) runs in the importer. It finds plain zlib resources and checks the original bytes without a game session, shader preparation, decoded store or archive edits. The vehicle plugin owns the pinned pack digest, model rules, selected tables and metadata. A full import checks all 559 texture ranges, 898 streamed resources, 133 metadata files and both tables for each of 13 languages. A mismatch stops the import. Never install an incomplete output. `vehicle-assets/catalog.json` is written last. Allow space for the output and a second set of streamed models generated during play.

With the game and launcher closed, back up the previous profile. Place the generated `vehicle-assets` folder and `vehicle-textures.vickimod` together under `mods/vickimod` beside the existing configuration. Use a matching custom host and `mods/vickimod_vehicles.asi`. Keep all generated files private. Replacing the entire folder prevents reuse of stale stream wrappers. Restore the previous folder and plugin together to roll back.

The host matches changed text by label ID and original wording. This preserves the game's language selection. It cannot replace recorded voice lines. The larger sports metadata file needs a matching named read-only open. Check `plain text overrides ready`, `loose metadata opened` and `loose resource registered` in the launcher log. Provider counts alone establish availability. Confirm actual rendering and name lookups in the title. Keep the stock file if the title uses another access path.

#### Custom labels and texture-only import

[vehicles.json](../config/examples/vehicles.json) replaces the small starter list. The two sample analogues (Comet → Porsche 911 and Cognoscenti → Maybach 62) are editable suggestions. They are not a verified mapping from the release. Use all 16 hex digits of each model key. Unknown models fall back to their existing labels. The Properties garage and related prompts resolve the name at display time. Saved model IDs and stored display names remain intact.

The [Rust importer](../plugins/vickimod-vehicles/src/bin/vickimod-logos.rs) accepts a local 1.6, 1.7 or [1.9](https://github.com/robin00795/gta6-real-car-logos/releases/tag/v1.9) ZIP or raw `logos.pak`. With two arguments it only verifies. A third argument creates a new local file and refuses to overwrite one.

```powershell
.\target\release\vickimod-logos.exe $ReleaseZip $GameDirectory
.\target\release\vickimod-logos.exe $ReleaseZip $GameDirectory target\feature-review\mods\vickimod\vehicle-textures.vickimod
```

Texture mode accepts the three vehicle texture pools. The importer checks stream bounds, range ordering, stock sizes and the package checksums for original and reconstructed bytes. The resulting local file holds the compressed texture differences. It is excluded from Git. Keep it out of distributions. No game files, archive protections or release executables are modified or run by the importer.

Use the matching custom VIcki build with the `vicki_texture_ranges_v1` provider interface and native mods enabled. Put `vickimod_vehicles.asi` and `vickimod_core.dll` in the runner's `mods` directory and the imported file in `mods/vickimod/vehicle-textures.vickimod`. Restart and check the runner log for `registered texture provider` and `texture ranges active`. The original v0.8.1 executable lacks this interface. The ASI can still provide labels on that build. To disable just the texture changes, use [the textures switch](#vicki-provider-settings) or move the imported file out of the profile on an older runtime and restart.

#### Legacy partial import from decoded cache

The separate `--assets` mode takes a local release and a read-only VIcki decoded store. It writes a new folder. Use the launcher's configured cache directory. The optional last argument is a folder of decoded stock model bodies named exactly like the release entries, without RSC8 headers or new padding.

```powershell
$Output = Join-Path $PWD 'target/vehicle-assets'
.\target\release\vickimod-logos.exe --assets $ReleaseZip "$Runtime\cache\dstorage" $Output
(Get-Content "$Output\catalog.json" -Raw | ConvertFrom-Json).assets.name
```

Check the summary and `catalog.json`. Models and drawables with detail suffixes require both high and medium levels. The importer also recognizes the four standalone Burrito and Sovereign badge parts in 1.9. Entries listed under `missing` stay stock. A pair can be missing because the cache has just one level, a missing page or an incompatible source. The original assets and every reconstructed payload must match the release digests. No positioning, scaling or UV edits are made. Same-size metadata changes include `vehicleinfostr.zmt`, `vehicleinfo.zmt` and `lights_and_vehicleinfo.zmt`. Use the full offline importer for the larger `vehicles_cars_sport.zmt`. Localized language tables can grow, so they stay stock. Subtitles and recorded speech are outside this importer.

The ASI offers both JOAAT and 64-bit MurmurHash3 stem identifiers. Use a host with `vicki_asset_key64_v1` support for collections where only the long hash is available. The collection script also enables `VICKI_STREAM_TRACE` for the installed catalog. Compare `resource trace` entries to the expected sizes if a provider loads without any loose registrations.

Use a custom host with `vicki_assets_v1` support. With the game and launcher closed, install the complete output as `mods/vickimod/vehicle-assets` beside `vehicle-textures.vickimod`. Keep the output private. A fresh `stream` subdirectory is created at mount with the resource version reported by the title. The host accepts an existing resource only if the registered type, name hashes, version and page sizes agree. Use a short ASCII runtime path. Check the log for `registered asset provider`, `decoded asset blocks registered`, the model filename and `loose resource registered`. Check both detail levels. Removing the asset folder with the game closed restores the texture-only setup.

To fill coverage gaps, start a dedicated session with [collect-vehicle-assets.ps1](../scripts/collect-vehicle-assets.ps1) using this host and a closed launcher. This sets `LARP_DSTORAGE_SMALL_ZLIB=1` and a 16 GiB total zlib budget for the child process only. Set `-ZlibLimitMiB` to change that limit. No cache is cleared. Drive near the target car, move far enough away to load the other detail level, then return. Exit and rerun the importer into a fresh directory. The cache stores only requests the game actually made. Coverage is not guaranteed. Compare the new catalog before replacing the previous one. To undo a refresh, restore the previous folder.

## Verification

```powershell
cargo test --offline --workspace
cargo test --offline -p vickimod-core -p vickimod-vehicles verify_local -- --ignored
cargo clippy --offline --workspace --all-targets -- -D warnings
```

Local tests expect the executable in the sibling game directory and an imported 1.6 pack in the review profile. For a live playtest, enable one plugin at a time on a spare save.

1. Compare the same divided-road pin with better-side on and off. Check overpasses, moving the pin, clearing it, exiting a car, mission handoff and save reload. Verify no stale chevrons or hidden route remains.
2. Discover a district once, leave and return. Check that rewards fire once. Try Key Lento, Hamlet and Vice-Dale and an excluded district.
3. Check an improvement, a drop, a locked relationship event, a cap change and a different save. Keep co-op out of this validation.
4. Store and summon a mapped and unmapped vehicle. Disable the plugin and check that the original labels return. Compare texture-only and full geometry at the same distances, including a close view, slow zoom, unload and return. Check the PMP 700 letters when both levels are available and use the previously correct Ferrari badge as a control.

See [research and license notices](feature-notices.txt), the [original comparison](06-community-mod-compatibility.md) and the [1.6 package format](https://github.com/robin00795/gta6-real-car-logos/blob/cd34a057c042ee9fcf89f488a3889ff1fc1efa3b/src/installer/src/main.rs).
