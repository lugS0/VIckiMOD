# six-mods

Standalone modding suite and shared Rust runtime SDK for **Grand Theft Auto VI (`v1.0.2.1` / RAGE 9 Scarlett)** running on the **VODKA** compatibility layer ([d:\Projects\Six\vodka](file:///d:/Projects/Six/vodka)).

> [!IMPORTANT]
> **v0.1.0 Foundation & Core Gameplay Suite Implemented Across All 4 Mod Pillars**
> The shared runtime (`six_core.dll`), all modular `.asi` plugins (`six_interiors.asi`, `six_properties.asi`, `six_robberies.asi`, `six_activities.asi`, `six_coop.asi`), the Co-Op coordinator (`six_coop_server.exe`), and the direct RPF9 catalog generator (`tools/build_interior_catalog.py --game-dir`) are implemented, tested, and staged via `scripts/stage-mods.ps1`.

## Workspace Layout & Produced Artifacts

The [optional GPS, district, story and vehicle plugins](docs/07-optional-plugins.md) use a separate service export on the same core. They require explicit selection when staging. The guide covers settings, the vehicle texture and model importers and offline checks.

| Component | Artifact | Role |
| :--- | :--- | :--- |
| `crates/six-sdk` | *(rlib)* | Shared C ABI (`SixCoreApiV1` v7), RAGE Z-up math, `SpatialGrid2D`, `JSAV` sidecar state, BLAKE3 Co-Op protocol |
| `crates/six-core` | `six_core.dll` | Title image watcher, atomic RIP-safe detours (`v1.0.2.1`), live camera kinematics, wallet/SMS bus |
| `plugins/six-interiors` | `six_interiors.asi` | Mod 01: 2-ring lookahead streaming, doors, entity sets, elevators, stealth, Dev Inspector |
| `plugins/six-properties` | `six_properties.asi` | Mod 02: Full-campaign real estate, `_TRK_ADV` Chop Shop stripping, supply chains, laundering, opsec risks |
| `plugins/six-robberies` | `six_robberies.asi` | Mod 03: Emergent scores, planned multi-stage heists, 100% stealth ghost + zero-fail loud escalation |
| `plugins/six-activities` | `six_activities.asi` | Mod 03: Post-campaign pink-slip racing, criminal contracts, rob-able VIP gambling, couple hangouts |
| `plugins/six-coop` | `six_coop.asi` | Mod 04: 2P→4P Co-Op client, `missions_coop.json` Story Runner, Ready-Check, revives, 3D stealth pings |
| `apps/six-coop-server` | `six_coop_server.exe` | Mod 04: FiveM-style UDP coordinator, OneSync `350m→220m` bubble adoption, `COOP_` save mirroring |
| `tools/build_interior_catalog.py` | `interiors_catalog.json` | Direct RPF9 `--game-dir` extractor (`common.rpf` `LocationNameLoopkup` + `levels.rpf` MLOs) |

## Build, Test & Stage (VODKA)

```powershell
# Run Rust unit/integration tests and Clippy offline
cargo test --offline --workspace
cargo clippy --offline --workspace --all-targets -- -D warnings

# Run Python catalog generator tests and extract the full Leonida interior catalog
python -I tools/test_build_interior_catalog.py
python tools/build_interior_catalog.py --game-dir ..\GTA6.Xbox.v1.0.2.1 --out catalog/generated/interiors_catalog.json

# Build release binaries and stage six_core.dll + six_interiors.asi + six_properties.asi into vodka-runtime\mods
powershell -ExecutionPolicy Bypass -File scripts/stage-mods.ps1 -TargetModsDir ..\vodka-runtime\mods
```

### Repacking the staged Windows distribution

Use Python 3.11 or newer from this checkout. The packer expects a complete release in `dist`, with the two active plugins in `mods`, seven in `optional`, both tools, documentation and `SHA256SUMS.txt`. It checks the staged files against that inventory. Running `stage-mods.ps1` alone only stages plugins and data.

```powershell
# Repack the clean release into dist/six-mods-win64.zip
python -I -B scripts/pack_six_mods.py

# Build both private ZIPs under the workspace's dist/friends directory
python -I -B scripts/pack_six_mods.py --friends

# Build the private mods ZIP alone from a specific completed offline import
python -I -B scripts/pack_six_mods.py --friends --mods-only --profile target/vehicle-profile
```

The private mode uses the [full v1.7 import](docs/07-optional-plugins.md#full-v17-import-without-driving) including the 168-name list. It defaults to the sibling `vodka-runtime/mods/six_mods` directory. Supply the original v1.7 ZIP with `--release` if it is outside `target/Vrais-Logos-Voitures-1.7.zip`. Only its credits are copied. The converted textures, labels, models and metadata come from the verified import. The game regenerates stream wrappers on first launch.

The combined ZIP also requires the matching Lean `vodka-share-amd-nvidia.zip` and its entry in the workspace's `dist/SHA256SUMS.txt`. Keep `dist/friends` private. The workspace's `pack-vodka-share.cmd` continues to produce the mod-free runtime.

### Mod 01 In-Game Controls (`six_interiors.asi`)

All gameplay controls bind to native RAGE 9 `INPUT_*` actions so custom `keymappings.xml` rebinds and live keyboard/gamepad switching work automatically, with native help prompts and 3D door indicators in-game:

- **`~INPUT_LOOT~` (default `[E]` / Pad Y)**: Interact — use elevator floor picker, loot cash/jewelry/contraband, sit/use props, or fence stolen goods at Pawn/Salvage shops into Dirty Cash.
- **`~INPUT_VEH_EXIT~` (default `Hold [F]` / Pad Y)**: Lockpick locked after-hours doors or crack safes.
- **`~INPUT_DETONATE~` (default `[G]` / D-Pad Right)**: Loud kick breach on locked after-hours doors.
- **`~INPUT_SHOVE~` (default `[R]` / Pad X)**: Intimidate a witness during the 5-second 911 call countdown before police dispatch.
- **`~INPUT_SWITCH_SHOULDER~` (default `[X]` / D-Pad Left)**: Drop contraband carry bag.
- **`~INPUT_REVEAL_HUD~` (default `[Z]` / D-Pad Down)**: Cycle elevator floor.
- **`[F9]`**: Discovered Interiors Debug Radar, synced live with VODKA's 3-state analytics monitor (`Off -> Simple -> Full -> Off`).
- **`[F11]`**: Toggle the unified **Six-Mods Dev Inspector** (`[PgUp]` / `[PgDn]` switches between **Mod 01: Interiors** and **Mod 02: Properties**; deconflicted from VODKA `F7`, `F8`, `F10`; override via `SIX_INSPECTOR_VK`).

### Interior access and security

Six checks the player's interior, collision at the player's position and the current room. The two interior IDs must agree, the room must be valid and the position must fit exactly one catalog placement. A sidewalk, roof or map highlight alone cannot trigger trespass.

A passive report also requires a nearby witness with line of sight in the same room. Leaving or losing sight cancels a passive report. The current bridge supplies no NPC visibility data, so the game handles those reports. Six can still trigger commercial alarms after a deliberate breach or safe theft. Leaving preserves existing wanted stars.

- **Vanilla businesses** keep their staff, inventory and shop controls. Mod 01 adds no NPCs, interaction props, loot or commercial alarms to `native_business` placements.
- **Room access** is available in free roam from inside a vanilla business or within 12 m of its entrance. In **F11 → Mod 01 → Room access**, select a room with the arrow keys and press Enter. Press Enter on **Return** to go back. This inspector tool teleports to an estimated room center and leaves door locks unchanged. Some centers can land in scenery.
- **Unclassified and keypad locations** get no automatic content, forced entry or synthetic elevator shortcuts. The generator lists unclassified placements in `catalog/generated/interiors_catalog.review.json` before applying overrides. For native puzzle doors, set `preserve_native_keypad` to `true` for the placement in `catalog/overrides`. Supply both `placement_id` and `archetype_hash` to target one instance.

Refresh older catalogs before staging. This keeps placement IDs and regenerates activities. Keep custom changes in `catalog/overrides`.

```powershell
python tools/build_interior_catalog.py --enrich-existing catalog/generated/interiors_catalog.json --refresh-locations ..\GTA6.Xbox.v1.0.2.1\common.rpf --out catalog/generated/interiors_catalog.json
cargo test --offline -p six-interiors generated_catalog_ -- --ignored
```

### Native map highlights

Modules can register colored footprints on the native pause map and minimap through [the shared SDK](docs/native-map-areas.md). Mod 01 watches the optional runtime file `mods/six_mods/catalog/map_areas.json` for changes while playing. No highlights are added by default. Set `SIX_DEV_MAP=1` before launch to enable map tracing and the optional F11 diagnostic inset.

### Mod 02 Stage 1 In-Game Controls (`six_properties.asi`)

- **`~INPUT_LOOT~` (default `[E]` / Pad Y)**: At a `"For Sale"` sign, buy the garage/hideout; inside an occupied garage bay on foot, summon the stored vehicle; at an owned sign, summon the selected bay's vehicle.
- **`~INPUT_VEH_HORN~` (default `[E]` in vehicle / Pad L3)**: Drive into any owned garage bay (`<= 4.5m`) and press to store/replace the vehicle cleanly across `<= 110m` / `>= 185m` streaming.
- **`~INPUT_REVEAL_HUD~` (default `[Z]` / D-Pad Down)**: Cycle selected garage bay at an owned property sign.
- **`~INPUT_DETONATE~` (default `[G]` / D-Pad Right)**: Press twice within 4s to remove a stored vehicle from a bay or sell an owned property (`75%` resale).
- **`[F11]` -> `[PgDn]` (`MOD 02: PROPERTIES`)**: Toggle **Story Gate Override** (`Auto (Campaign)` / `Post-Story (All Unlocked)` / `Ch.1 Pre-BuckMe`, or set `SIX_STORY_GATE_OVERRIDE=post_story`), browse & teleport to all 22+ Leonida garages, buy/sell remotely, summon/store bays, spawn 7 verified test vehicles, and grant `+$250k BuckMe / +$50k Dirty` dev test funds.

---

## Design Documentation

- **[00-feasibility-and-ecosystem.md](docs/00-feasibility-and-ecosystem.md)** — Ecosystem survey (`letilav0/VISE`, `c4k3ss/GTA-VI-Spotify-Radio`, `portwatch-vi.xyz/mods/`), extraction vs. injection matrix on `v1.0.2.1`, and feasibility/complexity breakdown for all four planned mod tracks.
- **[01-shared-core-architecture.md](docs/01-shared-core-architecture.md)** — Standalone Rust architecture (`six_core.dll` + modular `.asi` plugins + hot-reloadable JSON catalogs), performance & DirectStorage trade-off analysis, and core subsystem contracts.
- **[02-mod-01-living-interiors.md](docs/02-mod-01-living-interiors.md)** — Complete `/grill-me` specification for **Mod 01: Living Interiors**, covering physical traversal, elevators, mission safety, entity-set furnishing, day/night schedules, stealth, native burglary & fencing, save persistence, and the 540k-entity authoring pipeline.
- **[03-mod-02-property-system.md](docs/03-mod-02-property-system.md)** — Complete `/grill-me` specification for **Mod 02: Property & Criminal Empire System**, covering full-campaign systemic progression, Jason & Lucia relationship-driven portfolios, rotating real-estate market, physical fleet bays & Chop Shop registration, linked supply chains, Dirty Cash → `BuckMe` laundering, and opsec-driven property risks.
- **[04-mod-03-robberies-and-activities.md](docs/04-mod-03-robberies-and-activities.md)** — Complete `/grill-me` specification for **Mod 03: Custom Robberies & Post-Campaign Activities** (`robberies.asi` + `activities.asi`), covering hard 100% stealth-viable heists, tactical *"Heat"* loud fallback, diegetic post-campaign pink-slip racing, criminal contracts, rob-able VIP gambling tables, and couple hangouts (with Custom 3D Vehicles & Weapons deferred to a later 3D-asset phase).
- **[05-mod-04-story-coop.md](docs/05-mod-04-story-coop.md)** — Complete `/grill-me` specification for **Mod 04: Story Mode & Post-Campaign Co-Op** (`coop.asi` + `six_coop_server.exe`), covering 2P Jason+Lucia campaign → 4P post-campaign Associates, FiveM-style `six_coop_server.exe` coordinator, OneSync split-bubbles, `145`-mission `missions_coop.json` control profiles, serverless QUIC invite tickets, and automatic peer save mirroring.

## Prior Workspace References

- [01-garages-properties-shops.md](file:///d:/Projects/Six/docs/01-garages-properties-shops.md) — Verified reverse-engineering findings for garages, real estate (`UiPropertyManagement`), 39 criminal enterprise compounds/shop fronts, gun/mod shops, and the `1,706` `CMloArchetypeDef` / `2,590` `CMloInstanceDef` interior census.
- [KEYMAP-ACTIONS.md](file:///d:/Projects/Six/tools/KEYMAP-ACTIONS.md) — Native PC keyboard/mouse & controller action bindings, including prompt-routed lockpick/breach and loot actions.

---

## 4-Mod Roadmap

1. **Mod 01 — Living Interiors (`six_interiors.asi`)** *(Implemented v0.1.0)*
   Unlock walkable world-space interiors (`2,590` placed MLOs), physical stairwells/balconies/elevators, furnished `CMloEntitySet` loading, day/night NPC schedules, graduated stealth, native burglary props & Pawn/Fence selling, and `JSAV` save-synced cooldowns.
2. **Mod 02 — Property & Criminal Empire System (`six_properties.asi`)** *(Implemented v0.1.0)*
   Turn Leonida's real estate, garages, safehouses, and 39 criminal compounds into full-campaign and endgame cash sinks with dual-protagonist relationship portfolios, rotating residential market, physical fleet bays & Chop Shop `_TRK_ADV` stripping, autonomous supply chains, and Dirty Cash → `BuckMe` laundering.
3. **Mod 03 — Custom Robberies & Post-Campaign Activities (`six_robberies.asi` + `six_activities.asi`)** *(Implemented v0.1.0)*
   Hard 100% stealth-viable planned heists with grounded *"Heat"* loud fallback, emergent mid-tier scores, plus post-campaign diegetic pink-slip racing, criminal contracts, rob-able VIP backroom gambling, and couple hangouts.
4. **Mod 04 — Story Mode & Post-Campaign Co-Op (`six_coop.asi` + `six_coop_server.exe`)** *(Implemented v0.1.0)*
   2P Jason+Lucia campaign (with Host `Lucia | Jason` choice, post-intro hosting gate, and `missions_coop.json` control profiles) expanding to 4P post-campaign Associates over `six_coop_server.exe`, OneSync split-bubbles, BLAKE3-authenticated invite tickets, and automatic `COOP_` peer save mirroring.
5. **Future Phase (Deferred) — Custom 3D Vehicles & Weapons + Physique Conditioning**
   - **Custom 3D Vehicles & Weapons:** Parked until external RAGE 9 3D mesh authoring/import tooling (`RSC50` meshlets + Scarlett BVH + `TTPF` pools) matures.
   - **Per-Body-Part Muscle / Physique Conditioning:** Parked future idea leveraging RAGE 9's `131` `BM_*` morph bones and `CPedVariationBodyTypeManager` 27-channel expressions.
