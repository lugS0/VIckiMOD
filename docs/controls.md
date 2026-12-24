# Gameplay controls and diagnostics

The plugins use the game's input actions. Follow the in-game prompt if you changed your key bindings. The defaults below apply when the corresponding plugin and interaction are available.

| Action | Keyboard | Controller | Interiors | Properties |
| --- | --- | --- | --- | --- |
| `INPUT_LOOT` | E | Y | Use an elevator or prop, take loot or sell items at a fence | Buy at a sign or summon a vehicle |
| `INPUT_VEH_EXIT` | Hold F | Y | Pick an eligible lock or open a safe | |
| `INPUT_DETONATE` | G | D-pad right | Force a locked door | Press twice within four seconds to remove a stored vehicle or sell a property |
| `INPUT_SHOVE` | R | X | Interrupt a witness call when available | |
| `INPUT_SWITCH_SHOULDER` | X | D-pad left | Drop a carry bag | |
| `INPUT_REVEAL_HUD` | Z | D-pad down | Cycle elevator floors | Cycle the selected garage bay |
| `INPUT_VEH_HORN` | E in a vehicle | L3 | | Store or replace a vehicle at an owned bay |

## Interior access and security

A map footprint alone does not establish entry. VIckiMOD compares the player and collision interior IDs, a valid room and a unique catalog placement. Passive reporting also needs a visible witness in the same room. The current bridge supplies no NPC visibility data for that check. The game can still report crimes, and deliberate breaches and safe theft can trigger commercial alarms. Leaving preserves existing wanted stars.

Native businesses keep their staff and shop controls. Unclassified and keypad locations skip automatic content, forced entry and synthetic elevator shortcuts. Review unclassified locations in `catalog/generated/interiors_catalog.review.json` after generation. The review file is produced before overrides. Set `preserve_native_keypad` for a puzzle door in `catalog/overrides/`. Use both `placement_id` and `archetype_hash` for a specific instance.

## Test controls

- **F11** opens the developer tools. Release builds leave the VIckiMOD developer overlay off by default. Debug builds and the copied 7d validation profile enable it. Set `VICKIMOD_DEV_INSPECTOR=1` to opt in elsewhere or `VICKIMOD_DEV_INSPECTOR=0` to disable it. `VICKIMOD_CORE_NO_OVERLAY=1` takes precedence. `VICKIMOD_INSPECTOR_VK` changes the toggle key.
- On the home screen use **Left / Right** for sections, **Up / Down** for tools and **Enter** to open one. **Backspace** returns home or closes the home screen. **Page Up / Page Down** switch tools in the current section. F11 closes and resumes the last screen.
- **F9** cycles the VIcki monitor and, when enabled, VIckiMOD discovery radar. **F10** opens VIcki settings and suspends the VIckiMOD controls.
- In free roam, use **Interiors → Room access** inside a native business or within 12 m of the entrance. Select a room with the arrow keys and Enter. Choose **Return** to go back. This teleports to an estimated room center, which can land in scenery. Door locks stay unchanged.
- **Properties** includes development controls for the story gate, garages, test vehicles and funds. `VICKIMOD_STORY_GATE_OVERRIDE=post_story` can override the campaign gate. Use a disposable save.
- For [native map highlights](native-map-areas.md), use `mods/vickimod/catalog/map_areas.json`. Set `VICKIMOD_DEV_MAP=1` before starting to enable tracing and the inspector inset.

[Back to VIckiMOD](../README.md)
