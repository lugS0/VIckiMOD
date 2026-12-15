# 5. Mod 04 — Story Mode & Post-Campaign Co-Op (`coop.asi` + `six_coop_server.exe`)

This document captures the complete design specification for **Mod 04: Story Mode & Post-Campaign Co-Op (`coop.asi` + `six_coop_server.exe`)**, finalized through the `/grill-me` design interview.

---

## 1. Player Count & Character Identity (`2P Campaign → 4P Post-Campaign`)

The packet format and state protocol are built for **4 slots from day one (`max_peers = 4`)**, scaling cleanly across the campaign boundary:

- **During Story Campaign (Capped to 2 Players):**
  - Strictly **Lucia (`player_story000_00`)** and **Jason (`player_story000_01`)**, keeping story cutscenes, relationship dynamics, and dual-protagonist missions authentic.
  - **Host Character Choice & Role Swap:** The Host is **not** hardlocked to Lucia—in the Co-Op Lobby, the Host chooses whether to play **Lucia** or **Jason** (with consensual freeroam role-swapping between missions).
  - **Post-Intro Hosting Gate:** `"Host Co-Op"` unlocks once the save passes the **"First Open-World Duo Freeroam"** story milestone (avoiding a 30–45 minute solo tutorial spectator lock). When the Host has cleared the intro on a local save, `"New Co-Op Campaign"` can optionally start directly from a clean post-intro checkpoint.
