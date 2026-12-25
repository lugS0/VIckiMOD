# Install VIckiMOD

Use [VIcki](https://github.com/lugS0/VIcki/releases) on Windows x64 with game build 1.0.2.1. Start the game once without mods. Close it and the launcher, then back up your game saves and the entire previous `mods` folder. Use a fresh test installation for your first run. Linux gameplay with these plugins still needs testing.

Install the matching core and plugins together in a clean `mods/` folder. The new layout uses `mods/vickimod_core.dll`, `mods/vickimod_<plugin>.asi` and `mods/vickimod/`. Previous mod binaries, sidecars, receipts and manifests are incompatible. Regenerate the Interiors catalog and import vehicle assets again if needed.

## Download individual plugins

For manual installation, get `vickimod-core-win64.zip` once and one ZIP per plugin from the **same release**. For example, GPS and Vehicles need `vickimod-gps-win64.zip` and `vickimod-vehicles-win64.zip` in addition to Core. Each plugin archive has one ASI under `optional/`. Vehicles and Interiors include their own Windows and Linux preparation tools. Co-op includes its coordinator. Core supplies shared data, notices, example settings and `tools/setup_mods.py`.

Check each download against `SHA256SUMS.txt` before extraction. The signed `vickimod-index.json` lists archive names, byte counts, hashes and Core dependencies. See [signature verification](https://github.com/lugS0/VIckiMOD/blob/main/docs/releasing.md#verify-downloads). Extract just the selected archives into the same **new** folder. The package paths are disjoint. For example, after verification in PowerShell, run

```powershell
New-Item -ItemType Directory .\vickimod-package
foreach ($id in 'core', 'gps', 'vehicles') {
    Expand-Archive -LiteralPath ".\vickimod-$id-win64.zip" -DestinationPath .\vickimod-package
}
Set-Location .\vickimod-package
```

Follow the manual steps below with these files. Copy only the chosen ASIs from `optional/` into `mods/`. For generated data, use [the setup script](#prepare-interiors-and-vehicles) first and add any other chosen ASIs to the prepared folder. Keep separate copies of older installs.

## Install with the launcher

If **Mods → Install mod** offers **Browse VIckiMOD**, choose individual plugins from a signed release. To update an active managed set, choose **Check for updates** when available. Review the installed and available versions, notes and ZIP changes. The launcher checks cached copies against the new signed index. Missing or damaged archives still need to be downloaded. See [the launcher guide](https://github.com/lugS0/VIcki/blob/main/docs/modding.md#browse-vickimod-on-github) for local index installation and updates.

For the combined package, keep `vickimod-win64.zip`, `vicki-mod.json` and `vicki-mod.json.sig` together. Do not pass a plugin ZIP to the combined manifest.

If you have a matching `vicki-mod.json`, open **Mods → Install mod** and select the ZIP and manifest without extracting the archive. Leave `vicki-mod.json.sig` beside the manifest if provided. The launcher can install reviewed packages and compatible builds signed by lugS0. It can review and cache inputs for other supported packages. For a ZIP without a manifest, use the [manual instructions](#verify-and-extract).

Select a plugin below. The launcher includes **VIckiMOD Core** automatically. Review any downloads before approving them. The launcher verifies and caches the inputs for later use. Choose **Review installation**, check the destinations and approve the native files. Tools run with your user permissions and require separate approval. The installer leaves your settings unchanged. After installation, check the **Mods** list and enable **Native mods** when ready to play.

### Install VIckiMOD Interiors with the launcher

Choose **VIckiMOD Interiors** and decide how to provide its required catalog. Older manifests for Core and Vehicles still work for those components. If Interiors is missing, use a matching newer manifest and launcher or the [manual setup script](#prepare-interiors-and-vehicles).

- **Reuse a catalog** by selecting a trusted `interiors_catalog.json` from a previous installation. Look in `mods/vickimod/catalog/generated/`. Use schema 1 for game build 1.0.2.1. This skips the scan.
- **Generate a catalog** from the original `common.rpf` and `levels.rpf` in the game folder configured in the launcher. Review the path and SHA-256 of the bundled VIckiMOD Catalog executable, then approve running it under your account. It uses four worker threads. The launcher shows elapsed time and lets you cancel the scan.

Both choices work offline without Python. Keep the catalog private. The game files and generated catalog stay on your machine.

### Install VIckiMOD Vehicles with the launcher

Choose **VIckiMOD Vehicles** for the plugin alone. On Windows x64 and Linux x64 you can optionally add **Real Car Logos** and the vehicle names list. Verify the downloads or supply local copies. The asset import needs separate permission to run the bundled offline importer. Check its path and SHA-256 before approving. Windows uses `tools/vickimod-logos.exe` and Linux uses `tools/vickimod-logos`. See the [launcher guide](https://github.com/lugS0/VIcki/blob/main/docs/modding.md) for details.

Upgrading from Real Car Logos v1.7 requires a fresh import with the v1.9 ZIP and an updated Vehicles plugin. Use a launcher that supports the signed v1.9 recipe or follow [manual setup](#prepare-interiors-and-vehicles) in a fresh installation.

## Manage a launcher installation

Stop the game and open **Mods → Install mod**. If the launcher installed VIckiMOD and saved `vickimod-install.json` beside `vicki.exe`, it checks the recorded files and lists missing, modified and disabled files. Keep that record with the runtime when updating VIcki. Older or manual installations have no ownership record. Back them up before migrating to a fresh runtime.

- **Update or repair** by selecting the approved ZIP and matching manifest. Keep the installed choices selected. Use the same build to restore missing files or choose a newer compatible build to update. Disabled plugins stay disabled. If a file has changed locally, back it up and move it aside before retrying.
- **Reuse verified files** skips the generator and its downloads when the game build, data version, format, selected inputs and installed hashes still match. A missing vehicle file requires the native importer for your platform and verified dependencies. The launcher checks its cache before asking you for a download or local copy. A missing catalog can be regenerated offline or restored from a trusted local copy.
- **Uninstall** works without the ZIP. By default, the launcher keeps generated data for reinstalls. To remove that data too, select it explicitly before confirming. The launcher leaves settings, saves, modified files, pre-existing files, caches and any shared core still needed by another VIckiMOD plugin in place.

If you kept a vehicle import, select **Real Car Logos** again when reinstalling VIckiMOD Vehicles. Include the names option if you previously used it. For a new import or repair on Linux, use a current launcher and a matching package and manifest containing both importers.

## Verify and extract

These steps cover the combined ZIP. Skip them if you already extracted the individual packages.

Download `vickimod-win64.zip` and `SHA256SUMS.txt` from the same [VIckiMOD release](https://github.com/lugS0/VIckiMOD/releases). In PowerShell, compare the hash below with the ZIP entry. Stop if they differ.

```powershell
Get-FileHash -Algorithm SHA256 .\vickimod-win64.zip
Expand-Archive -LiteralPath .\vickimod-win64.zip -DestinationPath .\vickimod-package
Set-Location .\vickimod-package
```

The archive includes the core and shared data in `mods/`, nine plugins in `optional/` and standalone utilities in `tools/`. Keep the utilities, examples and disabled plugins out of the active plugin list. The checksum file inside the ZIP covers the individual files.

## Prepare Interiors and Vehicles

The ZIP includes a native Rust generator for each platform. It scans `common.rpf` and `levels.rpf` locally and writes a catalog and a private review list. A full scan for build 1.0.2.1 must produce 2,590 placements. Keep the review list outside `mods/`. Use `--jobs 2` to reduce CPU use.

To generate just the catalog without Python, run the command for your platform from the verified, extracted ZIP. Substitute your game folder.

**Windows x64**

```powershell
$Game = 'D:\Games\Title'
.\tools\vickimod-catalog.exe generate --game-dir $Game --out .\local\interiors_catalog.json
```

**Linux x64**

```sh
chmod u+x tools/vickimod-catalog
./tools/vickimod-catalog generate --game-dir "/path/to/game" --out ./local/interiors_catalog.json
```

### Prepare a complete mods folder

The optional setup script requires Python 3.11 or newer. Run it from the extracted package. Choose a new output folder each time. Setup reads local files, generates a separate `mods/` folder and never downloads data or changes your game. You can omit either feature.

On Linux x64, use the following command for a vehicle import. Set the executable bit if your extraction tool removed it. The PowerShell examples below use the same options.

```sh
chmod u+x tools/vickimod-logos
python3 -I -B tools/setup_mods.py --game-dir "/path/to/game" --logos-zip "/path/to/Vrais-Logos-Voitures-1.9.zip" --out ./prepared-vehicles
```

**Interiors with an existing catalog** is the simplest option when upgrading. Use a schema 1 catalog for game build 1.0.2.1, usually found at `mods\vickimod\catalog\generated\interiors_catalog.json` in the previous installation.

```powershell
python -I -B .\tools\setup_mods.py --catalog 'D:\Backup\interiors_catalog.json' --out .\prepared
```

To generate a new catalog and prepare the plugin together, run the setup script with `--generate-catalog`. It invokes the bundled Rust generator.

```powershell
$Game = 'D:\Games\Title'
python -I -B .\tools\setup_mods.py --game-dir $Game --generate-catalog --out .\prepared-interiors
```

**Vehicles with local assets** requires the [Real Car Logos v1.9 release ZIP](https://github.com/robin00795/gta6-real-car-logos/releases/tag/v1.9) containing `logos.pak`, the stock `data.rpf`, `levels.rpf`, `packs.rpf` and the three vehicle pools under `data\ttdb\vehicles`. Keep the release ZIP intact. To supply all 168 display names to other VIckiMOD plugins, save the raw [matching VEHICLES.md](https://github.com/robin00795/gta6-real-car-logos/blob/v1.9/docs/VEHICLES.md) and pass `--vehicle-list`. You can omit this option and still import the visuals and game text.

Setup verifies the original ZIP's SHA-256 before importing. If the check fails, download the `Vrais-Logos-Voitures-1.9.zip` release asset again. Source archives and repacked copies will fail this check. The full import occupies about 3.1 GiB. Allow additional space for the model cache created during play. You can prepare Vehicles without an interior catalog.

```powershell
$Game = 'D:\Games\Title'
$Logos = 'D:\Downloads\Vrais-Logos-Voitures-1.9.zip'
python -I -B .\tools\setup_mods.py --game-dir $Game --logos-zip $Logos --vehicle-list 'D:\Downloads\VEHICLES.md' --out .\prepared-vehicles
```

For **both plugins together**, pass `--catalog` or `--generate-catalog` on the same command as `--logos-zip`. For example, after setting `$Game` and `$Logos` above, run

```powershell
python -I -B .\tools\setup_mods.py --game-dir $Game --catalog 'D:\Backup\interiors_catalog.json' --logos-zip $Logos --out .\prepared-both
```

The importer reads the ZIP directly. It checks the pack and the matching game resources before writing the final catalog. Keep `vehicle-textures.vickimod`, `vehicle-assets/` and `real-car-logos-credits.txt` together in `mods/vickimod/`. Keep all generated data private. No third-party installer is needed. See the [vehicle guide](https://github.com/lugS0/VIckiMOD/blob/main/docs/07-optional-plugins.md#full-v19-import-without-driving) for labels and troubleshooting.

## Install and check

1. From the output you chose, copy `mods/` beside `vicki.exe` in a fresh VIcki installation. If you skipped setup, use the extracted `mods/` folder directly and choose plugins from `optional/`. With only the core installed, gameplay plugins stay inactive.
2. Put each selected `.asi` directly beside `mods/vickimod_core.dll`. Keep `mods/vickimod/` intact. Setup already selects the ASIs for the data it prepared. Copy other plugins individually. The co-op server belongs in `tools/`.
3. Open the launcher, go to **Mods**, enable **Native mods** and verify the selected files. Start a test save. Check `mods/vickimod/logs/vickimod_core.log` for plugin registration and bridge status. A loaded plugin can still lack a required catalog or host interface.
4. To customize GPS, Districts, Story or Vehicles, copy `name.example.json` to `name.json` in `mods/vickimod/`, edit it and restart. Story changes can persist in saves. Test on a copy.

## Reuse a vehicle import on update

For a launcher-managed installation, use [Update or repair](#manage-a-launcher-installation). The following steps cover manual installations.

To upgrade from v1.7, run [setup](#prepare-interiors-and-vehicles) with the v1.9 ZIP and skip the reuse steps below. Keep the previous folder as a backup.

An ordinary VIckiMOD update can reuse a complete v1.9 import for the same game build and vehicle data format. The plugin reads the converted files directly. Keep a private backup of the original ZIP for repairs and fresh installations. Check the new release notes for compatibility before updating.

1. Prepare a fresh `mods/` folder from the new package. Skip `--logos-zip`. You can still use `--catalog` to reuse your Interiors catalog.
2. Copy the **new** `optional/vickimod_vehicles.asi` next to the **new** `mods/vickimod_core.dll`.
3. Copy `vehicle-textures.vickimod`, `vehicle-assets/` and the credits file, if present, from your previous `mods/vickimod/` into the new `mods/vickimod/`. Keep the import together. Skip the `vehicle-assets/stream/` cache. The plugin recreates it during play.
4. Restore any custom `vehicles.json` separately. Check a known vehicle on a test save before retiring the old installation.

Run a fresh import if the data is missing or damaged, or if a release requires a new format. A different game build or logo pack needs explicit support from the importer. Downloading the newest upstream pack automatically can break compatibility.

## Update or roll back

Keep the old installation until the new one works. Back up `mods/vickimod/saves/` with the matching game saves. Restore your settings and compatible data selectively. Copying over an old installation can leave old plugins active. Avoid mixing cores and ASIs from different versions or combining competing vehicle providers. Disable **Native mods** to isolate a problem. To roll back, close the game and launcher and restore the previous folder and matching saves together.
