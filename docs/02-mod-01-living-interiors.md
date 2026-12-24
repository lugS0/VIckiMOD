# Living Interiors design

> **Design archive.** This document records early plans and may use older names. See the [current plugin list](../README.md#choose-your-plugins) and [installation guide](installation.md) for available features and files.

---

## 1. World Scope & Physicality (Base-Game Non-DRM Scope)

- **Target Corpus:** All walkable and externally reachable placements across the **`2,590` `CMloInstanceDef` world instances** (`1,704` placed `CMloArchetypeDef` interiors, `540,665` interior entities) in `levels.rpf`.
- **Strict World-Space Rule (No Pocket-Dimension Warps):**
  - **Excludes** the `2` unplaced `CMloArchetypeDef` interiors and broken/cutscene-only shells.
  - Every unlocked interior exists physically in the open world—you can walk through street doors, climb onto roofs, or **parachute onto high-rise balconies/terraces** and enter through exterior balcony doors.
- **Velocity-Lookahead Pre-Streaming:**
  - `vickimod_core.dll` projects the player's velocity vector so high-speed approaches (driving, helicopter, or skydiving/parachuting toward a balcony) stream the target MLO, activate its furnished `CMloEntitySet`, and unlock exterior balcony/roof doors *before* touchdown.

---

## 2. Elevator & Multi-Floor Traversal Hierarchy

Traversal across multi-story buildings follows a strict physicality-first fallback chain:
1. **Priority 1 — Physical Architecture:** Unlock physical stairwells, roof-access doors, and balcony/terrace doors first.
2. **Priority 2 — Native Moving Elevators:** Unlock Rockstar's built-in physical moving elevator cabs (`ELEVATORS_AMERICAS`, e.g., Pegassi Towers).
3. **Priority 3 — Synthetic Elevator Fallback:** Add a diegetic floor-picker prompt at static elevator doors **only** when a building physically contains a real placed upper/lower walkable MLO floor with neither accessible stairs nor a native moving cab.

---

## 3. Mission Safety & Existing Lock Mechanics

- **Freeroam-Open, Mission-Safe:** In freeroam, sealed and story-locked doors are opened or made breachable. Whenever an active story mission claims an interior, `interiors.asi` yields door states, entity sets, and NPC spawns back to Rockstar's scripts.
- **Preserve In-World Lock Mechanics:** Existing interactive locks—such as keypad-code discovery garages (`6156`, `2727`, `120113`) and breachable doors—keep their intended gameplay mechanics instead of being blindly forced open.

---

## 4. Furnishing & `CMloEntitySet` State Management

- **Curated Functional Defaults:** Many MLOs load as empty `limbo` shells unless their furnished `CMloEntitySet` hash is toggled on (e.g., `bvh.md` documents MLOs with multiple mutually exclusive entity sets). `interiors.asi` activates a curated, non-conflicting furnished entity set for empty/unlisted shells.
- **Story-State Respect:** Respects story-altered aftermath states on the active save by default.
- **Inter-Mod Override Hook:** Registers a per-interior state override hook in `vickimod_core.dll` so future Property (`properties.asi`) and Robbery (`robberies.asi`) mods can claim an interior and swap its `entitySet` cleanly.

---

## 5. Living Schedules, Off-Hours Breaching & Graduated Stealth

### Day/Night Schedules
- Context-aware ambient NPCs and interior audio driven by time-of-day and venue category:
  - **Vanilla businesses** keep their native staff and goods. Mod 01 excludes generated NPCs, loot, interaction props and commercial alarms. Room access stays available through the F11 inspector. The room selector tests estimated room centers and offers a return trip without changing lock states.
  - **Other public and commercial venues** can have staff and patrons during open hours and light staffing after hours.
  - **Private Residences:** Residents on home/sleep schedules.
  - **Restricted / Gang / Industrial:** Context-appropriate guards or workers.

### Door Behavior by Time & Zone
- **Open Public Hours:** Doors swing/push open silently with **zero UI clutter**.
- **Closed Hours & Private Homes:** Doors lock in a **diegetic breachable state** with three organic approaches:
  1. **Quiet Breach:** Native lockpick minigame (`INPUT_LOCKPICK_*`).
  2. **Loud Breach:** Kick, pry, or shoot the lock (generates noise).
  3. **Stealth Bypass:** Sneak in via an unlocked roof hatch, balcony door, or back entrance.

### Graduated Detection & Law Escalation (No Psychic Cops)
- Quiet breaches stay undetected unless witnessed or heard.
- **Non-Hostile Civilians / Staff:** Issue a *"leave now"* grace warning before attempting an **interruptible 911 phone call**.
- **Armed Guards / Gang Members:** Fight directly on detection.
- **Commercial / High-Security Alarms:** Trigger a **delayed police dispatch** rather than instant psychic wanted stars.

---

## 6. Native Burglary Props, Economy & Furniture Interactions

### Physical Burglary & Fencing Loop (Zero Gear-Upgrade Bloat)
- **No Invented Tool-Upgrade RPG Trees:** Mod 01 introduces **zero** new breach-gear shops or tool-upgrade money sinks. (Earning and spending cash at scale is the focus of Mod 02 Properties and Mod 03 Vehicles.)
- **Real 3D GTA VI Props:** Spawn physical cash stacks, drug bricks, jewelry, safes, medical items, snacks, and ammo inside appropriate rooms using native pickup animations and native lockpick/safe minigames.
- **Native Loot Slots & Fencing:**
  - Loose cash, ammo, and snacks apply immediately on pickup.
  - Physical contraband (drugs, jewelry, high-value items) goes into GTA VI's native carry/loot slots (`INPUT_LOOT` / `INPUT_HUD_QUICK_SELECT_DROP_TARGET_LOOT`) to be fenced at existing **Pawn Shops** (`Martez Empeños`, `Zenon's Pawn Shop`, `Vice City Gun & Pawn`, `Pawn & Gun`) and garage **Fence drop-offs**.

### Diegetic Furniture & Prop Interactions
- Where matching props exist inside rooms, players can sit on chairs/couches, rest on beds, use mirrors/wardrobes, and toggle interior radios.

---

## 7. Persistence, Restock Timers & Heat

- **Save-Synced Sidecar (`JSAV` v3):** State is persisted per active save slot (`SARC0000`–`SARC0015`) in a sidecar JSON file managed by `vickimod_core.dll`.
- **Multi-Day Cooldowns:** Looted containers, cracked safes, and forced locks remain depleted across saves for several in-game days before restocking.
- **Temporary Heat:** Recently burglarized venues temporarily post heightened security (extra locks or guards) before cooling back down to baseline.

---

## 8. Discovery UX & Native UI

- **Zero Default Map Clutter:** Unlocked street doors push open naturally with no floating markers or map spam.
- **Native RAGE Prompts:** Context prompts (auto-matching PC keycaps and controller glyphs per `KEYMAP-ACTIONS.md`) appear only up close at breachable doors, safes, lootable props, interactive furniture, and fallback elevators.
- **Location Naming & Optional Discovery Map Toggle:**
  - The `349` placed MLOs omitted from `LocationNameLoopkup` receive clean HUD location banners upon entry.
  - An optional map toggle lets players view interiors they have organically discovered.
- **Native map areas** use the [shared map API](native-map-areas.md) for explicit highlights. Footprints have no effect on security. Map tracing and the separate F11 inset require the map developer flag.

---

## 9. Authoring Pipeline Across `2,590` Placements (`540,665` Entities)

1. **Offline Python Auto-Generator:**
   - Extends `world_interior_names.py`, `world_archetypes.py`, and `world_index.py` to classify all `2,590` `CMloInstanceDef` placements, `CMloRoomDef` room boxes, and `540,665` interior entities from `levels.rpf` + `common.rpf`.
   - Auto-generates baseline JSON profiles: venue category, open/closed hours, furniture interaction anchors, NPC schedule nodes, and loot spawn candidates.
2. **Bespoke JSON Overrides:**
   - Hand-authored overrides layered cleanly on top for flagship landmarks (`*_BESPOKE`, Giorgio's Penthouse, ShoreFront Banks, and the 39 gang compounds/shop fronts).
3. **Live In-Game Dev Inspector:**
   - Hotkey-toggled D3D12 inspector inside `vickimod_core.dll` to inspect room/door hashes, flip `CMloEntitySet` flags live, test NPC/loot spawns, and save JSON tweaks directly to disk with instant hot-reload.

---

## 10. Appendix — `/grill-me` Decision Log

| # | Design Branch | Decision |
| :-: | :--- | :--- |
| 1 | **World Scope** | Walkable street-level + externally reachable (parachute/balcony/roof) `2,590` placed MLOs; exclude `2` unplaced MLOs & broken cutscene shells. |
| 2 | **Elevators** | Stairs/balconies & native `ELEVATORS_AMERICAS` cabs first; synthetic floor-picker prompt at static elevator doors *only* when a real placed MLO floor has no stairs or native cab. |
| 3 | **Mission Safety & Locks** | Freeroam-open, mission-safe (yield to active missions); preserve working in-world mechanics like keypad-code garages. |
| 4 | **Entity Sets** | Curated furnished/functional entity sets for empty shells; respect story-altered aftermath states; expose per-interior override API for future mods. |
| 5 | **In-Room Content** | Day/night ambient NPCs & audio + zone-based trespassing/security + diegetic furniture use + physical burglary/scavenging props. |
| 6 | **Off-Hours & Private Doors** | Public venues open freely during business hours; off-hours venues & private homes lock in a breachable state (lockpick, loud force/shoot, or unlocked balcony/roof/back door). |
| 7 | **Stealth & Law** | Graduated stealth (no psychic cops): quiet breaches undetected; civilians warn before interruptible 911 call; guards fight; alarms trigger delayed police dispatch. |
| 8 | **Economy Clarification** | Post-story *does* need money loops (vanilla lacks money sinks); Mod 01 avoids invented tool-upgrade sinks, leaving major cash sinks to Mod 02 Properties & Mod 03 Vehicles. |
| 9 | **Burglary Props & Fencing** | Native GTA VI burglary loop: real 3D props (cash, drug bricks, jewelry, safes, meds, ammo); loose cash/ammo instant, contraband/jewelry via native carry/loot slots to Pawn Shops & Fences. |
| 10 | **Persistence & Heat** | Save-synced (`JSAV` sidecar) multi-day in-game restock cooldowns + temporary post-hit security heat. |
| 11 | **Discovery UX** | Zero default map clutter; silent open doors; close-range prompts; clean HUD names for `349` unlisted MLOs; optional discovered-interiors map toggle. |
| 12 | **Authoring Pipeline** | Hybrid offline Python 540k-entity auto-generator + bespoke JSON overrides + live hotkey In-Game Dev Inspector. |
| 13 | **Runtime Architecture** | Zero-dependency standalone Rust (`vickimod_core.dll` + modular `.asi` plugins + hot-reloadable JSON), avoiding VISE/Luau overhead & DirectStorage size-cap limits. |
| 14 | **Codebase Structure** | Rust workspace with shared `vickimod_core.dll` (hooks, natives, spatial grid, `JSAV` sync, inter-mod registry) + `interiors.asi` (and later `properties.asi`, `robberies.asi`, `coop.asi`). |
| 15 | **UI Style** | Native GTA VI context prompts (matching PC/controller glyphs), native lockpick/safe minigames, and HUD banners; custom D3D12 overlay reserved for Dev Inspector & temporary fallbacks. |
