# Author native props for a plugin

For multiple physical instances, interactions and saved placements, see
[Managed native entities](entities.md).

The [example](../crates/vickimod-sdk/examples/native_crate.rs) builds two
independent props for `vickimod_playground`. The tall black and amber flight case
has a raised VI monogram. The low blue supply case has a white ribbed lid,
carry grips and raised white crosses. Both have a bottom-centre origin.
RAGE handles their meshes, collision and entities.

| Model stem | Dimensions in metres | JOAAT | 64-bit model key |
| --- | --- | --- | --- |
| `vickimod_playground_case` | 1.36 × 0.96 × 0.93 | `0xdf2f0722` | `0xa73f5e1978af7aeb` |
| `vickimod_playground_kit` | 1.68 × 0.80 × 0.50 | `0x343952cf` | `0x6c97c05652d8fb44` |

## Build locally

From the VIckiMOD root, use a fresh directory inside the ignored `target`
tree. The mesh and SDK tests only need the Rust workspace.

~~~powershell
cargo test --locked --offline -p vickimod-sdk --lib assets::archetypes
cargo run --locked --offline -p vickimod-sdk --example native_crate -- mesh target/native-demo
~~~

The export step also needs Python, the VISE `scripts/stream-prop` tool by
leTiLav0, and two decoded files from your own 1.0.2.1 install. Set
`$streamProp` to the full path of `stream_prop.py`, `$drawable` to
`Prop_Am_Camera_Action_01a.#dr` and `$mapTypes` to
`am_electronics.#typ`. Use the tool's default add-on mode. Replacement
mode and stock map types are unsupported.

~~~powershell
$build = 'target/native-demo'
python -I -B $streamProp --name vickimod_playground_case --obj "$build/crate.obj" --out $build `
    --donor-dr $drawable --donor-typ $mapTypes `
    --palette ink=4,1 gold=1,4 white=2,4 steel=1,1
python -I -B $streamProp --name vickimod_playground_kit --obj "$build/supply.obj" --out $build `
    --donor-dr $drawable --donor-typ $mapTypes `
    --palette ink=4,1 blue=3,2 white=2,4 steel=1,1
