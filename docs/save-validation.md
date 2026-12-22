# Testing save events with Six Core

This Windows experiment checks whether Six state follows the game when you load one slot and save to another. VODKA can infer which slot the game read and report where a write succeeded. The game can still reject a load. **Keep validation files separate from normal saves.**

## Run without the game

Run from the Six Mods repository in a Windows x64 build shell.

```powershell
cargo build --locked -p six-core -p six-interiors -p six-properties
cargo test --locked -p six-core --test save_events -- --ignored --nocapture
```

Use `--release` on both commands to check the release binaries. The [test host](../crates/six-core/tests/save_events.rs) copies the DLLs and its executable to a disposable directory under the Cargo build output. It supplies synthetic lifecycle and save events, checks both switches independently, simulates a missing event service and verifies the wallet, interior records and property flags after saving and reloading. It also checks that a provider change stops writes. It leaves the test directory for inspection on failure.

## Run with a disposable installation

Use a separate game save profile and a matching build of [Six VODKA with experimental events](https://github.com/lugS0/six-vodka/blob/3ec350dea502284d25043616a10c12eb47c181a6/docs/development/game-events.md#experimental-save-event-delivery). Install `six_core.dll`, `six_interiors.asi` and `six_properties.asi` from the same build. **The test directory only isolates Six mod state. The game still writes its own saves.**

From the test runtime directory, start the launcher in a fresh PowerShell window with no launcher already running.

```powershell
$env:VODKA_EXPERIMENTAL_SAVE_EVENTS = '1'
$env:SIX_CORE_SAVE_PROFILE = 'trial-01'
$env:VODKA_TRACE_SAVE_SLOTS = '1'  # Optional diagnostics
.\vodka-launcher.exe
```

The first two settings together activate validation. With either absent, normal timestamp discovery and saving remain enabled. Close the test launcher and shell to return to normal launches. Avoid setting these variables permanently.

Use a different profile label for each game account or save set. Choose 1–48 ASCII letters, digits, hyphens or underscores. Windows usually ignores case. VODKA's numeric provider scope only identifies a provider within one process. Core rejects changes during a session and relies on your label across restarts.

For the example above, the validation directory is `mods/six_mods/save-validation/profile-trial-01/`. Start empty or place **copies** of the corresponding `SARC0002.six-mods.json`, `SARC0002.interiors.json` and `SARC0002.properties.json` there before launch. Substitute your actual slot. Core reads these seeds only when the slot has no validation snapshot. It never imports files automatically from `mods/six_mods/saves/`. Missing components start with defaults.

1. Load A and check `mods/six_mods/logs/six_core.log` for `save validation loaded`. Change something observable, such as the wallet.
2. Cancel a save. Check that no snapshot appeared for the cancelled destination.
3. Save to B. Look for `save validation committed` and `SARCxxxx.validation.json` for B. A should be unchanged. The loaded slot stays A.
4. Reload A, then B. Verify that only B has the new state. Save to B again and reload it. Repeat with an autosave when possible.
5. Compare the Core log with the VODKA trace. Check that normal mod save files stayed unchanged.

## How the handoff works

Core requests both `LOAD_OBSERVED` and `SAVE_COMMITTED` at `READY`. The callback copies each event into a bounded queue. A worker serializes restores and snapshots with plugin ticks. The clock hook, timestamp poller, explicit persistence requests and plugin maintenance or shutdown paths cannot write normal sidecars in this mode.

An unknown load suspends ticks and leaves commits without a source to copy. An inferred load restores test state, including on a reload of the same slot. Only a successful write with the matching load generation can create or replace a snapshot. Core combines its state and participating plugin data in one file and replaces it by rename. A save to B never switches the loaded state to B.

[The optional registration export](../crates/six-sdk/src/save_events.rs) keeps the v7 tables unchanged. Participating plugins register before the first inferred load and provide synchronous restore and snapshot callbacks. Each module copies borrowed JSON before returning. Ordinary v7 plugins still receive slot notifications after restore. Only the matching Core, Interiors and Properties implementations participate in snapshot isolation.

If the service is missing, Core waits without falling back to timestamps. Invalid events, a detected generation gap, a scope change, a full queue, incompatible registration or a failed snapshot pause validation for the session. Check the VODKA and Core logs and restart with a fresh test label if necessary.

The worker captures state after notification. Game updates can delay delivery, VODKA only retains 32 changes, and shutdown can discard queued work. A missed write may be invisible to Core. In-game timing, rejected loads and autosaves still need testing before this can replace normal persistence.
