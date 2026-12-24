# Native map areas

VIckiMOD Core registers a polygon with the game for the pause map and minimap. One marker spans the outdoor and indoor views. Its outline is a convex hull, so it can cover gaps between rooms. Security uses separate 3D room checks.

## Highlight a catalog placement

Create `catalog/map_areas.json` in the repository before staging, or edit `mods/vickimod/catalog/map_areas.json` in the runtime. The file is optional. For example, this selects Vice Vinyl in the v1.0.2.1 catalog.

```json
[
  { "placement_id": 565, "archetype_hash": 165546424, "style": "building_blue",
    "padding": { "walls": 1.0, "below": 4.0, "above": 8.0 } }
]
```

Mod 01 checks both IDs and calculates the footprint from the transformed corners of every non-limbo room. The optional padding is in metres along the building's local axes. Each field defaults to zero. `walls` expands the sides of each room before rotation, `below` lowers the bottom and `above` raises the top. The padded hull is shared across both map views, so it can extend beyond the room layout indoors. It is an approximation of the building exterior. VIckiMOD keeps the area registered across the doorway. The game controls how each style renders.

| Preset | Intended use |
| --- | --- |
| `building_blue` | Highlight a building beneath an existing pin with a native blue area style. |
| `compound` | Reuse the yellow illegal-activity style. The game can draw an extra badge on a custom polygon. |
| `jewelry` | Reuse the green robbery style. The game's own robbery scripts can hide their markers indoors. |

The generic area style inherits `COLOR_OBJECTIVE`. In the Vice Vinyl test the game rejected `_BLIP_OVERRIDE_COLOUR` and drew mission pink. The `building_blue` preset selects its child `0x15EA34C9`, which defines `COLOR_BLUE` (`0x20D8288E`) directly. It adds no separate point marker. VIckiMOD reads the two area creation flags from the first published bank polygon (style `0x50E51B78`, category `0x1F5E72FD`) when available. Otherwise both flags default to false. The log records the source area ID, flags and requested vertical range. Visibility is independent of discovery and pin filters.

Reserve existing game colors for matching existing destinations. Before assigning colors to new mod categories, check for conflicts with quests (including purple), robberies, illegal activities and shops on both maps.

With the updated core and plugin loaded, edit the **runtime** file during play. Mod 01 checks it about every 2.5 seconds. Change the style, remove a placement or use `[]` to hide all Mod 01 markers. Deleting the file also hides them. Malformed JSON and duplicate placement IDs preserve the last accepted configuration. A placement with an incorrect archetype is skipped. Staging copies the repository file when present and otherwise leaves local settings intact.

Allow time in free roam for the map to populate and a stable script to run. For Vice Vinyl, compare the roof and street-facing walls with the nearby bank. Check both maps inside and after exiting. Confirm the original pin remains alone. Save `[]` to hide the footprint and restore the example to bring it back. After loading a save, check that there are no duplicates. Changing the geometry or creation flags requires confirmed removal before adding a replacement.

## Register an area from a plugin

Use your module's channel and a stable numeric key. For a padded building, use `MapArea::for_interior_padded(channel, profile, style, padding)` with `AreaPadding`. For an unpadded interior, call `MapArea::for_interior(channel, profile, style)` with an `&InteriorProfile`. The placement ID becomes the key. To supply world coordinates directly, use `footprint`. The final two arguments are the bottom elevation and height in metres.

```rust
use vickimod_sdk::abi::PLUGIN_CHANNEL_ACTIVITIES;
use vickimod_sdk::native_map::{AreaStatus, AreaStyle, MapArea};

fn highlight_site(site_id: u32, corners: &[[f32; 2]]) -> AreaStatus {
    let Some(area) = MapArea::footprint(
        PLUGIN_CHANNEL_ACTIVITIES, site_id, AreaStyle::Compound, corners, 2.0, 7.5,
    ) else {
        return AreaStatus::Invalid;
    };
    area.submit()
}
```

Submit once after connecting to Core. For discovery-based visibility, submit when the player discovers the site. Core copies the request, waits for the gameplay map and a stable script owner, checks both native registries for ID conflicts and verifies the shape before adding the blip. Plugins do not need a game-thread callback. The optional `vickimod_core_map_area_v1` and `vickimod_core_update_map_area_v1` exports leave the v7 plugin table unchanged.

- `area.show()` and `area.submit()` request a visible marker. `area.hide()` removes the visible marker while retaining the polygon.
- For a color change, build `let next = area.with_style(AreaStyle::Jewelry)` and call `area.replace(&next)`. For a geometry change, construct `next` with the same channel and key and new points. Both operations request a visible result.
- Retain the new descriptor when the request returns `Queued` or `Created`. An older descriptor cannot silently hide a newer one. Repeat the same operation to check progress. Calling `show()` after `hide()` requests visibility again.

A replacement that changes the footprint or creation flags first withdraws the old marker. After the pool confirms removal, Core checks the registered polygon identity, updates the shape if needed and adds the marker again.

| Status | Meaning |
| --- | --- |
| `Queued` | Waiting for the owner, native operation or confirmation of removal. |
| `Created` | The marker has a native handle. Rendering depends on the game. |
| `Hidden` | No visible marker is registered for this request. |
| `Unavailable` | The export is missing, hooks are disabled or the build checks failed. |
| `Invalid` | The descriptor failed validation. The SDK constructors return `None` for invalid geometry, including hulls outside 3–32 vertices. |
| `Conflict` | An existing request has the same ID but different geometry or style. |
| `Full` | The process has accepted 32 distinct requests across all plugins. |
| `Failed` | The requested operation failed. Check `mods/vickimod/logs/vickimod_core.log` for the area ID. |

## Script ownership and recovery

[VIckiMOD Core’s script context manager](../crates/vickimod-core/src/script_context.rs) observes a game script on two ticks at least 120 gameplay ticks apart. It dispatches one job at interpreter entry. A job can request a stable script or require the exact owner of a resource. The manager compares the thread address, native thread ID, script name hash and current resource container. Saved addresses are identity values only. The original script continues after the callback.

The map client keeps the requested state independently of the native handle. On a load it cancels pending dispatch and waits for gameplay to resume. Two consecutive observations of a missing handle in a populated global pool allow recovery. A script-local existence check alone cannot establish disappearance. If the handle remains live but its owner stops running, updates wait for the owner or for confirmed cleanup. Core never transfers a live marker to a different script.

The process retains up to 32 distinct polygon IDs, including hidden ones. Hiding and showing the same area reuses its slot. Fully releasing the game's polygon allocation still requires ending the session. The game build and all required native handlers must pass the runtime checks.

## Diagnostics

Set `VICKIMOD_DEV_MAP=1` or create `mods/vickimod/dev_map.enabled` before launch. An explicit `VICKIMOD_DEV_MAP=0` disables both diagnostics even when the file exists.

- The core log records regional colors, nearby blips, player position, native interior and room IDs, occupancy changes and wanted requests. Look for `native_map` to correlate a queued ID with the returned handle or an error.
- **F11 → Mod 01 → Venue Map** toggles a separate north-up view of nearby catalog rooms. It starts hidden and shows only the mod's managed categories. Close the inspector to see it.

For an in-game check, compare the pause map and minimap on the sidewalk, inside and after exiting. A handle in the log confirms registration. Check the rendered tint separately, especially when the floor shows through the minimap.