- **Post-Campaign Endgame (Expanded up to 4 Players):**
  - Unlocks **Slots 3 & 4** as persistent **Associate Profiles** (customizable from GTA VI's `packs.rpf` ped/wardrobe catalogs) who plug directly into Mod 03's 4-person vault heists, races, fight clubs, and VIP poker tables.

---

## 2. Ownership Split Across Co-Op Partners

- **Criminal Empire = Shared Syndicate Partnership:**
  - All 39 criminal compounds, labs, import docks, chop shops, arms warehouses, and laundering fronts remain co-owned and co-operated by the crew (Jason, Lucia, and post-campaign Associates 3 & 4), sharing operational duties and partner cuts regardless of personal relationship state.
- **Personal Real Estate & Fleet = Per-Owner + Guest Keys:**
  - Personal houses, apartments, mansions, personal garages/docks/hangars, and vehicles follow Jason & Lucia's relationship state between Slots 1 & 2, and belong **individually per player** to Associates 3 & 4 (who can buy their own personal houses, garages, and cars post-campaign).
  - Any owner can grant or revoke **Guest Keys** to friends; forcing entry without a key routes through **Mod 01's trespassing/break-in system**.

---

## 3. Server Coordinator (`six_coop_server.exe`) & Save Mirroring

### FiveM (`FXServer` / OneSync)-Inspired Coordinator Process
- **Lightweight Authoritative World & Entity Coordinator (`~40–80 MB RAM`, `<1%` CPU, zero GPU/RPF geometry load):**
  - Owns the `JSAV` + `six_core` world database, Mod 02 off-screen supply/cash-runner simulation, dual-currency ledger, global entity ID registry, and bubble ownership arbitration—keeping packet fan-out and save I/O completely off every player's game/render thread.
- **Dual Launch Modes:**
  1. **1-Click In-Game Host:** Clicking *"Host Co-Op"* in-game auto-launches `six_coop_server.exe` silently in the background for effortless 2P Campaign sessions.
  2. **Standalone / Headless 24/7 Server:** Run `six_coop_server.exe` standalone on a PC or VPS for **24/7 persistent 4-player Post-Campaign servers**, allowing any partner to hop in, manage the shared Empire, or buy cars/houses even when Player 1 is offline.

### Dedicated Co-Op Save Slot + Automatic Peer Mirroring
- Stores Co-Op progress in dedicated Co-Op save slots (never overwriting solo saves).
- Automatically mirrors compressed `JSAV` + sidecar snapshots over QUIC to connected partners on save/disconnect so any partner can seamlessly host the next session.

---

## 4. Networking, NAT Traversal & Mod-Parity Handshake

- **Host Winsock (Bypassing VODKA's HLE Sandbox):** `coop.asi` and `six_coop_server.exe` link host Windows `ws2_32.dll` directly for full UDP/QUIC networking, while `game_scarlett_master.exe` itself remains isolated inside VODKA's `net.rs` loopback sandbox.
- **Serverless Encrypted QUIC P2P:** Copy-pasteable Ed25519 session invite tickets with automatic UDP/QUIC NAT hole-punching, **plus** direct `IP:Port` / LAN / Virtual-LAN (Tailscale/Radmin) support—with zero reliance on any central master server.
- **Strict Handshake Verification:** Verifies `1.0.2.1` executable, `six_core.dll`, active `.asi` plugin versions, and JSON catalog hashes on connect to prevent desyncs or save corruption.

---

## 5. Map Roaming & OneSync-Style Split-Authority Bubbles

- **Zero Leash in Freeroam & Mods 01–03:**
  - Players can roam opposite ends of the 18.4 × 21.0 km Leonida map at **`0 MB` extra VRAM cost** (each PC streams only its local camera view and simulates its own ~150m authority bubble: `~0.02 ms/frame` when apart, `~0.15–0.25 ms/frame` and `~60–90 KB/s` when merged).
- **Smooth Pop-In-Free Bubble Merging (`350m → 220m`):**
  - Suppresses new unsynced ambient spawns in the approach corridor between converging players and **bidirectionally adopts** both players' visible vehicles/peds at ~220m out, migrating `owner_peer_id` dynamically to whichever client is closest.
- **Soft Mission-Zone Regroup:** Applied only while an active Rockstar campaign mission is running.

---

## 6. Data-Driven 145-Mission Campaign Sync (`missions_coop.json`) & Ready-Check

To guarantee **zero mission soft-locks**, all **`145` campaign missions** are mapped in a hot-reloadable `missions_coop.json` catalog across three explicit **Control Profiles**—bound to **Character Role (`Lucia` / `Jason`)** rather than `Host / Peer 2`, so whichever client holds the active mission's lead protagonist acts as the authoritative Story Runner for zero-latency local control:

1. **`SoloSpectate`:** For solo-Lucia or solo-Jason missions; the active protagonist plays while the partner watches a synced live spectator/cutscene feed (with 2-vote cutscene skip).
2. **`TurnBasedSwitch` (Default Safe Fallback for Set-Pieces, e.g., Hospital Escape):** Live control dynamically follows whichever protagonist Rockstar's mission script makes active—Lucia's player controls Lucia's segments while Jason's player spectates, handing control over seamlessly the instant focus switches to Jason.
3. **`SimultaneousCoOp` (Open/Freeroam Duo Missions, e.g., Raul's 3 Small Banks):** Full simultaneous 2-player combat and driving with **Scripted-Control Handover** during cutscenes and forced marks.

### Pre-Mission Ready-Check + `"Clear Heat First"` Gate + Safe Auto-Park
- Entering a story mission marker sends a partner Ready prompt.
- Blocks mission launch while either player is Wanted or mid-burglary/heist/race (*"Wait for partner to lose heat / finish score"*).
- Once both accept, active Mod 02 personal vehicles are safely auto-parked back into their home bays before entering Spectate/Mission mode.

---

## 7. Combat, Wanted Levels, Revives & Social Coordination

- **Per-Player Localized Wanted Levels:** Stars attach only to players who commit or witness crimes (spreading via accomplice contagion if a partner aids you or enters your getaway vehicle).
- **Bleedout / Partner Revive & Consequential Heist Death:**
  - Hitting `0 HP` enters a downed bleedout window for physical partner revive.
  - Bleeding out respawns *only* that player at the nearest Hospital (or Police Station if Busted) **without** advancing the global world clock.
  - During **Mod 03 Planned Heists**, unrevived bleedout removes that player from the active heist (hospital/custody bail) rather than allowing infinite respawns back into the vault.
- **Contextual Friendly Fire & Host Hardcore Toggle:**
  - Friendly fire defaults to **OFF** during cooperative missions and heists (with an optional Host **100% Hardcore Friendly Fire** toggle).
  - Automatically enabled in competitive contexts (Mod 03 fight clubs, duels, pink-slip races, VIP poker, or uninvited Mod 01 trespassing into another player's private home).
- **Tactical 3D Stealth Pings & Shared GPS (Discord for Voice):**
  - Zero built-in voice-chat bloat; provides native-styled 3D quick-pings (marking guards, camera junction boxes, loot, and entries for Mod 03 100% stealth heists) plus shared pause-map GPS routes.

---

## 8. Appendix — `/grill-me` Decision Log

| # | Design Branch | Decision |
| :-: | :--- | :--- |
| 1 | **Player Count & Identity** | 4-slot protocol from day one: capped to 2P (`Lucia` + `Jason`) during story campaign; unlocks up to 4P post-campaign with customizable Associate profiles. |
| 2 | **Co-Op Ownership Split** | Shared Criminal Empire syndicate across Jason, Lucia & Associates 3–4; personal houses, garages & vehicles follow relationship state (1–2) or individual deeds (3–4) + Guest Keys. |
| 3 | **Saves & Hosting** | Dedicated Co-Op save slot + automatic QUIC peer save mirroring so any partner can host next without touching solo saves. |
| 4 | **NAT & Connection** | Serverless encrypted QUIC P2P invite tickets with NAT hole-punching + direct `IP:Port` / LAN / Tailscale fallback + strict mod/catalog hash handshake. |
| 5 | **Server & Bubbles** | FiveM-style `six_coop_server.exe` coordinator (auto-launched in-game OR 24/7 standalone headless) + OneSync split-bubbles (`220m` bidirectional merge, soft regroup in missions only). |
| 6 | **Story Mission Sync** | Per-mission `missions_coop.json` catalog mapping all 145 missions across `SoloSpectate`, `TurnBasedSwitch` (default safe fallback, e.g., Hospital Escape), and `SimultaneousCoOp` (e.g., Raul's 3 small banks). |
| 7 | **Mission Start Transition** | Ready-check prompt + `"Clear Heat First"` gate (blocks if Wanted or mid-score) + safe Mod 02 vehicle auto-park before Spectate/Mission launch. |
| 8 | **Wanted & Downed State** | Localized per-player Wanted stars (with accomplice contagion) + partner revive bleedout + per-player Hospital/Station respawn (no time skip) + consequential heist bleedout (out of heist). |
| 9 | **Friendly Fire & Keys** | Contextual friendly fire (OFF in co-op by default, Host Hardcore toggle available; ON in competitive activities/trespassing) + personal home Guest Keys. |
| 10 | **Stealth Coordination** | Tactical 3D stealth quick-pings + shared pause-map GPS waypoints (Discord for voice; no built-in VoIP bloat). |
| 11 | **Host Character Choice** | Host selects `Lucia` or `Jason` in the lobby (with consensual freeroam role-swap); `missions_coop.json` binds to Character Role and runs the active lead protagonist's client as Story Runner. |
| 12 | **Post-Intro Hosting Gate** | Co-Op hosting unlocks once the save reaches **"First Open-World Duo Freeroam"** (with optional `"New Co-Op Campaign"` jump-in from a cleared post-intro checkpoint). |
