# Six Mods changes

## 0.1.0

- Separate downloads for Six Core and each plugin. The combined launcher package remains available. Releases include a signed package index and launcher manifest.
- Windows x64 core and nine individually selectable plugins for Six VODKA and game build 1.0.2.1.
- Prepare Interiors from a compatible catalog or local scanner. Import Vehicles from a local Real Car Logos v1.7 ZIP and matching game files.
- Includes the optional co-op coordinator, example settings and third-party notices. Co-op still needs separate in-game testing.
- Six Core keeps binary interface version 7. Plugin authors can check optional services with `Capabilities::detect()`. Use matching Core and plugin versions and back up saves before updating.
- Player packages exclude Playground, the Workshop example and validation-only Core builds. Native payment and physical loot experiments require an isolated developer profile.
