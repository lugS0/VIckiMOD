# Testing save events with VIckiMOD Core

This Windows experiment checks whether VIckiMOD state follows the game when you load one slot and save to another. VIcki can infer which slot the game read and report where a write succeeded. The game can still reject a load. **Back up the original saves and use a separate game data directory for testing.**

## Game-synchronized saves

Use matching builds of VIckiMOD Core, Interiors and Properties with VIcki's
`mod_saves` v1 service. Enable `VICKI_MOD_SAVES=1` and
`VICKI_EXPERIMENTAL_SAVE_EVENTS=1` for the game process. A label such as
`VICKIMOD_CORE_SAVE_PROFILE=7d` does **not** isolate a game profile. In this mode
the selected game data directory determines which saves are used. Core
locates the mod catalogs and logs next to the loaded `vickimod_core.dll`, including
when VIcki loads the DLL from an extra mods folder.

VIcki asks Core for one snapshot when a game save replaces the slot's
gameplay data. Core captures the active world and its registered plugins
together while their ticks are paused. VIcki stores the result in the same
slot version as the game. A commit notification never triggers another write.
Cancelling a save, changing a setting in F11, switching slots, requesting
explicit persistence and exiting the game cannot write separate VIckiMOD saves.
Deleting the slot removes its mod data too. If the deleted slot supplied the
current world, its state remains in memory until another load or exit.

On load, an empty response from VIcki starts a fresh world. A failed read,
an invalid bundle or an uncertain load pauses stateful gameplay. Core never
imports the old JSON sidecars, validation seeds or custom balances. Disabled
plugins retain their loaded components on the next save. Synthetic money,
cash payouts, mod loot bags and property trades are disabled in this mode
while native transactions are unavailable.

Set `VICKIMOD_ECONOMY_TRACE=1` to collect [native economy diagnostics](native-economy.md)
during this same run. This flag alone enables observation. The separate
manual cash test requires the isolated 7d profile and explicit opt-in.

To test in one session, use the **Properties** tab in F11. Record the original
**Story Gate Override** on A. Change it, cancel a save, then create a new
manual save B. Reload A and B in turn. Only B should have the changed gate.
Delete the disposable B while playing B, switch characters and verify that
the tab still responds. Save to C and reload it. The gate should carry over.
If an autosave occurs, note when it happened. Compare `vickimod/logs/vickimod_core.log`
with the VIcki logs. A `save validation committed` line confirms the game
write only. Look for `VICKI_MOD_SAVE_WARNING` or `VICKI_MOD_SAVE_BLOCKED`
and verify the restored state. No separate validation JSON should appear.

For plugin authors, check [`save_events::requested()`](../crates/vickimod-sdk/src/save_events.rs)
before opening save files. Register restore and snapshot callbacks before
the first load. Copy borrowed data synchronously. Emit exactly one valid JSON
component per snapshot and return false on failure. Avoid file I/O, game
calls and long waits during capture. VIcki gives all providers a shared
500 ms deadline and limits the complete VIckiMOD bundle to 1 MiB. A failed
component invalidates the VIckiMOD bundle. In strict mode VIcki blocks that save.
Otherwise it logs a warning and can save the game without valid VIckiMOD state.

## Run without the game

Run from the VIckiMOD repository in a Windows x64 build shell.

```powershell
cargo build --locked -p vickimod-core -p vickimod-interiors -p vickimod-properties
cargo test --locked -p vickimod-core --test save_events -- --ignored --nocapture
```

Use `--release` on both commands to check the release binaries. The [test host](../crates/vickimod-core/tests/save_events.rs) copies the DLLs and its executable to a disposable directory under the Cargo build output. It supplies synthetic lifecycle and save events, checks both switches independently, simulates a missing event service and a host without deletion support and verifies the wallet, interior records and property flags after saving and reloading. It also checks slot reuse, restoration after deletion, recovery of archived files and rejection of cross-provider deletions. It leaves the test directory for inspection on failure.

The smoke test also loads all three DLLs from an extra mods directory and
exercises the synchronized service with synthetic game events. It checks
pre-commit capture, restore, deletion, the absence of separate writes,
unavailable services and rejection of failed reads.

## Legacy validation with a disposable installation

The remaining instructions describe the older JSON experiment only. Leave
`VICKI_MOD_SAVES` unset for these checks.

