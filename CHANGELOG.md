# VIckiMOD changes

## 0.1.0-rc.2

This VIckiMOD release candidate requires the matching VIcki host API in VIcki 1.0.0-rc.3. Back up saves and use a fresh mods folder. Previous plugins and mod sidecars are incompatible. Gameplay with the renamed plugins still needs testing.

- Windows release checks now handle short temporary directory names without relaxing asset verification.
- Separate downloads for VIckiMOD Core and each plugin. The combined launcher package remains available. Releases include a signed package index and launcher manifest.
- Windows x64 core and nine individually selectable plugins for VIcki and game build 1.0.2.1.
- Prepare Interiors from a compatible catalog or local scanner. Import Vehicles from a local Real Car Logos v1.7 ZIP and matching game files.
- Includes the optional co-op coordinator, example settings and third-party notices. Co-op still needs separate in-game testing.
- VIckiMOD Core uses binary interface version 7. Rebuild with the bundled SDK, use `VICKIMOD_*` flags and install in a clean mods folder. Plugin authors can check optional services with `Capabilities::detect()`. Use matching Core and plugin versions and back up saves before updating.
- Player packages exclude Playground, the Workshop example and validation-only Core builds. Native payment and physical loot experiments require an isolated developer profile.
