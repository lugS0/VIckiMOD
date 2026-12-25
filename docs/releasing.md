# Versioning and releases

VIckiMOD has its own version. The source of truth is `workspace.package.version` in [Cargo.toml](../Cargo.toml). The game build, VIckiMOD Core ABI and VIcki version describe compatibility and can change independently.

## Prepare

1. Set the version in `Cargo.toml` and refresh workspace entries in `Cargo.lock` with `cargo check --workspace --offline`. Review the lockfile diff. Use `X.Y.Z`, `X.Y.Z-beta.N` or `X.Y.Z-rc.N` without leading zeroes.
2. Put the version without a leading `v` in the first numbered heading of [CHANGELOG.md](../CHANGELOG.md). Describe the changes, required inputs and compatibility limits.
3. Run the [build checks](building.md#run-the-release-checks), verify a clean extraction and test in-game with a backed-up save. Check Interiors and Vehicles independently. CI uses synthetic fixtures and cannot verify gameplay.
4. Sign and push the reviewed commits to `main`. Confirm your working tree is clean and `git rev-parse HEAD origin/main` prints the same commit twice.

## Rehearse locally

Use Python 3.11 or newer, OpenSSH with SSH signing support and the [build prerequisites](building.md). Run from the checkout root. No tag, GitHub credentials, publisher key or game files are needed.

```powershell
python -I -B scripts/build_public.py
python -I -B scripts/finalize_release.py rehearse dist/preview
```

The rehearsal takes the unsigned preview through a local draft, verifies package contents, signs both JSON files with a disposable Ed25519 key and downloads the staged files again for verification. It also checks the individual packages as a consumer would. The test key and draft live in temporary directories. The unsigned preview remains in `dist/preview/`. The launcher treats arbitrary previews as unverified.

### Check a clean player installation

On Windows the public build checks the combined ZIP byte for byte against
the fresh build before running its tools. In a temporary folder it checks
both native tool entry points, prepares Core alone, verifies the installed
files and confirms a second setup refuses to overwrite them. The
[save handoff test](../crates/vickimod-core/tests/save_events.rs) loads the
packaged Core, Interiors and Properties with synthetic host callbacks.
Draft review and download verification never run binaries from a download.

With a sibling VIcki checkout, run the
[launcher preview tests](https://github.com/lugS0/VIcki/blob/main/docs/mod-manifest.md#test-an-unsigned-vickimod-preview)
against the same folder. Before publishing, check the actual signed
release separately. Preview results do not cover in-game rendering,
real game saves or co-op sessions.

## Release assets

All packages use the same VIckiMOD version and target the same game build. Download Core once per release. Every plugin lists `core` in `requires`. Use matching versions even if an older plugin seems to work.

| Files | Purpose |
| --- | --- |
| `vickimod-core-win64.zip` | Shared DLL, data, example settings, notices, setup script and guide |
| `vickimod-<plugin>-win64.zip` | One optional ASI per ZIP, its license and any dedicated tools |
| `vickimod-index.json` and `.sig` | Signed list of components, dependencies, file sizes and SHA-256 digests, including the combined ZIP and launcher manifest |
| `vickimod-win64.zip` | Compatibility download for the current launcher and complete manual installations |
| `vicki-mod.json` and `.sig` | Schema 1 launcher recipe for Core, Vehicles and Interiors |
| `SHA256SUMS.txt` | Checksums for the eleven ZIPs and both unsigned JSON documents |

Each individual archive includes `checksums/<id>.txt`. Extracting any combination of packages into a new folder produces no overlapping paths. The combined ZIP contains the same built files, with its own inventory. Vehicle assets, game files, generated catalogs and private distributions stay outside the release.

The launcher compares individual ZIP hashes across releases. The public build uses MSVC `/Brepro` to keep linker timestamps independent of the clock. Both combined and individual ZIPs use sorted entries and fixed timestamps and permissions, including the inventory. Changes to binaries, licenses or the compressor can still change a ZIP. Compare the two signed indexes to check which archives changed.

## Verify downloads

For manual installation, get `vickimod-index.json`, `vickimod-index.json.sig`, Core and the plugin ZIPs you want from one release. From a trusted checkout of this project, verify the index with the pinned publisher key and check the selected ZIPs. For example, to check Core, GPS and Vehicles for version 0.1.0, run

```powershell
python -I -B scripts/finalize_release.py verify .\downloads 0.1.0 gps vehicles
```

Use the release's actual version without `v`. The verifier always checks Core. It needs no account, network access or installation. Stop if verification fails. The [launcher installation](installation.md#install-with-the-launcher) checks the combined ZIP using the separate launcher manifest and signature.

## Create a draft

**Pushing a matching signed tag starts a draft build.** Branch pushes and pull requests have no release side effects. Only push the intended tag after reviewing the version, changelog, source and local tests. Use the lugS0 SSH signing key through the local agent.

```powershell
$tag = python -I -B -c "import tomllib; print('v' + tomllib.load(open('Cargo.toml','rb'))['workspace']['package']['version'])"
git tag -s $tag -m "VIckiMOD $tag"
git verify-tag $tag
```

When ready to request the draft, run `git push origin "refs/tags/$tag"`. Leave protected tags intact.

1. The [Windows job](../.github/workflows/release.yml) checks the signed tag against the pinned key, verifies the event and ancestry on `origin/main`, runs tests and builds the Windows and Linux tools. It compares the split archives with the combined build. Save the **SHA256SUMS.txt digest for local review** from this trusted build log.
2. The read-only Linux job checks the exact artifact, compares both native tools against the individual archives, runs their entry points, then runs importer tests and Clippy.
3. The draft job alone has write permission. It checks the artifact and inventory hashes and rechecks the signed tag object. It creates a draft with 14 assets. Release notes become the draft body. The workflow has no signing key or publication step.

## Review and publish

Use a clean checkout of the tagged commit with the matching local tag, an up-to-date `origin/main` and GitHub CLI authenticated as `lugS0`. Review the draft, source commit, checks and notes. Supply the trusted checksum-file digest from the Windows build log independently of the draft.

```powershell
$pin = Read-Host "SHA-256 of SHA256SUMS.txt from the trusted build job"
python -I -B scripts/finalize_release.py review $tag --sums-sha256 $pin
```

Review is read-only. It checks the signed tag, release channel, notes, pinned inventory, exact asset list, source data, ZIP contents and generated recipes. If anything differs, investigate before signing. Never change a checksum to make a mismatch pass.

Only when ready to make the draft public, run

```powershell
python -I -B scripts/finalize_release.py publish $tag --sums-sha256 $pin
```

The command repeats review, then requests SSH signatures through the local agent. The index uses `vickimod-index-v1` and the launcher uses `vicki-mod-v1`. It uploads only missing signatures, then retrieves and verifies the entire signed set again before publishing the same draft by ID. Beta and RC builds remain prereleases and stay out of Latest. After a partial upload, rerun review first. A valid signature is reused. Changed or invalid assets stop publication. After publication, verify the downloads and run the [installation checks](installation.md).

## Launcher manifest and optional signing

The combined manifest pins the exact ZIP and all four tool digests. For an older combined-only workflow, `python -I -B scripts/build_public.py --manifest-only target/review` regenerates the unsigned recipe from a matching combined ZIP and checksum list using the corresponding source revision. This command never signs or publishes. Keep signed sets separate. Editing even the line endings of signed JSON invalidates its signature.

## Interior catalog compatibility

Test [catalog reuse and generation](installation.md#install-vickimod-interiors-with-the-launcher) separately. Catalog schema 1 targets game build 1.0.2.1. The launcher selects `tools/vickimod-catalog.exe` on Windows x64 or `tools/vickimod-catalog` on Linux x64. Both executables include the reviewed placement corrections. Generated data stays local.

For a scanner or placement correction change, [compare the output](building.md#compare-the-native-and-reference-generators) before signing. A compatible signed build can change the release version, ZIP digest and four tool digests. Changes to destinations, inputs or commands require a launcher recipe update.

## Vehicle data compatibility

The public build runs independently of Real Car Logos. A first full import needs the [original v1.9 release](https://github.com/robin00795/gta6-real-car-logos/releases/tag/v1.9) and stock game files. The pack supplies differences against specific resources. The [offline importer](../plugins/vickimod-vehicles/src/assets/offline.rs) reconstructs model bodies and saves some stock metadata alongside the changed files. Keep these inputs and outputs on the player's machine, out of Git, CI caches and release artifacts.

For ordinary VIckiMOD updates, test [reuse of an existing import](installation.md#reuse-a-vehicle-import-on-update). For a new pack version, review the upstream [credits](https://github.com/robin00795/gta6-real-car-logos/blob/v1.9/paquet/CREDITS.txt), validate the new resources and model list locally and update the ZIP and pack checksums, importer checks and private packer fixtures together. Record any required reimport in the changelog.

[Back to VIckiMOD](../README.md)
