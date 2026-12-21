# Install Six Mods

Use [Six VODKA](https://github.com/lugS0/six-vodka/releases) on Windows x64 with game build 1.0.2.1. Start the game once without mods. Close it and the launcher, then back up your game saves and the entire previous `mods` folder. Use a fresh test installation for your first run. Linux gameplay with these plugins still needs testing.

## Install Six Vehicles with the launcher

If your launcher has **Mods → Install mod** and your package includes a matching `vodka-mod.json`, you can install Six Core and Six Vehicles without extracting the ZIP or running Python. Leave `vodka-mod.json.sig` next to the manifest if provided. The launcher accepts one exact reviewed build and compatible releases signed by lugS0. Other builds support review and dependency caching only.

Select the ZIP and manifest, choose **Six Vehicles**, then optionally add **Real Car Logos** and the vehicle names list on Windows x64. Verify the downloads or supply local copies. Choose **Review installation**, check the destination and approve the native files. The asset import needs separate permission to run `six-logos.exe` offline. The installer adds files without replacing your settings or enabling **Native mods**. For more details see [the launcher guide](https://github.com/lugS0/six-vodka/blob/custom-pack/docs/modding.md#install-six-vehicles-from-the-launcher).

Use the manual steps below for packages without a manifest, Interiors or other plugins.

## Verify and extract

Download `six-mods-win64.zip` and `SHA256SUMS.txt` from the same [Six Mods release](https://github.com/lugS0/six-mods/releases). In PowerShell, compare the hash below with the ZIP entry. Stop if they differ.

```powershell
Get-FileHash -Algorithm SHA256 .\six-mods-win64.zip
Expand-Archive -LiteralPath .\six-mods-win64.zip -DestinationPath .\six-package
Set-Location .\six-package
```

The archive includes the core and shared data in `mods/`, nine plugins in `optional/` and standalone utilities in `tools/`. Keep the utilities, examples and disabled plugins out of the active plugin list. The checksum file inside the ZIP covers the individual files.

## Prepare Interiors and Vehicles

Use Python 3.11 or newer. Run these commands from the extracted package. Replace the example paths with your own. Choose a new output folder each time. Setup reads local files, generates a separate `mods/` folder and never downloads data or changes your game. You can omit either feature.

**Interiors with an existing catalog** is the simplest option when upgrading. Use a schema 1 catalog for game build 1.0.2.1, usually found at `mods\six_mods\catalog\generated\interiors_catalog.json` in the previous installation.

```powershell
python -I -B .\tools\setup_mods.py --catalog 'D:\Backup\interiors_catalog.json' --out .\prepared
```

**Generating a new catalog** requires your local `common.rpf` and `levels.rpf` and a trusted, complete Mandy `tools` directory containing `world_interior_names.py`, `world_archetypes.py`, `world_index.py` and their helper modules. Setup runs Python code from this directory, so use only a copy you trust. If you have neither the tools nor an existing catalog, skip Interiors. No scanner or game-derived catalog is bundled. The scan can take several minutes. It uses four workers by default. Pass `--jobs 2` to reduce CPU use.

```powershell
$Game = 'D:\Games\Title'
python -I -B .\tools\setup_mods.py --game-dir $Game --mandy-tools-dir 'D:\Tools\mandy\tools' --out .\prepared-interiors
```

**Vehicles with local assets** requires the [Real Car Logos v1.7 release ZIP](https://github.com/robin00795/gta6-real-car-logos/releases/tag/v1.7) containing `logos.pak`, the stock `data.rpf`, `levels.rpf`, `packs.rpf` and the three vehicle pools under `data\ttdb\vehicles`. Keep the release ZIP intact. To supply all 168 display names to other Six plugins, save the raw [matching VEHICLES.md](https://github.com/robin00795/gta6-real-car-logos/blob/v1.7/docs/VEHICLES.md) and pass `--vehicle-list`. You can omit this option and still import the visuals and game text.

Setup verifies the original ZIP's SHA-256 before importing. If the check fails, download the `Vrais-Logos-Voitures-1.7.zip` release asset again. Source archives and repacked copies will fail this check. The full import occupies about 3.1 GiB. Allow additional space for the model cache created during play. You can prepare Vehicles without the Mandy tools or an interior catalog.

```powershell
$Game = 'D:\Games\Title'
$Logos = 'D:\Downloads\Vrais-Logos-Voitures-1.7.zip'
python -I -B .\tools\setup_mods.py --game-dir $Game --logos-zip $Logos --vehicle-list 'D:\Downloads\VEHICLES.md' --out .\prepared-vehicles
```

For **both plugins together**, pass `--catalog` or `--mandy-tools-dir` on the same command as `--logos-zip`. For example, after setting `$Game` and `$Logos` above, run

```powershell
python -I -B .\tools\setup_mods.py --game-dir $Game --catalog 'D:\Backup\interiors_catalog.json' --logos-zip $Logos --out .\prepared-both
```

The importer reads the ZIP directly. It checks the pack and the matching game resources before writing the final catalog. Keep `vehicle-textures.six`, `vehicle-assets/` and `real-car-logos-credits.txt` together in `mods/six_mods/`. Keep all generated data private. No third-party installer is needed. See the [vehicle guide](https://github.com/lugS0/six-mods/blob/main/docs/07-optional-plugins.md#full-v17-import-without-driving) for labels and troubleshooting.

## Install and check

1. From the output you chose, copy `mods/` beside `vodka.exe` in a fresh Six VODKA installation. If you skipped setup, use the extracted `mods/` folder directly and choose plugins from `optional/`. With only the core installed, gameplay plugins stay inactive.
2. Put each selected `.asi` directly beside `mods/six_core.dll`. Keep `mods/six_mods/` intact. Setup already selects the ASIs for the data it prepared. Copy other plugins individually. The co-op server belongs in `tools/`.
3. Open the launcher, go to **Mods**, enable **Native mods** and verify the selected files. Start a test save. Check `mods/six_mods/logs/six_core.log` for plugin registration and bridge status. A loaded plugin can still lack a required catalog or host interface.
4. To customize GPS, Districts, Story or Vehicles, copy `name.example.json` to `name.json` in `mods/six_mods/`, edit it and restart. Story changes can persist in saves. Test on a copy.

## Reuse a vehicle import on update

An ordinary Six Mods update can reuse a complete v1.7 import for the same game build and vehicle data format. The plugin reads the converted files directly. Keep a private backup of the original ZIP for repairs and fresh installations. Check the new release notes for compatibility before updating.

1. Prepare a fresh `mods/` folder from the new package. Skip `--logos-zip`. You can still use `--catalog` to reuse your Interiors catalog.
2. Copy the **new** `optional/six_vehicles.asi` next to the **new** `mods/six_core.dll`.
3. Copy `vehicle-textures.six`, `vehicle-assets/` and the credits file, if present, from your previous `mods/six_mods/` into the new `mods/six_mods/`. Keep the import together. Skip the `vehicle-assets/stream/` cache. The plugin recreates it during play.
4. Restore any custom `vehicles.json` separately. Check a known vehicle on a test save before retiring the old installation.

Run a fresh import if the data is missing or damaged, or if a release requires a new format. A different game build or logo pack needs explicit support from the importer. Downloading the newest upstream pack automatically can break compatibility.

## Update or roll back

Keep the old installation until the new one works. Back up `mods/six_mods/saves/` with the matching game saves. Restore your settings and compatible data selectively. Copying over an old installation can leave old plugins active. Avoid mixing cores and ASIs from different versions or combining competing vehicle providers. Disable **Native mods** to isolate a problem. To roll back, close the game and launcher and restore the previous folder and matching saves together.
