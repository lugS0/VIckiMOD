# Author a native Playground crate

The [example](../crates/six-sdk/examples/native_crate.rs) builds a flight
case with raised SIX lettering. Its footprint is 1.36 × 0.96 m, its height
is 0.93 m and its origin sits at the bottom centre. RAGE handles the mesh,
collision and entity. DX12 previews and F11 have no role in creating it.

The two loose files use the independent stem `six_7u_crate`. Its JOAAT key
is `0x97973514` and its 64-bit model key is `0xa10b030584397445`. This is
the only custom model supported by the managed validation host.

## Build locally

From the Six Mods root, use a fresh directory inside the ignored `target`
tree. The mesh and SDK tests only need the Rust workspace.

~~~powershell
cargo test --locked --offline -p six-sdk --lib assets::archetypes
cargo run --locked --offline -p six-sdk --example native_crate -- mesh target/native-demo
~~~

The export step also needs Python, the VISE `scripts/stream-prop` tool by
leTiLav0, and two decoded files from your own 1.0.2.1 install. Set
`$streamProp` to the full path of `stream_prop.py`, `$drawable` to
`Prop_Am_Camera_Action_01a.#dr` and `$mapTypes` to
`am_electronics.#typ`. Use the tool's default add-on mode. Replacement
mode and stock map types are unsupported.

~~~powershell
$build = 'target/native-demo'
python -I -B $streamProp --name six_7u_crate --obj "$build/crate.obj" --out $build `
    --donor-dr $drawable --donor-typ $mapTypes `
    --palette ink=4,1 gold=1,4 white=2,4 steel=1,1
cargo run --locked --offline -p six-sdk --example native_crate -- fit $build
Get-FileHash "$build/native/*" -Algorithm SHA256
~~~

Use only the matched pair in `native/`. The intermediate `addon/` files
retain the donor's small collision and archetype bounds. The example refuses
to overwrite an existing output directory. Keep the decoded files, intermediates
and final pair out of Git and distributions. The generated resources still
contain local shader, texture and unused donor data.

## What the SDK fits

[`assets::archetypes::fit_box`](../crates/six-sdk/src/assets/archetypes.rs)
works on trusted, decoded RSC8 exports of the specified template. It checks
the resource sizes and versions, follows typed Meta blocks to the sole
listed base archetype and verifies both model hashes, asset type, ID and
GUID before editing either buffer. It rejects a stock list, incompatible
collision layout, nonfinite bounds or a mismatched bounding sphere.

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

Follow Six VODKA's `docs/native-streaming.md` for the Windows validation
profile, digest pins and launch settings. Use the hashes computed in the
trusted build directory. The host must see both names free, register each
file in its own streaming module and observe the map types store load.

Then check model availability, create an entity and read its model key
back. Confirm the visible case, test physical contact independently and
verify entity removal. A successful offline fit, an occupied streaming
slot or a model request alone cannot prove physical contact. Keep the test
in the copied profile and record any incomplete step separately.
