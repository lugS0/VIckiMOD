# VIckiMOD Playground

VIckiMOD Playground is an optional Windows validation plugin. It uses the VIckiMOD
Core v7 tick callback, the VIcki v1 lifecycle and optional host services.
Use it on a copied profile. Leave it out of player packages. See
[Phase 7 status](phase-7.md) for test results and [Workshop](../examples/vickimod-workshop/)
for a separate gameplay plugin that uses the public interfaces.

## Try one session

Start the isolated Playground profile. Press **F11** outdoors on foot.
The first screen lists the tools in the current section. Left and Right
change sections, Up and Down choose a tool and Enter opens it. Backspace
returns to the list. Page Up and Page Down switch tools within a section.
F11 closes the menu and resumes the last screen next time.

| Section | Tools |
|---|---|
| Mods | Interiors, Properties and other registered plugins |
| Testing | Loot Lab, Native previews, World Loot, Playground |
| Money | BuckMe, Payments, Economy |
| Details | Inventory, Evidence, Loot catalog |

In **Details → Inventory**, Left and Right switch between Named, All and
IDs. Named shows recognized items, quantities and parent or bag context.
All keeps unmatched entries visible. IDs shows the raw item, slot and
parent identifiers. Each view is a snapshot of up to 96 entries. A partial
snapshot may omit items. Never use a shared display name to target a write.

Only installed tools appear. Select **Testing → Playground** for these checks.

1. Look for **VIckiMOD Playground online**. Switch characters, enter a vehicle and exit it. Check the character, clock, wanted level and travel mode.
2. Choose **Place station**, close F11 and walk to the marker six metres ahead. When within 2.5 metres, press the displayed loot control (default **E** or controller **Y**). Expect a HUD notification. Reopen F11 to move or clear the marker. The blue map area depends on native map support. Placement projects the current heading at the player's height, so use flat, clear ground.
3. Use **Capture sample** to mark a point in the event history. **Show notification** exercises the label and HUD independently.
4. Optional vehicle test on a disposable profile only. Enter and exit an ordinary vehicle. Stand outdoors with ten metres clear ahead, select **Spawn last vehicle** and press **Enter** twice within six seconds. This invokes the existing Core cheat-based spawn path. Leave the vehicle and select **Remove demo vehicle** before switching characters or loading another save. Requests are asynchronous. A queued removal still needs a visual check. Changing world or actor discards the demo handle.

The station is an interaction marker. It creates no inventory, loot prop or filled bag. The label demonstrates registration of a new plain string. Seeing the HUD text confirms the registry read and HUD path. An actual missing-key lookup in the game's own UI is a separate test. No new model or texture is registered here.

## Combined validation

See [World loot and container experiments](world-loot.md) for the separate
Inventory and World Loot tabs. With content testing enabled, Playground
participates in synchronized game saves. The [entity](entities.md) and
[named placement](entity-components.md) tests exercise multiple sites.

