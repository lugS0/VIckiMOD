# Original shared core design

> **Design archive.** This document records early plans and may use older names. See the [current plugin list](../README.md#choose-your-plugins) and [installation guide](installation.md) for available features and files.

---

## 1. Chosen Stack & Rationale

- The **Rust** workspace follows VIcki and `larp-ultrawide` pattern-scanning conventions. See [Cargo.lock](../Cargo.lock) for dependencies. The original design proposed these components.
  1. **`vickimod_core.dll`** — A single shared host runtime dropped into VIcki's `mods/` folder.
  2. **Modular `.asi` plugins** — `interiors.asi` first, followed by `properties.asi`, `robberies.asi`, `activities.asi`, and `coop.asi`.
  3. **`vickimod_coop_server.exe`** — Lightweight FiveM-style authoritative world coordinator & entity arbitrator for Mod 04 Co-Op (auto-launched in-game or run headless 24/7).
  4. **Hot-reloadable JSON catalogs** — Data-driven interior profiles, entity-set mappings, schedules, loot tables, `missions_coop.json`, and live Dev Inspector overrides.

### Trade-Off Rationale
- **Standalone Native Rust vs. VISE + Luau Hybrid:**
  - **Performance:** Native Rust incurs **`~0.01–0.03 ms/frame`** overhead (effectively zero FPS loss) with zero VM tick, zero FFI marshaling, and zero GC micro-spikes (compared to `~0.05–0.20 ms/frame` for a tightly culled C++/Luau hybrid, or `0.5–1.5 ms/frame` if polling across FFI).
  - **Zero External Dependencies:** Players do not need to install `xinput1_4.dll`, `vise_core.dll`, or `vise-luau.asi`.
  - **Iteration Speed:** While compiled gameplay logic requires a ~42s VIcki restart, **all JSON catalogs and In-Game Dev Inspector edits hot-reload live** without restarting.
- **Why Not VIcki `dstorage.rs` Overrides for Mod Data:**
  - Although `dstorage.rs` runs on async worker threads (`0.000 ms` render-thread cost), `game_scarlett_master.exe` pre-allocates `request.destination_size` from the encrypted `RPF9` TOC *before* calling DirectStorage. It cannot grow files (e.g., appending 349 new interior location names) and would unnecessarily couple mods to VIcki's HLE layer.

---

## 2. VIcki Loader Integration

- In `VIcki/apps/larp/src/mods.rs`, VIcki loads `.dll` and `.asi` files from `mods/` beside `vicki.exe` (and `LARP_MODS_DIR` when set), and supports `ASI_HOSTS` delegation so a single host DLL can manage `.asi` load order.
- `vickimod_core.dll` initializes first (establishing all engine hooks once), exposes a versioned C ABI (`vickimod_core_v1`), and coordinates sibling `.asi` plugins so mods never double-hook engine functions or fight over game state.

---

## 3. `vickimod_core.dll` Subsystem Contracts

1. **Pattern Scanner, Hooking & RAGE 9 Native Invoker**
   - Signature-scans `game_scarlett_master.exe` (`v1.0.2.1`) at startup (following `larp-ultrawide`'s resilient pattern style).
   - Owns the single `NativeRegistration` / script-thread tick hook and dispatches registered callbacks to loaded `.asi` modules.
2. **2D/3D Spatial Index & Velocity-Lookahead Two-Ring Streaming**
   - Indexes all `2,590` `CMloInstanceDef` placements in a fast spatial grid so per-frame CPU work touches only nearby interiors.
   - **Outer Pre-Stream Ring (~120–180m, scaled by player velocity vector):** Streams the MLO, activates its target `CMloEntitySet`, and unlocks exterior/balcony/roof doors *before* arrival—essential for fast driving or **parachuting onto high-rise balconies and roofs**.
   - **Inner Room-Life Ring (~35–50m):** Spawns/despawns ambient NPCs, burglary props, and interaction prompts under hard active entity caps to respect VIcki's 8 GB VRAM budget.
3. **Active-Mission & Cutscene Authority Detector**
   - Monitors active story mission / cutscene state and automatically yields door locks, `CMloEntitySet` overrides, and NPC spawns whenever Rockstar's scripts claim an interior.
4. **`JSAV` v3 Save-Slot Tracker & Sidecar Persistence**
   - By default Core estimates the active slot from the most recently modified SARC container. It keeps a sidecar per slot for wallets, ownership claims and interior state. Interiors and Properties also manage their own files. The [save validation mode](save-validation.md) tests event-based loading and saving in a separate directory.
5. **Native RAGE UI Bridge + D3D12 Dev Inspector Overlay**
   - **Player-Facing UI:** Bridges RAGE's native context prompts (auto-matching PC keycaps and controller glyphs from `KEYMAP-ACTIONS.md`), native lockpick/safe minigames, and HUD location banners.
   - **Dev-Only UI:** Provides a lightweight D3D12 overlay reserved strictly for the **In-Game Dev Inspector** (and temporary fallbacks while a specific native UI hook is still being reversed).
6. **Inter-Mod Ownership & State-Override Registry**
   - Lets higher-level plugins (`properties.asi`, `robberies.asi`, `coop.asi`) claim an interior placement ID, override its `entitySet`, suppress ambient burglary/trespass rules (e.g., when the player buys a property), or inject active robbery states without conflicting with `interiors.asi`.
7. **Dual-Currency (`Dirty Cash` vs. `Clean BuckMe`) & Protagonist Relationship Service**
   - Shared economy ledger tracking physical Dirty Cash vs. Clean `BuckMe` balances, plus Jason & Lucia's live relationship/ending state (`shared_portfolio` vs. `estranged_individual`), per-asset `original_buyer` deeds + **Guest Keys** for personal properties, and **always-shared Syndicate Empire** ownership across `interiors.asi`, `properties.asi`, `robberies.asi`, and `coop.asi`.
8. **Physical Fleet & Tracker Registry**
   - Shared vehicle bay serialization (`model, modkit, livery, paint, plate, tracker_tier, insured, fuel_charge, home_bay_id, world_state`) linking property bays, `Scooter Bros`, Police Impound, pink-slip deed transfers (`activities.asi`), and staged heist getaway vehicles (`robberies.asi`).
9. **Off-Screen / On-Screen World Logistics Simulator**
   - Lightweight route scheduler ticking NPC supply vans, boats, and cash-runners off-screen (`<0.005 ms/frame`) and materializing them as real physical vehicles/drivers when within ~250m of the player.
10. **Four-Operator Tactical Role & Faction Standing / Bounty Bus**
    - Unified Operator slot abstraction (`2P Campaign: Jason & Lucia` → `4P Post-Campaign: + Associates 3 & 4`) so heists and activities support solo, AI duo, and 2–4P Co-Op seamlessly; plus persistent faction heat, hit-squad bounties, and racing-circuit credibility across plugins.
11. **OneSync-Style Entity Authority & Co-Op Save-Mirroring Bridge**
    - Connects `vickimod_core.dll` / `coop.asi` to `vickimod_coop_server.exe` over encrypted QUIC (`ws2_32.dll`), handling global entity ID mapping, `220m` bidirectional bubble ownership migration, `missions_coop.json` profile enforcement, and automatic peer `JSAV` + sidecar save mirroring.
