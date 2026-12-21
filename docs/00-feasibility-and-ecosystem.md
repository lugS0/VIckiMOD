# 0. Modding Feasibility & Ecosystem Survey (`v1.0.2.1` / RAGE 9 Scarlett)

This document records the initial exploration and feasibility assessment for modding **Grand Theft Auto VI (`v1.0.2.1` Xbox Series build)** running on [Six VODKA](https://github.com/lugS0/six-vodka).

---

## 1. Ecosystem Reference Survey

### `letilav0/VISE` (VI Script Extender)
- Open-source mod loader, C/C++ (`.asi`) plugin framework, and hot-reloadable Luau scripting runtime targeting offline single-player `1.0.2.1` (`game_scarlett_master.exe`).
- Key components:
  - `vise_core.dll` + `xinput1_4.dll` proxy (isolated plugin loading).
  - `vise-luau.asi` (hot-reloadable Luau scripts).
  - `vise-vfs.asi` (Virtual File System for loose overrides under `mods/<mount>/<path>` without repacking `.rpf` files).
  - `vise-menu.asi` (built-in trainer menu).
- VODKA already includes VISE detection and management in `vodka/launcher/src-tauri/src/mods.rs`, alongside its own native `mods/` loader in `vodka/apps/larp/src/mods.rs`.

### `c4k3ss/GTA-VI-Spotify-Radio`
- Open-source MIT mod (`vi_radio.asi`) that serves as a clean blueprint for **runtime injection without `.rpf` repacking**:
  - Hooks the game's audio channels, radio wheel UI, icon rendering (`icon_rgba.bin`), and tempo-synced character animations purely via C++ runtime hooks.

### `portwatch-vi.xyz/mods/`
- Useful as a discovery index for open-source GitHub modding repositories.
- **Security caution:** Closed-source `.asi`/`.dll` binaries hosted on third-party download mirrors carry significant malware/info-stealer risk; only trust auditable open-source builds or self-compiled binaries.

---

## 2. Extraction vs. Injection on `v1.0.2.1`

Modding `v1.0.2.1` is currently **asymmetric**: data extraction and runtime code/script injection are mature, whereas authoring brand-new 3D meshes and textures is the primary frontier bottleneck.

### Extraction (~85–95% Solved)
- **Archive Carving (`RPF9` / `9FPR`):** Unlike GTA V (`RPF7`), `RPF9` encrypts its Table of Contents (TOC). However, 93–99% of most archives consists of contiguous zlib streams, raw `ADAT` audio banks, or Bink 2 (`KB2[a-z]`) video (`references/mandy/docs/rpf.md`).
  - Existing workspace tools (`rpf9_carve.py`, `rpf9dump`) carve ~1.49M streams without TOC keys, recovering ~155k paths from payload manifests + `joaat` dictionaries (`hashdict.py`).
- **UI, Schemas, World & Saves (Easy):**
  - **UI & Progression (`RBF0` / `PSIN` / GXT):** Decodable today via `rbf0_tree.py` and `psin_data.py` (including `SCRN_App_Property_Management` and `uiProgressDataset` in `data.rpf`).
  - **World & Interiors:** `levels.rpf` + `common.rpf` (`GameShape__Data__LocationNameLoopkup`) expose `1,706` `CMloArchetypeDef` definitions, `2,590` `CMloInstanceDef` placements, `540,665` interior entities, `349` unlisted placed MLOs, and `2` unplaced MLOs (`world_index.py`, `world_interior_names.py`).
  - **Animations:** `anim.rpf` exposes **64,785 named `.clip` streams**.
  - **Models & Textures (Read-Only):** `rpf9dump` + `bcpack.py` export **382,781 `RSC50` models** (`models.md`) and **357,115 `TTPF` textures** (`textures.md`).
  - **Saves (`JSAV` v3):** Plaintext UTF-8 JSON blocks (`38` `CodeSaveBlocks` + `44` `ScriptSaveBlocks`) with **no checksum** (`saves.py`).
- **Remaining Opacity:** Base-game mission scripts are not plain `.ysc` instruction streams like GTA V; `v1.0.2.1` splits mission flows across `2,309` `PSIN` state-machine tables (`mission_logic.md`), the `0x71717171` (`qqqq`) object tree in `script.rpf` (`script_qtable.py`), and stripped x64 code in `game_scarlett_master.exe`.

### Injection (3 Tiers)
1. **Tier 1 — Native Code, Memory Hooks, Native Calls & Overlays (Easy / Ready Today):**
   - Drop `.dll` / `.asi` plugins into VODKA's `mods/` folder (`vodka/apps/larp/src/mods.rs`).
2. **Tier 2 — Data, Tuning & UI Overrides (Easy–Medium):**
   - Never repack `.rpf` archives. Use runtime memory hooks or VFS overrides.
   - *Note on VODKA DirectStorage (`dstorage.rs`):* Intercepting inflated streams in `dstorage.rs` has `0.000 ms` render-thread overhead (runs on async worker threads), **but** `game_scarlett_master.exe` pre-allocates `request.destination_size` from the encrypted `RPF9` TOC before calling DirectStorage. Thus `dstorage.rs` is limited to same-size/smaller patches and couples mods to VODKA internals.
3. **Tier 3 — Brand-New Custom 3D Assets (Hard / Frontier R&D):**
   - No mature Blender → RAGE 9 Scarlett compiler exists yet. Creating brand-new 3D vehicles/weapons/MLOs requires compiling `RSC50` pages with **RDNA2 meshlets**, generating **Scarlett hardware ray-tracing BVHs** (`XboxBvhBuilder.dll` / `core_bvh4.rpf`), and packing **GFX10-tiled / `BCPack` textures** into `TTPF` pools (or hooking texture uploads in VODKA's GPU layer).

---

## 3. Feasibility & Complexity Matrix

| Mod Idea | Feasibility | Complexity | Recommended Approach | Primary Bottleneck |
| :--- | :---: | :---: | :--- | :--- |
| **1. Living Interiors (+ Content)** | **High** | **3/10** (unlock)<br>**5/10** (populate) | Standalone Rust Core + `.asi` + `levels.rpf` entity generator + Dev Inspector | Resolving `CMloEntitySet` hashes & staying within 8 GB VRAM streaming budgets |
| **2. Property & Criminal Empire System** | **High** | **5/10** | Standalone `.asi` + `JSAV` sidecar + `UiPropertyManagement` hooks | Coordinating physical fleet bays, supply/laundering routes, and Mod 01 ownership hooks |
| **3A. Custom Robberies & Activities** | **High** | **5/10** | Standalone state machines over existing MLOs + `anim.rpf` clips | Mapping remaining RAGE 9 natives for AI tasks, alarms, and minigames |
| **3B. Custom Vehicles & Weapons** | **High** (variants)<br>**Low** (new 3D) | **3.5/10** (variants)<br>**9/10** (new 3D) | Meta/tuning overrides + texture/livery hooks (deferring Blender `RSC50` compiler) | Building an `RSC50` meshlet + Scarlett BVH + `TTPF` asset compiler |
| **4. Story Mode Co-Op (Online)** | **Medium** (2P P2P)<br>**Low** (FiveM-scale) | **7/10** (freeroam)<br>**9/10** (missions) | Native `.asi` using host `ws2_32.dll` (`QUIC`/ENet) + Jason/Lucia puppeteering | Scripted-control handover when mission state machines claim the partner ped |

---

## 4. Deep-Dive Notes by Mod Idea

### 1. Living Interiors (+ Content)
- `levels.rpf` already ships **`1,706` `CMloArchetypeDef` interiors** (`540,665` interior entities) across **`2,590` `CMloInstanceDef` world placements**, including `349` placed-but-unlisted MLOs and `2` unplaced MLOs.
- Unlocking doors, streaming `CMloEntitySet` prop sets, and adding day/night schedules, stealth, and native burglary props/fencing is immediately feasible without asset repacking.

### 2. Story-Long + Endgame Property & Criminal Empire System
- **Clarified User Vision:** Vanilla post-story leaves the player with large amounts of cash and **nothing meaningful to spend it on** (no purchasable property empire or late-game sinks). Therefore, **Properties (alongside custom vehicles) ARE intended as major cash sinks and progression loops**, accessible systemically across both the story campaign and endgame rather than locked strictly to post-story.
- `v1.0.2.1` already ships a data-driven foundation (`14` purchasable garages in `Vice City Real Estate`, safehouses, keypad discovery garages, and **39 criminal enterprise compounds/shop fronts** in `uiProgressDataset`).

### 3A. Custom Robberies, Activities, Vehicles & Weapons
- **Robberies & Activities:** Follow the ScriptHookV / FiveM pattern—build custom heist and activity state machines in native code over existing MLOs (`ShoreFront Banks`, pawn/jewelry stores, 39 gang compounds) using `anim.rpf`'s `64,785` named `.clip` animations rather than trying to compile `PSIN` tables.
- **Vehicles & Weapons (Deferred):** Both **Custom Vehicles** and **Custom Weapons** are officially deferred to a later dedicated phase once RAGE 9 3D mesh import tools (`RSC50` meshlets + Scarlett BVHs + `TTPF` pools) mature, keeping Mod 03 focused 100% on `robberies.asi` + `activities.asi`.

### 4. Story Mode Co-Op (Online)
- **VODKA's Network Sandbox Is NOT a Blocker:** `vodka/crates/larp-hle/src/modules/net.rs` restricts *the Xbox executable's* HLE Winsock/WinHTTP calls to loopback (`127.0.0.0/8` / `::1`). A native Windows `.asi`/`.dll` mod links host `ws2_32.dll` directly, enabling full UDP/QUIC P2P networking while keeping `game_scarlett_master.exe` safely offline.
- **Why FiveM-style Netcode Reuse Is a 10/10 Trap:** RAGE 9's internal `CNetworkObjectMgr` expects Xbox Live (`xnetworking`/`xuser`) and Rockstar ROS session services.
- **Why 2-Player "Jason + Lucia" Puppeteer Co-Op Is Feasible:** Story mode is already built around two protagonists sharing scenes. Freeroam co-op (`7/10`) syncs `{transform, velocity, aim, anim, weapon, vehicle}` at 30–60 Hz plus a ~150m entity-authority bubble; Story mission co-op (`9/10`) adds a **Scripted-Control Handover** layer so Player 2 yields cleanly during cutscenes and scripted partner beats.
