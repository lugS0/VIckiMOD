# Robberies and activities design

> **Design archive.** This document records early plans and may use older names. See the [current plugin list](../README.md#choose-your-plugins) and [installation guide](installation.md) for available features and files.

---

## 1. Scope Split & Modular Packaging

Mod 03 is split into **two independent `.asi` plugins** running on `vickimod_core.dll` so each can be developed, tested, and toggled independently in VIcki's Mods UI:

1. **`robberies.asi`** — Dynamic mid-tier open-world scores and planned multi-stage heists.
2. **`activities.asi`** — Post-campaign repeatable racing, criminal contracts, backroom gambling, and couple hangouts.

> [!NOTE]
> **Deferred Future Track (3D Asset Phase):** **Custom Vehicles** and **Custom Weapons** are explicitly deferred until external RAGE 9 3D mesh authoring/import tooling (`RSC50` RDNA2 meshlets + Scarlett hardware RT BVHs + `TTPF` texture pools) matures.

---

## 2. Campaign vs. Post-Campaign Pacing Philosophy

- **During Main Story Campaign:** Keep narrative pacing clean and unbloated—only light, organic emergent scores (such as stumbling across an armored cash truck or freeroam target) appear naturally.
- **Post-Campaign Endgame:** Unlock the full **Planned Multi-Stage Heists** planning board and all **World Activities** (`activities.asi`) so the post-story world delivers a deep, repeatable endgame loop.

---

## 3. Pillar 1 — Custom Robberies & Planned Heists (`robberies.asi`)

### Target Tiers
- **Dynamic Mid-Tier Scores:** Armored cash trucks, luxury yachts, freight trains, high-end vehicle showrooms, and rival gang stash convoys.
- **Planned Multi-Stage Heists:** Vault banks, VIP clubs/casinos, reserve depots, and fortified cartel estates.

### Systemic Open-World Prep & Mod 01/02 Integration
- Plan diegetically at an owned **Mod 02 Safehouse / HQ Board** (with a starter motel/trunk fallback if unowned).
- **Organic Casing & Prep:** Case targets in person during **Mod 01 open hours** in civilian clothes (mapping camera junction boxes, guard shift rotations, panic buttons, and vault doors), or **burgle manager homes/offices at night (Mod 01)** to steal vault codes, keycards, and blueprints instead of relying on loud thermal/explosive breaches.
- **Getaway Staging:** Stage tracker-stripped, plate-swapped getaway vehicles from your **Mod 02 bays**.

### Crew, Partner Commands & Co-Op Alignment
- Built on `vickimod_core.dll`'s **2-Operator Tactical Role abstraction**:
  - Run solo, or bring **Jason / Lucia** (when relationship is positive) and issue tactical role commands (*crowd control, vault bagging, getaway driving*).
  - Architected so **Player 2 in Mod 04 Co-Op** drops directly into Operator Slot 2 without rewriting heist logic.
- Optionally hire NPC specialists (*hacker/alarm tech, getaway driver, heavy gunman*) for a `%` cut when estranged or tackling large 3–4 person vault jobs.

### Tactical Execution: Hard 100% Ghost Route + Grounded *"Heat"* Loud Fallback
- **Viable (Hard) 100% Stealth Completion:** Perfect prep and execution—disabling alarm/camera junction boxes, using stolen codes, quietly subduing/zip-tying isolated staff before panic buttons or radio check-ins trigger, and slipping out into a clean loading-bay vehicle—allows emptying major targets with **zero shots fired, zero police dispatch, and minimal post-heist heat**.
- **Zero Artificial `"Mission Failed"` Screens:** Blown stealth *never* triggers a forced game-over reload. Instead, it flows seamlessly into loud tactical survival:
  - Crowd/hostage intimidation to delay silent alarms.
  - Real duffel-bag movement weight on large hauls.
  - Timed patrol → SWAT perimeter → helicopter escalation.
  - Rescuing downed crew (leaving hired specialists behind risks arrest and hush-money/warrant heat).
  - Swapping into a staged "clean" secondary getaway vehicle.

### High-Heat Payouts into Mod 02 Economy
- Big scores pay out **Marked Dirty Cash, Gold Bullion, Bearer Bonds, and High-Grade Contraband**, routed through **Mod 02 stash vaults**, high-tier Import Dock fences, and **Laundering Fronts** into Clean `BuckMe`.

---

## 4. Pillar 2 — Post-Campaign World Activities (`activities.asi`)

### 100% Diegetic Discovery (Zero Glowing Street Corona Rings)
Activities run on real world schedules via physical venues, Chop Shop/Dock boards, and scheduled burner-phone tips (with an optional pause-map filter for known venues):

1. **Underground Racing & Pink-Slip Car Meets:**
   - Rotating night meets (industrial lots, street circuits, `Lo_Rtrk02` Raceway, `Thrillbilly Mud Club`, Keys boat runs) announced via burner texts.
   - Wager Dirty Cash, Clean `BuckMe`, or **real Mod 02 vehicle Pink Slips**: winning transfers the rival's physical car and deed to your bay; losing transfers yours—and welching/shooting to steal your lost car back gets you banned and hunted by the race circuit until bought out.
2. **Criminal Side-Hustles & Fixer Contracts:**
   - Physical car-boost export chalkboards at Chop Shops & Import Docks, underground bare-knuckle fight brackets in Mod 01 warehouses, targeted hit/debt-collection contracts, and low-altitude bush-plane / Keys speedboat smuggling runs.
3. **High-Stakes Backroom Gambling (with Table Robbery!):**
   - High-roller poker, blackjack, and dice tables operating on evening schedules inside Mod 01 VIP lounges and gang backrooms.
   - Play legitimately with Dirty Cash or Clean `BuckMe`—**or draw a weapon to rob the table's pot**, sparking immediate room-wide bodyguard combat and persistent rival faction hit-squad retaliation against you and your Mod 02 fronts.
4. **Couple Hangouts & Lifestyle Dates:**
   - Invite Jason/Lucia in person or via text to Mod 01 clubs, bars, restaurants, yachts, and pool/minigames—spending Clean `BuckMe` while actively repairing/maintaining the **Mod 02 relationship state** that keeps your property empire shared.

---

## 5. Appendix — `/grill-me` Decision Log

| # | Design Branch | Decision |
| :-: | :--- | :--- |
| 1 | **Robbery Scale** | Both dynamic mid-tier open-world scores (armored trucks, yachts, trains, showrooms, convoys) AND planned multi-stage heists (vault banks, casinos/clubs, cartel estates). |
| 2 | **Crew & Teamwork** | Solo or Jason/Lucia duo with tactical role commands (Co-Op ready for Mod 04) + optional hired NPC specialists for a `%` cut. |
| 3 | **Prep & Economy Link** | Systemic open-world prep: safehouse/HQ board, Mod 01 open-hours casing & night burglaries for codes, Mod 02 getaway staging, and payouts into Mod 02 vaults/laundering. |
| 4 | **Activities Scope** | Post-campaign focus: underground racing & pink-slip car meets, criminal side-hustles & contracts, high-stakes backroom gambling (with table robbery), and couple hangouts (repairing Mod 02 relationship). |
| 5 | **Campaign Pacing** | Light emergent scores during main story; Planned Heists board + full Activities unlocked in post-campaign endgame. |
| 6 | **Custom Vehicles** | Deferred to a later phase when RAGE 9 3D mesh import tools (`RSC50` + Scarlett BVH + `TTPF`) mature. |
| 7 | **Custom Weapons** | Deferred completely alongside Custom Vehicles so Mod 03 focuses 100% on Robberies & Post-Campaign Activities. |
| 8 | **Heist Tone & Stealth** | Grounded *"Heat" / "Three Leaf Clover"* tactical realism (zip-ties, security rooms, bag weight, timed SWAT escalation, switch cars) **with** a viable (hard) 100% stealth ghost route. |
| 9 | **Activity Discovery** | Diegetic physical venues, Chop Shop/Dock boards, and scheduled burner texts (zero glowing street rings; optional map filter for known venues). |
| 10 | **Fallout & Consequences** | Zero artificial `"Mission Failed"` screens: blown stealth → loud survival (downed-crew arrest heat); real Mod 02 pink-slip deeds (welching → circuit ban/hunt); robbing poker pots → bodyguard combat & gang hit squads. |
| 11 | **Modular Packaging** | Split into two independent plugins (`robberies.asi` + `activities.asi`) on `vickimod_core.dll`. |
