# six-mods

Standalone modding suite and shared Rust runtime SDK for **Grand Theft Auto VI (`v1.0.2.1` / RAGE 9 Scarlett)** running on the **VODKA** compatibility layer ([d:\Projects\Six\vodka](file:///d:/Projects/Six/vodka)).

> [!IMPORTANT]
> **Current Phase — Phase 1: Core Runtime (`six_core.dll`) & Mod 01 (`six_interiors.asi`) Implementation**
> Milestone 1 builds the shared Rust SDK (`six-sdk`), host runtime (`six_core.dll`), Mod 01 plugin (`six_interiors.asi`), and offline `levels.rpf` interior catalog generator.

## Build, Test & Stage (VODKA)

```powershell
# Run Rust unit/integration tests and Clippy offline
cargo test --offline --workspace
cargo clippy --offline --workspace --all-targets -- -D warnings

# Run Python catalog generator tests
python -I tools/test_build_interior_catalog.py

# Build release binaries and stage into dist/mods/ (or pass -TargetModsDir D:\Projects\Six\vodka-runtime\mods)
powershell -ExecutionPolicy Bypass -File scripts/stage-mods.ps1
```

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

## 4-Mod Roadmap (Planned Build Order)

1. **Mod 01 — Living Interiors** *(Design Spec Complete)*
   Unlock walkable world-space interiors (`2,590` placed MLOs), physical stairwells/balconies/elevators, furnished `CMloEntitySet` loading, day/night NPC schedules, graduated stealth, native burglary props & Pawn/Fence selling, and `JSAV` save-synced cooldowns.
2. **Mod 02 — Property & Criminal Empire System** *(Design Spec Complete)*
   Turn Leonida's real estate, garages, safehouses, and 39 criminal compounds into full-campaign and endgame cash sinks with dual-protagonist relationship portfolios, physical fleet bays, autonomous supply chains, and Dirty Cash → `BuckMe` laundering.
3. **Mod 03 — Custom Robberies & Post-Campaign Activities (`robberies.asi` + `activities.asi`)** *(Design Spec Complete)*
   Hard 100% stealth-viable planned heists with grounded *"Heat"* loud fallback, emergent mid-tier scores, plus post-campaign diegetic pink-slip racing, criminal contracts, rob-able VIP backroom gambling, and couple hangouts.
4. **Mod 04 — Story Mode & Post-Campaign Co-Op (`coop.asi` + `six_coop_server.exe`)** *(Design Spec Complete)*
   2P Jason+Lucia campaign (via `missions_coop.json` 145-mission control profiles) expanding to 4P post-campaign Associates over a FiveM-style `six_coop_server.exe` coordinator, OneSync split-bubbles, serverless QUIC invite tickets, and automatic peer save mirroring.
5. **Future Phase (Deferred) — Custom 3D Vehicles & Weapons + Physique Conditioning**
   - **Custom 3D Vehicles & Weapons:** Parked until external RAGE 9 3D mesh authoring/import tooling (`RSC50` meshlets + Scarlett BVH + `TTPF` pools) matures.
   - **Per-Body-Part Muscle / Physique Conditioning:** Parked future idea leveraging RAGE 9's `131` `BM_*` morph bones and `CPedVariationBodyTypeManager` 27-channel expressions.
