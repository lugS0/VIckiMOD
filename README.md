# <img src="docs/brand/vicki.svg" width="48" alt=""> VIckiMOD

VIckiMOD adds modular gameplay features to **Grand Theft Auto VI** running through [VIcki](https://github.com/lugS0/VIcki). The shared core loads alongside the plugins you choose. VIcki and VIckiMOD have separate downloads and version numbers.

[Download](https://github.com/lugS0/VIckiMOD/releases) · [Installation](docs/installation.md) · [Controls](docs/controls.md) · [Build from source](docs/building.md) · [Changes](CHANGELOG.md)

Use a clean mods folder for this release. Rebuild native plugins against VIckiMOD SDK and the bundled VIcki API. Earlier binaries, sidecars and release manifests are incompatible.

## Start here

You need **Windows x64**, the **Xbox Series 1.0.2.1** game files and a compatible VIcki build with native mods enabled. Test the game without plugins first. Linux through Proton or Wine needs in-game testing.

If your launcher offers **Mods → Install mod → Browse VIckiMOD**, you can [choose individual plugins](docs/installation.md#install-with-the-launcher) from a signed release. Use **Check for updates** when available to compare releases and reuse verified ZIPs. The combined ZIP with its signed manifest supports Core, Interiors and Vehicles. See [managing a launcher installation](docs/installation.md#manage-a-launcher-installation) for repairs and removal.

For manual installation, follow these steps.

1. [Download Core and individual plugins](docs/installation.md#download-individual-plugins) or get the combined `vickimod-win64.zip`. Get `SHA256SUMS.txt` from the [same release](https://github.com/lugS0/VIckiMOD/releases). If a release is unavailable, [build a local preview](docs/building.md).
2. [Verify and extract the ZIP](docs/installation.md#verify-and-extract). Close the game and launcher and back up your game saves and old `mods/` folder.
3. Choose plugins from `optional/` or [prepare Interiors and Vehicles](docs/installation.md#prepare-interiors-and-vehicles) with the included setup script. It generates data from your local inputs and selects the matching plugins.
4. Copy the resulting `mods/` folder beside `vicki.exe`. You should see `mods/vickimod_core.dll`, your selected `.asi` files and `mods/vickimod/`. In the launcher, open **Mods**, enable **Native mods** and check the list.

Install one plugin at a time on a test save. Native plugins run code on your PC. Keep the core and ASIs from the same release together.

## Choose your plugins

| Plugin | What to expect |
| --- | --- |
| `vickimod_interiors.asi` | Interior access, room checks and interactions. Requires a compatible local interior catalog. |
| `vickimod_vehicles.asi` | Vehicle labels and optional texture and model replacements. The visual replacements need a [local import](docs/07-optional-plugins.md#full-v17-import-without-driving). |
| `vickimod_gps.asi` | Waypoint routing and arrow preferences. |
| `vickimod_districts.asi` | District banners when re-entering areas. |
| `vickimod_story.asi` | Opt-in story and relationship settings. Changes can persist in saves. |
| `vickimod_properties.asi` | Experimental property and garage interactions. |
| `vickimod_robberies.asi` | Development build for robbery scenarios. |
| `vickimod_activities.asi` | Development build for side activities. |
| `vickimod_coop.asi` | Experimental co-op client. The separate coordinator is in `tools/`. Use an isolated profile. |

The public ZIP excludes game data and third-party vehicle assets. For Interiors, reuse a compatible catalog or generate one from your game files. The launcher can run the bundled Rust scanner and vehicle importer offline with separate approvals on Windows or Linux x64. The game plugins remain Windows binaries. A first full Vehicles import needs the original Real Car Logos v1.7 release ZIP. [Compatible updates can reuse the converted files](docs/installation.md#reuse-a-vehicle-import-on-update) without downloading the pack again. With VIcki host v1, [choose which vehicle changes to enable](docs/07-optional-plugins.md#vicki-provider-settings) without repeating the import.

## Build a gameplay mod

Start with the [VIckiMOD SDK guide](docs/sdk-getting-started.md) and build the
[standalone Workshop example](examples/vickimod-workshop/) without the game.
The [support matrix](docs/sdk-readiness.md) distinguishes the Core v7
binary interface, optional host services and validation-only native writes.
Use the [API reference](docs/sdk-reference.md) to find a service or the
[migration guide](docs/sdk-migration.md) to update a plugin.

## Troubleshooting and development

- Check `mods/vickimod/logs/vickimod_core.log` for registration and bridge errors. If a problem occurs, disable **Native mods** and compare. See the [VIcki loading guide](https://github.com/lugS0/VIcki/blob/main/docs/modding.md).
- [Controls and diagnostics](docs/controls.md) · [Plugin settings and vehicle imports](docs/07-optional-plugins.md) · [Native map highlights](docs/native-map-areas.md)
- [VIckiMOD SDK economy and inventory API](docs/native-economy.md#economy-sdk) · [Developer Playground](docs/playground.md)
- [Build and test](docs/building.md) · [Release process](docs/releasing.md) · [Architecture and design notes](docs/README.md)
- [Report a problem](https://github.com/lugS0/VIckiMOD/issues). Include the game, VIckiMOD and VIcki versions, enabled plugins and reproduction steps. Remove personal paths from logs. Keep game files, converted assets and saves private.

VIckiMOD is licensed under [GPL-3.0-or-later](LICENSE). See [third-party notices](docs/feature-notices.txt) for credits and additional licenses.