- In **Payments**, choose VIckiMOD Delivery or VIckiMOD Garage with Up or Down. Use
  Left or Right for the amount. Enter requests a preview. Press Page Up to
  reach **BuckMe**, release the keys and check the name, amount and projected
  balance. A new Enter confirms. Check the phone notification, history and
  balances. The custom name appears in the preview and SDK receipt. See [payment limits and flags](native-economy.md#requesting-a-checking-payment).
  The older $1 shortcuts share the same per-direction limit.
- In **Loot Lab**, compare the A and B counts with one or two bags equipped.
  Up from Weed selects Target. Left and Right cycle Auto, A and B.
  Return to an item and preview Direct +1 with Enter. Read the Game slot
  and projected quantity. An arrow cancels review. A fresh Enter confirms.
  Four Right presses on an item select -1 from +1. Review the slot again.
  See [inventory tests](native-economy.md#adding-or-removing-items).
- In **Testing → Native previews**, scan pickup definitions or select
  Bag, Weed or Marked bills. A spawn requires two Enter presses. Stay
  clear until removal. The MCP monitor only checks connectivity, samples
  state and surveys definitions. It never spawns an object automatically.
- In **Testing → World Loot**, place a case on clear ground. Close F11,
  approach the cyan marker and use the game's loot control to inspect
  the planned contents in the HUD. This leaves inventory and collection
  state unchanged. See [pickup diagnostics](world-loot.md#display-and-pickup-diagnostics).
- On **Playground**, choose a weed prop, empty bag, mixed bag or copy of the
  currently observed bag. On the mixed row, Left and Right select 1, 2, 5 or 10
  units of weed alongside one each of jewelry and marked bills. Enter checks
  the manifest against the catalog and places a preview station. Walk up and
  interact, then clear it. These previews never grant the items.
- Picking up ordinary world loot tests a separate observation path.
  Check `loot_observation` and `experiment` in the bridge state. The money,
  inventory and watch tools can follow changing state during play.
- Archive `history.jsonl`, `state.json` and `events.jsonl` after exit. Start
  each session with a clean bridge directory. The plugin creates the history
  file exclusively and caps it at 32 MiB. Check `history_truncated` before
  interpreting gaps. The rolling event file keeps 64 recent changes.

## Reuse the interfaces

- [Frame and Station](../crates/vickimod-sdk/src/world.rs) use a validated character sample, clock, velocity, heading, interior, vehicle and wanted level. Compare frames only within a continuous world. Give each plugin its own UI channel and reuse the area key when moving a marker. Clear input when the player leaves range.
- [Host integration](../plugins/vickimod-playground/src/host.rs) discovers the optional `game_state` poller at READY. The plugin checks the version and size of the host table. A missing or stale update disables bridge actions. The independent `vicki_labels_v1` export submits `MOD_VICKIMOD_PLAYGROUND` for fallback on missing stock keys.
- [Playground](../plugins/vickimod-playground/src/lib.rs) also polls the optional route and [economy APIs](native-economy.md). The bridge exposes cash, checking and savings in that order, the last observed debit and available bag item IDs and counts. Missing data is inconclusive. Check transaction names in the native app.

## Validation and tooling

Use the [managed Windows controller](https://github.com/lugS0/VIcki/blob/main/docs/playground-mcp.md#managed-windows-validation)
to build, check and update the disposable copy. It enables
`vickimod-core/validation` in a separate `target/playground` directory. The
[normal Core build](sdk-readiness.md#build-and-runtime-gates) omits
experimental write access. Runtime profile and session checks still apply.

For an offline test of the validation code from the VIckiMOD root, use

```powershell
cargo test --offline --locked --target-dir target/playground -p vickimod-core -p vickimod-playground -p vickimod-sdk --features vickimod-core/validation --lib
```

Install the Playground DLL as `vickimod_playground.asi` beside the validation
`vickimod_core.dll`. The executable's parent directory and `validation-7d`
must be siblings. The launcher must set both data variables
(`LARP_DATA_DIR`, `VICKI_VALIDATION_DATA_DIR`) to that profile's `data`
folder and both mods variables (`LARP_MODS_DIR`, `VICKI_VALIDATION_MODS_DIR`)
to its `mods` folder. Set `VICKIMOD_CORE_SAVE_PROFILE=7d`, `VICKI_MOD_SAVES=1`
and `VICKI_EXPERIMENTAL_SAVE_EVENTS=1`. Create an ordinary private
`playground` directory under the profile and generate a fresh 32-digit
hexadecimal `VICKIMOD_PLAYGROUND_SESSION` for each launch.

The [MCP server and CLI](https://github.com/lugS0/VIcki/blob/main/docs/playground-mcp.md)
read a snapshot and bounded event history. File I/O runs off the game
thread. The session ID prevents accidental cross-session commands. Local
readers can see it, so keep the directory private. The bridge has no
direct save editor, script interpreter or arbitrary native call interface.

## Managed validation

Use a disposable profile with backups. Setting `VICKIMOD_PLAYGROUND_AUTOMATION=1`
in a dedicated validation launch allows a trusted local agent to run the
following named operations **without F11 input**. Anyone able to write
commands to this directory can request the same operations. The game can
save the resulting changes to this copy. Leave the flag unset for a manual
session. The existing profile, session, content and economy checks still apply.

| Operation | Limits and evidence |
|---|---|
| `placecase`, `placeloose`, `inspectsite`, `clearsite` | A temporary plan about two metres ahead takes precedence over a saved site for up to 60 seconds. Check `world_loot.temporary`, `inspections` and `last_inspection`. Clearing the plan reveals the original site. These actions award nothing. |
| `approachsite` | Request one short horizontal teleport per process to within two metres of a registered marker. The marker must be over 2.5 and at most 5 metres away on level ground. There is no obstacle check. Verify position and range after dispatch. |
| `weedpreview`, `billspreview`, `previewclear` | Temporary native requests share the bag preview lifecycle. Stay clear. Verify presence and removal in `diagnostics.visual`. |
| `addunit`, `removeunit` | Select an existing supported stack in equipped slot A or B. A paired removal requires the same actor, item, slot, container types and observed counts. Any removal must leave at least one unit. Check both slots in `pickup.receipts`. |
| `credit1`, `debit1`, `credit5`, `debit5`, `credit25`, `debit25` | The [checking trial](native-economy.md#requesting-a-checking-payment) still requires a verified preview, capacity and route. The two larger amounts also require the preset flag. Check the receipt, report and resulting balance. |

Stand still outdoors on foot with both menus closed, no mission and no wanted level.
A managed session can stay in the background with its game window visible.
Keep focus stable during a trial. Inventory and payment tests each allow a
single submission per direction, shared with manual tests. Stop on any
uncertain result. A queue acknowledgement alone cannot confirm success.
Inspecting a site through MCP exercises the HUD handler without testing
whether the physical loot button or controller prompt worked.
