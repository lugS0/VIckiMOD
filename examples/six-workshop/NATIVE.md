# Workshop counter

The original [mesh generator](counter.py) draws a blue steel service counter with drawers, handles and a striped panel. It measures 1.68 × 0.84 × 1.04 metres. Its origin is at floor level. The game handles rendering and box collision.

For a first run without local assets, set `SIX_WORKSHOP_STOCK=1` to use a stock crate. Leave it unset for the counter. Both modes require the opt-in described in the [example guide](README.md).

## Generate the model locally

Follow the [native authoring prerequisites](../../docs/native-archetypes.md) for Python, the VISE exporter and the two decoded resources from your own installation. From the Six Mods root, choose a fresh build directory.

~~~powershell
$build = 'target/workshop-counter'
New-Item -ItemType Directory -Path $build -ErrorAction Stop
python -I -B examples/six-workshop/counter.py "$build/counter.obj"
python -I -B $streamProp --name six_workshop_counter --obj "$build/counter.obj" --out $build `
    --donor-dr $drawable --donor-typ $mapTypes `
    --palette ink=4,1 gold=1,4 white=2,4 steel=1,1 blue=3,2
cargo run --offline --locked -p six-sdk --example native_crate -- fit $build six_workshop six_workshop_counter
Get-FileHash "$build/native/*" -Algorithm SHA256
~~~

Check the output against the pins in [provider.rs](src/provider.rs). If either differs, review the exporter and inputs before continuing. Put the two fitted files under `six_workshop/native/` beside `six_workshop.asi` in the validation mods folder. Keep all generated files local. The resource pair contains data from your game. Enable native asset registration in the host with `VODKA_NATIVE_ASSETS=1`. A missing or rejected model cannot grant a purchase.
