# 3. Mod 02 — Property & Criminal Empire System (`properties.asi`)

This document captures the complete design specification for **Mod 02: Property & Criminal Empire System (`properties.asi`)**, finalized through the `/grill-me` design interview. It extends **Mod 01 (`interiors.asi`)** and `six_core.dll` to turn Leonida's real estate, garages, safehouses, and criminal compounds into meaningful money sinks and progression loops across both the story campaign and post-story endgame.

---

## 1. Core Vision & Property Categories

### Later phase for legal businesses

Reserve vanilla shops and service locations such as Vice Vinyl for the later legal-business phase of Mod 02. Mod 01 retains the placement IDs, rooms and traversal tools while the game supplies staff and inventory. Verify usable doors, floors and room connections before assigning property interactions. The `native_business` catalog category does not confer ownership or enable purchasing.

Vanilla `v1.0.2.1` limits `Vice City Real Estate` (`UiPropertyManagement`) to `14` standalone garages. `properties.asi` expands ownership into **both legitimate real estate and an underground criminal empire**:

1. **Legitimate Real Estate & Collector Storage:**
   - Off-the-books hideouts/shacks, starter apartments, suburban houses, high-rise penthouses, luxury mansions, multi-car garages, private marinas/boathouses, and helipads/hangars.
2. **Criminal Compounds, Businesses & Laundering Fronts:**
   - Commercial storefronts, bars/studios/car washes, chop shops (`Slator Towing Inc`, `Janjak's Garage`), arms warehouses (`Leonida Carrier Warehouse`), import docks (`Saber Shipping`, `Brooks Boatworks`, `Carter Mining Boathouse`, `Chatfield Storage & Logistics`), production labs/grows, and all **39 criminal enterprise sites** (`33 Compounds + 6 Illegal Shop Fronts` from `uiProgressDataset`).

---

## 2. Systemic Progression Across Full Campaign + Endgame

Property ownership is **not** locked behind the end of the story. Progression uses **systemic, mission-safe gating** rather than arbitrary chapter locks:

- **Early Story (Pre-`BuckMe`):** Off-the-books hideouts, shacks, and stash spots accept physical raw cash right away.
- **Once `BuckMe` Unlocks:** All legitimate apartments, homes, garages, marinas, and mansions become purchasable, gated naturally by price.
- **Criminal Compounds & Illegal Fronts:** Unlocked systemically by physically raiding/clearing the site and investing setup capital.
- **Story-Scripted Safehouses:** Protected until their campaign chapter completes (e.g., `Giorgio's Penthouse`, `Watson Bay Safehouse`) so story missions never break.

---

## 3. Ownership Rules: Personal Real Estate vs. Shared Criminal Empire

Every property purchase records `original_buyer: Jason | Lucia | Associate3 | Associate4` in `six_core.dll`'s `JSAV` sidecar:

- **Criminal Empire (`39 Compounds, Labs, Import Docks, Chop Shops, Arms Warehouses & Laundering Fronts`):**
  - **Always Shared Syndicate Assets** across Jason, Lucia, and (in Mod 04 post-campaign Co-Op) Associate Partners 3 & 4—remaining a shared business partnership regardless of personal relationship state.
- **Personal Real Estate & Fleet (`Houses, Apartments, Mansions, Personal Garages/Docks/Hangars, Personal Vehicles`):**
  - **Jason & Lucia (Positive Relationship / Together Post-Story):** Personal properties, vehicle bays, and stashes merge into a **shared portfolio** (with per-character wardrobes and gun racks), and the off-duty protagonist organically spawns and relaxes at your designated **Primary Home** when story state permits.
  - **Jason & Lucia (Negative Relationship / Separate Ways Post-Story):** Personal real estate and fleet split back to each asset's `original_buyer`. Entering your estranged partner's home locks you out—and forcing your way in routes directly through **Mod 01's trespassing & break-in system**. Reconciling automatically re-merges personal holdings.
  - **Post-Campaign Associates (Mod 04 Slots 3 & 4):** Associates buy and own their own personal houses, garages, and vehicles individually. Any owner can grant or revoke **Guest Keys** to friends.