Use a separate game save profile and a matching build of [VIcki with deletion events](https://github.com/lugS0/VIcki/blob/bfc4a30a33be3ca5cde66ddd679c055275373c7b/docs/development/game-events.md#experimental-save-event-delivery). Install `vickimod_core.dll`, `vickimod_interiors.asi` and `vickimod_properties.asi` from the same build. **The test directory only isolates VIckiMOD mod state. The game still writes its own saves.**

From the test runtime directory, start the launcher in a fresh PowerShell window with no launcher already running.

```powershell
$env:VICKI_EXPERIMENTAL_SAVE_EVENTS = '1'
$env:VICKIMOD_CORE_SAVE_PROFILE = 'trial-01'
$env:VICKI_TRACE_SAVE_SLOTS = '1'  # Optional diagnostics
.\vicki-launcher.exe
```

The first two settings together activate validation. With either absent, normal timestamp discovery and saving remain enabled. Close the test launcher and shell to return to normal launches. Avoid setting these variables permanently.

Use a different profile label for each game account or save set. Choose 1–48 ASCII letters, digits, hyphens or underscores. Windows usually ignores case. VIcki's numeric provider scope only identifies a provider within one process. Core rejects changes during a session and relies on your label across restarts.

For the example above, the validation directory is `mods/vickimod/save-validation/profile-trial-01/`. Start empty or place **copies** of the corresponding `SARC0002.vickimod.json`, `SARC0002.interiors.json` and `SARC0002.properties.json` there before launch. Substitute your actual slot. Core reads these seeds only when the slot has no validation snapshot. It never imports files automatically from `mods/vickimod/saves/`. Missing components start with defaults.

1. Load A and check `mods/vickimod/logs/vickimod_core.log` for `save validation loaded`. Change something observable, such as the wallet.
2. Cancel a save. Check that no snapshot appeared for the cancelled destination.
3. Save to B. Look for `save validation committed` and `SARCxxxx.validation.json` for B. A should be unchanged. The loaded slot stays A.
4. Reload A, then B. Verify that only B has the new state. Save to B again and reload it. Repeat with an autosave when possible.
5. Compare the Core log with the VIcki trace. Check that normal mod save files stayed unchanged.

## One session for protagonist, property and save checks

Install matching Core, Interiors and Properties binaries. Use F11 and PgUp/PgDn
to switch tabs. Core reads the local campaign character on the game thread.
It needs two matching samples after a change or load. While the character is
unknown, the tabs show a waiting message and both plugins pause interactions.
The Interiors character display is read-only. Validation records changes under
`protagonist`, `wallet`, `deed` and `properties` in the Core log.

1. Load a baseline save A. Compare the on-screen character with the name at
   the top of Properties. Check the buyer of an existing property. Old deeds
   and balances retain their recorded owner, even after switching characters.
2. In free roam, switch to Jason. Wait for his name, then use the Properties
   dev grant once. With 7th Avenue Garage available, select **Buy Selected**
   for $85,000. A $250,000 BuckMe grant leaves a net increase of $165,000.
   The browser should show Jason as the buyer. Optionally store a car in an
   empty bay and check its owner. Use a different available garage if needed.
3. Make a **new disposable** manual save B. Switch to Lucia and check her
   separate wallet. Portfolio access can be shared while the buyer stays Jason.
   Reload B and verify the deed and both balances by switching as needed.
4. Load A again. The new purchase should be absent. Delete only B, then
   make another disposable save from A. Check the deletion and reuse evidence
   below. Slot numbering and whether an autosave occurs are up to the game.

If the displayed character is wrong or stays unknown, skip financial actions.
A short note of the character and action is enough to correlate the log.
Save, load and deletion checks can still be collected in that session.

## Check deletion and reuse

Only use the disposable installation. Create a save B with recognizable mod state, then load a different save A. Delete B through the game. Match the runtime's `delete` line with Core's `save validation deleted` entry. The active load should stay A. If you save A into the same slot number, verify the replacement contains A’s state. The game may allocate a new number instead.

To check deletion during play, load a **disposable** save B, then delete B
while its world is still running. Open F11 and switch characters. Check that
Properties still responds and shows the new character. Make a new manual save
C, then reload C and verify the wallet and deeds. A subsequent autosave can
also receive a snapshot. Cancelling deletion should produce no archive.

Core keeps the running state in memory only when VIcki reports an invalidation
immediately followed by deletion of the loaded slot in the same update,
generation and provider. The log marks the deletion and subsequent commits
with `detached=true`. The old name remains as the source label until a load.
Only a confirmed game write creates a new snapshot, even when the game reuses
the deleted number. A clock load, intervening event or ambiguous invalidation
keeps updates suspended until an inferred load.

Core moves only the matching validation snapshot and seed copies into `orphaned/SARCxxxx-1/` inside the chosen profile. Later deletions use a new number. No archive is created for a slot with no validation files. Core never restores from these directories. A reused slot starts from defaults unless it has received a fresh snapshot or new seeds.

A `SARCxxxx.deleting` directory indicates an interrupted archive. Core blocks that slot even after restart to prevent restoring a partial set of files. Keep the entire profile for inspection and choose a fresh test label. For recovery, copy a complete archived snapshot into a separate profile only after verifying that it corresponds to the intended game save.

## How the handoff works

Core requests `LOAD_OBSERVED`, `SAVE_COMMITTED` and `SAVE_DELETED` at `READY`. A runtime lacking any of these capabilities cannot run this experiment. The callback copies each event into a bounded queue. A worker serializes restores and snapshots with plugin ticks. The clock hook, timestamp poller, explicit persistence requests and plugin maintenance or shutdown paths cannot write normal sidecars in this mode.

An unknown load suspends ticks and leaves commits without a source to copy unless the matching deletion above confirms that the same world is still running. An inferred load restores test state, including on a reload of the same slot. Only a successful write with the matching load generation can create or replace a snapshot. Core combines its state and participating plugin data in one file and replaces it by rename. A save to B never switches the loaded state to B.

[The optional registration export](../crates/vickimod-sdk/src/save_events.rs) keeps the v7 tables unchanged. Participating plugins register before the first inferred load and provide synchronous restore and snapshot callbacks. Each module copies borrowed JSON before returning. Ordinary v7 plugins still receive slot notifications after restore. Only the matching Core, Interiors and Properties implementations participate in snapshot isolation.

If the service is missing, Core waits without falling back to timestamps. Invalid events, a detected generation gap, a scope change, a full queue, incompatible registration or a failed snapshot pause validation for the session. Check the VIcki and Core logs and restart with a fresh test label if necessary.

The worker captures state after notification. Game updates can delay delivery, VIcki only retains 32 changes, and shutdown can discard queued work. A missed write may be invisible to Core. An overrun reported on the deletion channel pauses validation. Events cannot cover deletions made outside the running game or before subscription. Use a fresh profile after external changes or an interrupted session. In-game deletion and slot reuse still need testing before this can replace normal persistence.
