# Workshop counter

The original [mesh generator](counter.py) draws a blue steel service counter with drawers, handles and a striped panel. It measures 1.68 × 0.84 × 1.04 metres. Its origin is at floor level. The game handles rendering and box collision.

For a first run without local assets, set `VICKIMOD_WORKSHOP_STOCK=1` to use a stock crate. Leave it unset for the counter. Both modes require the opt-in described in the [example guide](README.md).

## Generate the model locally

Follow the [native authoring prerequisites](../../docs/native-archetypes.md) for Python, the VISE exporter and the two decoded resources from your own installation. From the VIckiMOD root, choose a fresh build directory.

~~~powershell
$build = 'target/workshop-counter'
New-Item -ItemType Directory -Path $build -ErrorAction Stop
python -I -B examples/vickimod-workshop/counter.py "$build/counter.obj"
python -I -B $streamProp --name vickimod_workshop_counter --obj "$build/counter.obj" --out $build `
    --donor-dr $drawable --donor-typ $mapTypes `
    --palette ink=4,1 gold=1,4 white=2,4 steel=1,1 blue=3,2
cargo run --offline --locked -p vickimod-sdk --example native_crate -- fit $build vickimod_workshop vickimod_workshop_counter
Get-FileHash "$build/native/*" -Algorithm SHA256
~~~

Review your local export, then build the provider with the checksums of these trusted files. The provider refuses custom registration when either build-time pin is missing or invalid. Stock mode needs neither file.

~~~powershell
$env:VICKIMOD_WORKSHOP_ZDR_SHA256 = (Get-FileHash "$build/native/vickimod_workshop_counter.zdr" -Algorithm SHA256).Hash
$env:VICKIMOD_WORKSHOP_ZTYP_SHA256 = (Get-FileHash "$build/native/vickimod_workshop_counter.ztyp" -Algorithm SHA256).Hash
cargo build --release --locked --offline --manifest-path examples/vickimod-workshop/Cargo.toml
~~~

Put the two fitted files under `vickimod_workshop/native/` beside `vickimod_workshop.asi` in the validation mods folder. Keep all generated files local. The resource pair contains data from your game. Enable native asset registration in the host with `VICKI_NATIVE_ASSETS=1`. A missing or rejected model cannot grant a purchase.