cargo run --locked --offline -p vickimod-sdk --example native_crate -- fit $build `
    vickimod_playground vickimod_playground_case vickimod_playground_kit
Get-FileHash "$build/native/*" -Algorithm SHA256
~~~

Use each matched `.zdr` and `.ztyp` pair in `native/`. The intermediate `addon/` files
retain the donor's small collision and archetype bounds. The example refuses
to overwrite an existing output directory. Keep the decoded files, intermediates
and final pairs out of Git and distributions. The generated resources still
contain local shader, texture and unused donor data.

## Use your own plugin

Choose one distinct model name per mesh. For example, a plugin named
`othermod.asi` could export `othermod_supply_02`. Both the plugin stem and
the local part must start with a lowercase ASCII letter. Further characters
can include lowercase ASCII letters, digits and single internal underscores.
This template has room for 25 bytes total, including the separating underscore.

Supply your own box-shaped OBJ files in metres, with positive Z pointing up.
Use one invocation of the exporter for each mesh. Then pass the plugin stem
and all of its full model names to the fitter together.

~~~powershell
cargo run --locked --offline -p vickimod-sdk --example native_crate -- fit $build othermod othermod_supply_02
~~~

The CLI verifies each prefix and rejects duplicate model keys before writing.
Use a fresh build directory for each plugin. Keep the two files from each
export together. The intermediate drawable still has the donor label, so
swapping intermediate drawables can silently assign a mesh to the wrong name.

## Register the finished pairs

Copy both pairs from `native/` to `mods/vickimod_playground/native/` alongside
`mods/vickimod_playground.asi`. The [example provider](../plugins/vickimod-playground/src/native_provider.rs)
declares both pairs in one startup callback. It runs only in the automated
validation profile. Review the export, then pin the complete files in the shell
that builds the plugin. Both models require valid build-time pins. A build
without them skips registration. Rebuild after changing any of the files.

~~~powershell
$env:VICKIMOD_CASE_ZDR_SHA256 = (Get-FileHash "$build/native/vickimod_playground_case.zdr" -Algorithm SHA256).Hash
$env:VICKIMOD_CASE_ZTYP_SHA256 = (Get-FileHash "$build/native/vickimod_playground_case.ztyp" -Algorithm SHA256).Hash
$env:VICKIMOD_KIT_ZDR_SHA256 = (Get-FileHash "$build/native/vickimod_playground_kit.zdr" -Algorithm SHA256).Hash
$env:VICKIMOD_KIT_ZTYP_SHA256 = (Get-FileHash "$build/native/vickimod_playground_kit.ztyp" -Algorithm SHA256).Hash
cargo build --release --locked --offline -p vickimod-playground
~~~

For another plugin, export `vicki_native_assets_v1` from your own DLL or
ASI using [the SDK bindings](../crates/vickimod-sdk/src/native_assets.rs).
Use your plugin filename stem in both `AssetV1::new` and the directory
name. Set `VICKI_NATIVE_ASSETS=1` before starting the supported Windows
runtime. Registration is independent of the VIckiMOD Core development tools.
Query `vickimod_sdk::native_assets::status(model)` on later updates. Stop on
rejection or timeout. Never spawn on an unknown status.

In managed Playground check `playground_nativeassets` and run the
`registered_objects` suite outdoors. The game loads both models together.
The temporary object service tests them one at a time. A save records
the full asset name and opened state, so a missing model cannot silently
switch to a different crate when reloaded.

## What the SDK fits

[`assets::archetypes::fit_box`](../crates/vickimod-sdk/src/assets/archetypes.rs)
works on trusted, decoded RSC8 exports of the specified template. It checks
the resource sizes and versions, follows typed Meta blocks to the sole
listed base archetype and verifies both model hashes, asset type, ID and
GUID before editing either buffer. It rejects a stock list, incompatible
collision layout, nonfinite bounds or a mismatched bounding sphere. The
sphere must be centred on the box with a radius equal to half its diagonal.
For this exporter, put a vertex on at least one extreme corner of the box.

The fitter keeps one native box in the embedded compound. It centres the
child on the mesh, sets the box half extents, margin, inertia and volume,
and updates the archetype bounds, sphere and physics dictionary. The camera
extensions and multi-child spatial index are disconnected. The box describes
the full case, including its feet. There are no separate collisions on the
lettering or latches.

The camera's first child has a narrow collision filter. Keeping that
filter on the only remaining box allowed the player to fall through a
visible crate. The fitter checks the original filters and assigns the
combined filter from the third child to the box. The same filter appears
on the stock wooden crate and on single-box cabinets. In the validation
world the player stood on the corrected case. Repeat that check after any
changes to the bounds, filter or archetype.

This tool assumes a trusted mesh exporter and validates the structures it
edits. It cannot validate arbitrary incoming game resources or detect every
name already present in a running game.

## Verify in managed Playground

Follow VIcki's `docs/native-streaming.md` for the Windows validation
profile, registration and launch settings. Give each model its own
`AssetV1` declaration and the SHA-256 digests computed in the trusted build
directory. The host must see each name free, register the drawable and
archetype in their respective modules and observe the map types store load.

Then check model availability, create an entity and read its model key
back. Confirm the visible case, test physical contact independently and
verify entity removal. A successful offline fit, an occupied streaming
slot or a model request alone cannot prove physical contact. Keep the test
in the copied profile and record any incomplete step separately.

### Earlier Windows 1.0.2.1 validation

These observations predate the new model IDs and VI monogram. Repeat the checks
with fresh exports before relying on the renamed models.

The Playground provider registered both cases together. At the same spot, the standing player's
height rose by about 0.94 m on the tall case and 0.53 m on the low case.
Both models passed inspection, movement and removal checks.

Opening the supply case produced one loot bag. After a game autosave and
a full restart with the original crate provider also enabled, restoring
the placement recovered the supply model, position, heading and opened
state. A second open was refused. The original crate and both registered
props then passed sequential spawn and cleanup checks.
