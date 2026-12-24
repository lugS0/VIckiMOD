# Six Mods

Six Mods adds modular gameplay features to **Grand Theft Auto VI** running through [Six VODKA](https://github.com/lugS0/six-vodka). The shared core loads alongside the plugins you choose. Six VODKA and Six Mods have separate downloads and version numbers.

[Download](https://github.com/lugS0/six-mods/releases) · [Installation](docs/installation.md) · [Controls](docs/controls.md) · [Build from source](docs/building.md) · [Changes](CHANGELOG.md)

## Start here

You need **Windows x64**, the **Xbox Series 1.0.2.1** game files and a compatible Six VODKA build with native mods enabled. Test the game without plugins first. Linux through Proton or Wine needs in-game testing.

If your launcher offers **Mods → Install mod → Browse Six Mods**, you can [choose individual plugins](docs/installation.md#install-with-the-launcher) from a signed release. Use **Check for updates** when available to compare releases and reuse verified ZIPs. The combined ZIP with its signed manifest supports Core, Interiors and Vehicles. See [managing a launcher installation](docs/installation.md#manage-a-launcher-installation) for repairs and removal.

For manual installation, follow these steps.

1. [Download Core and individual plugins](docs/installation.md#download-individual-plugins) or get the combined `six-mods-win64.zip`. Get `SHA256SUMS.txt` from the [same release](https://github.com/lugS0/six-mods/releases). If a release is unavailable, [build a local preview](docs/building.md).
2. [Verify and extract the ZIP](docs/installation.md#verify-and-extract). Close the game and launcher and back up your game saves and old `mods/` folder.
3. Choose plugins from `optional/` or [prepare Interiors and Vehicles](docs/installation.md#prepare-interiors-and-vehicles) with the included setup script. It generates data from your local inputs and selects the matching plugins.
4. Copy the resulting `mods/` folder beside `vodka.exe`. You should see `mods/six_core.dll`, your selected `.asi` files and `mods/six_mods/`. In the launcher, open **Mods**, enable **Native mods** and check the list.

Install one plugin at a time on a test save. Native plugins run code on your PC. Keep the core and ASIs from the same release together.

## Choose your plugins

| Plugin | What to expect |
| --- | --- |
| `six_interiors.asi` | Interior access, room checks and interactions. Requires a compatible local interior catalog. |
| `six_vehicles.asi` | Vehicle labels and optional texture and model replacements. The visual replacements need a [local import](docs/07-optional-plugins.md#full-v17-import-without-driving). |
| `six_gps.asi` | Waypoint routing and arrow preferences. |
| `six_districts.asi` | District banners when re-entering areas. |
| `six_story.asi` | Opt-in story and relationship settings. Changes can persist in saves. |
| `six_properties.asi` | Experimental property and garage interactions. |
| `six_robberies.asi` | Development build for robbery scenarios. |
| `six_activities.asi` | Development build for side activities. |
| `six_coop.asi` | Experimental co-op client. The separate coordinator is in `tools/`. Use an isolated profile. |

The public ZIP excludes game data and third-party vehicle assets. For Interiors, reuse a compatible catalog or generate one from your game files. The launcher can run the bundled Rust scanner and vehicle importer offline with separate approvals on Windows or Linux x64. The game plugins remain Windows binaries. A first full Vehicles import needs the original Real Car Logos v1.7 release ZIP. [Compatible updates can reuse the converted files](docs/installation.md#reuse-a-vehicle-import-on-update) without downloading the pack again. With VODKA host v1, [choose which vehicle changes to enable](docs/07-optional-plugins.md#vodka-provider-settings) without repeating the import.

## Build a gameplay mod

Start with the [Six SDK guide](docs/sdk-getting-started.md) and build the
[standalone Workshop example](examples/six-workshop/) without the game.
The [support matrix](docs/sdk-readiness.md) distinguishes the Core v7
binary interface, optional host services and validation-only native writes.
Use the [API reference](docs/sdk-reference.md) to find a service or the
[migration guide](docs/sdk-migration.md) to update a plugin.

## Troubleshooting and development

- Check `mods/six_mods/logs/six_core.log` for registration and bridge errors. If a problem occurs, disable **Native mods** and compare. See the [Six VODKA loading guide](https://github.com/lugS0/six-vodka/blob/custom-pack/docs/modding.md).
- [Controls and diagnostics](docs/controls.md) · [Plugin settings and vehicle imports](docs/07-optional-plugins.md) · [Native map highlights](docs/native-map-areas.md)
- [Six SDK economy and inventory API](docs/native-economy.md#economy-sdk) · [Developer Playground](docs/playground.md)
- [Build and test](docs/building.md) · [Release process](docs/releasing.md) · [Architecture and design notes](docs/README.md)
- [Report a problem](https://github.com/lugS0/six-mods/issues). Include the game, Six Mods and Six VODKA versions, enabled plugins and reproduction steps. Remove personal paths from logs. Keep game files, converted assets and saves private.

Six Mods is licensed under [GPL-3.0-or-later](LICENSE). See [third-party notices](docs/feature-notices.txt) for credits and additional licenses.