---

## 4. Discovery, Touring, Buying & Selling Flow

### Legitimate vs. Underground Discovery
- **Legitimate Properties:** Discoverable and purchasable both at physical **"For Sale" yard signs/plaques** (supporting full walk-in interior tours via Mod 01 before buying) **and** remotely in the **`Vice City Real Estate`** phone app (hooking `UiPropertyManagement`'s `*_RawText` bindings).
- **Off-the-Books & Criminal Sites:** Never listed on the civilian real-estate app; claimed strictly on-site (or after raiding/clearing).
- **Resale / Trade-Up:** Owned properties can be sold back for **~75% value**.

### Rotating Market (~80% Lived-In Rule for Mod 01)
- **Permanent Targets:** ~50–80 curated flagship estates (mansions, penthouses, marinas, hangars) plus all **39 criminal compounds/shop fronts** are always available.
- **Rotating Residential Supply:** Regular Mod 01 apartments and houses rotate **~15–20% onto the `"For Sale"` market each in-game week**, keeping the remaining ~80% lived-in by NPC residents so Mod 01's burglary and schedule loop stays intact.

---

## 5. Residential & Storage Upgrades + Physical Fleet Persistence

### Cash-Sink Upgrades (Zero Sims-Style Prop Dragging)
- **Interior Renovation Tiers & Stations:** Upgrade fixer-uppers and empty shells via `CMloEntitySet` and curated prop sets; install gun-wall armories, cash safes, beds, and wardrobes.
- **Contraband Stash Vault & Fence Courier:** Bulk-store stolen Mod 01 carry-bag loot (drug bricks, jewelry, valuables) and hire fence couriers (extending vanilla's `Fence Drop-Off Upgrade`) for higher-cut bulk payouts.
- **Home Security & Hidden Safes:** Reinforced locks, alarm/camera rigs, hidden wall/floor safes (protected against warrants and burglars), and mansion guards.

### Physical Fleet Persistence + Chop Shop Registration + `Scooter Bros`
- Driveways, garage bays, boat docks, and roof helipads/hangars physically spawn your saved vehicles with exact mods, liveries, paint, license plates, and fuel/EV charge.
- **Legally Bought Vehicles & Chop-Shop Cleared Vehicles:** Stolen cars that have had their `_TRK_ADV` / `_TRK_INT` trackers stripped and clean plates forged at an owned **Chop Shop** gain full **`Scooter Bros`** delivery, Police Impound pickup, and paid `BuckMe` insurance recovery.
- **Raw Stolen Vehicles:** Leaving an uncleaned stolen car at a legal home provides no insurance and bleeds police heat.

---

## 6. Criminal Supply Chains, Money Laundering & Site Perks

### Linked Supply-Chain Network (Zero Mandatory Van-Delivery Chores)
- Owned **Import Docks → Production Labs/Grows → Street Retail Fronts** link into a unified network.
- **Autonomous Logistics:** Paid NPC runner vans and boats handle baseline resupply and street sales autonomously—simulating off-screen and materializing as real physical vehicles on Leonida's roads and waterways when near the player.
- **Hands-On Player Shortcuts:** Players can dump stolen Mod 01 contraband or hot cars straight into labs, fronts, or chop shops as zero-cost raw stock, or run optional high-stakes VIP bulk handoffs for top margins.
- **Tangible Perks per Site Type:** Chop shops strip `_TRK_ADV` trackers and chop cars; import docks boost bulk fence payouts; arms warehouses supply heavy ordnance; studios, car washes, and bars launder cash.

### Dirty Cash vs. Clean `BuckMe` Logistics
- **Dirty Cash:** Illegal fronts, labs, chop shops, and fences pay **physical Dirty Cash** into on-site safes. Dirty Cash can buy off-the-books hideouts and black-market compound upgrades directly, but is **rejected** by legitimate `Vice City Real Estate` / `BuckMe`.
- **Laundering into Clean `BuckMe`:** Paid NPC cash-runners—or the player personally hauling duffel bags/vehicle trunks—transport Dirty Cash to **Laundering Fronts** (`Sound4Sound Studio`, `Kingpin Bowling`, car washes, bars, legal storefronts) that wash daily capacity into **Clean `BuckMe` funds**.

---

## 7. Systemic Risk & Counter-Play

There are **no** nagging recurring property-tax/utility arrears; all risk is action- and heat-driven across both illegal and legitimate holdings:

1. **Heat-Bleed & Sloppy Opsec on Legitimate Homes:** Hoarding large unhidden Dirty Cash/contraband, parking hot `_TRK_ADV` tracked vehicles at a legal home, or leading police/gang pursuers back to your address can trigger a **police search warrant** (seizing unhidden stash) or a rival gang hit.
2. **Over-Laundering Audits & Turf Shakedowns on Legal Businesses:** Pushing Dirty Cash past a front's plausible daily wash cap risks financial audits and temporary `BuckMe` freezes; profitable storefronts in gang territory can face extortion shakedowns until handled.
3. **Opportunistic NPC Burglaries:** Wealthy homes holding cash or valuables can attract NPC burglars while you are away—making reinforced locks, alarms, hidden safes, and mansion guards genuinely useful cash sinks.
4. **Compound & Runner Raids/Ambushes:** Criminal compounds and supply/cash runners accumulate gang and police heat, mitigated by paid guard and stealth logistics upgrades.

---

## 8. Diegetic Management UX & Quiet Alerts

- **On-Site & HQ Desk Management:** Configure upgrades and safes on-site at each property's desk/ledger/safe, and manage cross-site supply and laundering routes from an **HQ Office Desk/Laptop** (with read-only SMS/phone status summaries).
- **Quiet Native SMS Alerts (Zero Forced Phone Calls):** Raids, burglaries, and runner ambushes send subtle native SMS/feed notifications—never forced GTA Online-style phone calls—letting you intervene in person or let hired security auto-resolve based on upgrade strength.

---

## 9. Appendix — `/grill-me` Decision Log

| # | Design Branch | Decision |
| :-: | :--- | :--- |
| 1 | **Property Scope** | Both legitimate real estate/storage (apartments, houses, penthouses, mansions, garages, marinas, hangars) AND criminal businesses, fronts, and the 39 enterprise sites. |
| 2 | **Campaign Progression** | Systemic, mission-safe gating across full story + endgame: off-the-books hideouts take cash early; legal real estate unlocks with `BuckMe`; compounds unlock via raiding + setup cash; story safehouses stay protected until their beat. |
| 3 | **Ownership Split** | Shared Criminal Empire syndicate across Jason, Lucia & Associates 3–4; personal homes/garages/fleet follow relationship state (1–2, with Mod 01 lockout/trespass if estranged) or individual deeds (3–4) + Guest Keys. |
| 4 | **Discovery & Buying** | Physical `"For Sale"` signs (walk-in Mod 01 tours) + `Vice City Real Estate` phone app for legit listings; on-site claims only for underground/compounds; ~75% resale value. |
| 5 | **Market Supply** | ~50–80 permanent flagship estates + 39 compounds; regular Mod 01 apartments/houses rotate ~15–20% onto `"For Sale"` weekly so ~80% stay NPC-occupied for Mod 01 burglaries. |
| 6 | **Residential Upgrades** | Physical vehicle/boat/aircraft bays + Contraband Stash Vault & Fence Courier + renovation tiers (`CMloEntitySet`/armories/safes/beds/wardrobes) + security upgrades; no Sims-style prop dragging. |
| 7 | **Criminal Operations** | Cash-sink upgrades + laundering synergy + tangible site perks (zero mandatory van-delivery chores). |
| 8 | **Supply & Sales Network** | Linked Import Docks → Labs/Grows → Retail Fronts with paid autonomous NPC runner vans/boats (materializing in-world) + player contraband/car drops & optional VIP deals. |
| 9 | **Money Flow & Laundering** | Physical Dirty Cash in site safes (valid for black-market/hideouts, rejected by `BuckMe`) moved by NPC cash-runners or player duffel/trunk runs to Laundering Fronts to wash into Clean `BuckMe`. |
| 10 | **Risk Philosophy** | Homes are not immune: action/opsec-driven risk across both illegal sites and legitimate homes/businesses, with paid security/stealth counter-play. |
| 11 | **Legitimate Property Risks** | Heat-bleed search warrants & gang hits on homes + over-laundering audits & turf shakedowns on legal fronts + opportunistic NPC home burglaries (no nagging tax/utility arrears). |
| 12 | **Fleet & Tracker Persistence** | Physical bays save exact mods/paint/plates/fuel; legally bought & Chop-Shop tracker-stripped (`_TRK_ADV`) vehicles get `Scooter Bros`, Impound, and `BuckMe` insurance; raw stolen cars stay uninsured and bleed heat. |
| 13 | **Management UX & Alerts** | On-site upgrade desks + HQ Office Desk/Laptop for routes + read-only phone status + quiet SMS alerts for raids/burglaries (no forced phone calls), with player intervention or guard auto-resolve. |

---

## 10. Staged Implementation Roadmap & Stage 1 Status

Mod 02 (`six_properties.asi`) is being built and shipped in 5 playable stages:

1. **Stage 1 (Implemented):** **Garages, Multi-Bay Physical Vehicle Storage & Story-End Gate Override**
   - Multi-plugin `six_core.dll` World UI multiplexing (`PLUGIN_CHANNEL_INTERIORS = 1`, `PLUGIN_CHANNEL_PROPERTIES = 2`) + unified `[F11]` Dev Inspector (`[PgUp]`/`[PgDn]` tab switching) and `[F9]` Debug Radar.
   - Verified `v1.0.2.1` physical vehicle bridge in `six_core.dll`: live `*player_vehicle_global` telemetry (`64-bit model_key` + `entity_id`), 3-phase `MODEL_LOOKUP` -> `MODEL_REQUEST` -> `MODEL_LOADED` -> `vehicle_spawn_fn` -> detach `[cheat_last_veh_id] = 0x1_FFFF` -> `EntityToScriptHandle` + `SET_ENTITY_COORDS` / `SET_ENTITY_HEADING` bay placement, and safe `DeleteVehicle` despawn.
   - `22` real Leonida garages/safehouses/hideouts (`60+` physical bays) mapped to `interiors_catalog.json` MLOs (`leonida_properties.json`), claiming Mod 01 interiors on purchase.
   - Persistent `StoryGateOverride` (`AutoCampaign` / `PostStoryEndgame` / `EarlyPreBuckMe`) in `<slot>.six-mods.json` + `SIX_STORY_GATE_OVERRIDE` env var + `[F11]` Tab 2 controls (Story Gate Override, Garage Teleport Browser, Buy/Sell, Bay Summon/Store, 7-Model Test Vehicle Spawner, and `+$250k BuckMe / +$50k Dirty` Dev Funds Grant).
2. **Stage 2 (Planned):** Cars, Chop Shops (`_TRK_ADV` tracker stripping & clean plates), `Scooter Bros` curb delivery, Police Impound / `BuckMe` insurance recovery, and raw stolen-car heat bleed.
3. **Stage 3 (Planned):** Residential homes, apartments, penthouses, marinas & hangars + weekly ~15–20% rotating `"For Sale"` market + Jason/Lucia `SharedPortfolio` vs. `EstrangedSplit` lockout & Guest Keys.
4. **Stage 4 (Planned):** On-site renovations (`CMloEntitySet`), Contraband Stash Vaults (Mod 01 carry-bag bulk storage), Fence Couriers, Hidden Safes & Home Security Upgrades.
5. **Stage 5 (Planned):** Criminal Empire (`39 Compounds & Shop Fronts`), physical raid claims, autonomous supply-chain runners, money laundering (`Dirty Cash` -> Clean `BuckMe`), and systemic opsec risks / quiet SMS alerts.
