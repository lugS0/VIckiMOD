# Versioning and releases

Six Mods has its own version. The source of truth is `workspace.package.version` in [Cargo.toml](../Cargo.toml). The game build, Six core ABI and Six VODKA version describe compatibility and can change independently.

## Prepare

1. Set the version in `Cargo.toml` and refresh workspace entries in `Cargo.lock` with `cargo check --workspace --offline`. Review the lockfile diff. Use `X.Y.Z`, `X.Y.Z-beta.N` or `X.Y.Z-rc.N` without leading zeroes.
2. Put the version without a leading `v` in the first numbered heading of [CHANGELOG.md](../CHANGELOG.md). Describe the changes, required inputs and compatibility limits.
3. Run the [build checks](building.md#run-the-release-checks), verify a clean extraction and test in-game with a backed-up save. Check Interiors and Vehicles independently. CI uses synthetic fixtures and cannot verify gameplay.
4. Sign and push the reviewed commits to `main`. Confirm your working tree is clean and `git rev-parse HEAD origin/main` prints the same commit twice.

## Publish deliberately

**Pushing a matching new version tag initiates publication.** Only the owner can create `v*` tags. The repository rules prevent changes and deletion. Use a signed annotated tag and verify the signature locally. The workflow checks the tag target and ancestry. It does not authenticate the signer's identity.

```powershell
$tag = python -I -B -c "import tomllib; print('v' + tomllib.load(open('Cargo.toml','rb'))['workspace']['package']['version'])"
git tag -s $tag -m "Six Mods $tag"
git verify-tag $tag
```

When ready to publish that exact version, run `git push origin "refs/tags/$tag"`. Do not push unrelated tags.

## What runs

The [release workflow](../.github/workflows/release.yml) runs on new version tags only. Branch pushes and pull requests have no release side effects.

- A read-only Windows job tests the locked workspace, Clippy, catalog generator and packaging fixtures. It verifies the tag and event against a clean checkout reachable from `origin/main`, builds new x64 binaries, checks the binary headers and build paths and verifies the ZIP inventory. It transfers only the ZIP, its checksum and the release notes.
- A read-only Linux job retrieves the same artifact by ID and compares the ZIP against the Windows job's SHA-256 before running either tool. It checks the two native entry points without game files, then runs tests and Clippy for the importer and shared assets.
- After both checks pass, an isolated publishing job retrieves that artifact by ID. It verifies the checksum and live tag again before creating a [GitHub release](https://github.com/lugS0/six-mods/releases). This is the only job with write permission. Beta and RC releases are marked as prereleases and excluded from Latest.
- Release assets are `six-mods-win64.zip` and `SHA256SUMS.txt`. The generator, importer and tracked project data are included. No local catalog, profile, logo pack, game assets, VODKA runtime or private bundle is an input.

After publication, download the ZIP and checksum and repeat the [installation checks](installation.md). If a run fails, inspect the failed step and check for an existing release or draft before retrying. For source changes, use a new version and a new tag. Leave published tags intact.

## Launcher manifest and optional signing

[The public builder](../scripts/build_public.py) writes an unsigned `vodka-mod.json` beside the finished ZIP. Schema 1 describes Six Core, Six Vehicles with optional Real Car Logos v1.7, and Six Interiors with its required catalog. The builder records the SHA-256 of the ZIP and reads both platform builds of the catalog generator and importer from that archive to calculate their individual digests. Rebuilding the same source can produce different bytes.

The current workflow publishes only the ZIP and its checksum. To recreate a manifest for a published build, use the matching source tag and put the original `six-mods-win64.zip` and `SHA256SUMS.txt` together in a fresh folder such as `target/review`. Confirm the ZIP digest against the trusted build record. From the checkout root run

```powershell
python -I -B scripts/build_public.py --manifest-only target/review
```

This checks the archive checksum, inventory, member hashes, version and game build before writing the manifest. It works offline and never runs the packaged tools. The combined manifest requires all four native tools. Keep the original manifest for older packages with a Windows-only importer. Review the component destinations, download URLs, hashes and tool arguments before signing. A matching checksum alone does not establish the publisher's identity.

Signing is a separate maintainer step. For builds outside its exact reviewed references, the launcher requires a matching recipe and a signature from its pinned lugS0 public key. Review and dependency caching work without a signature. In the folder with the reviewed manifest, use the following command with the path to the signing key's public file. The corresponding private key must be available through the local SSH agent.

```powershell
ssh-keygen -Y sign -n six-vodka-mod-v1 -f "path/to/signing-key.pub" vodka-mod.json
```

Keep `vodka-mod.json.sig`, the unmodified `vodka-mod.json` and the exact ZIP together. Editing the JSON, including its line endings, invalidates the signature. Move the signed set to a separate folder before building again. The builder refuses to overwrite a signed set. Keep private keys out of Git and CI.

## Interior catalog compatibility

Test [catalog reuse and generation](installation.md#install-six-interiors-with-the-launcher) separately. Catalog schema 1 targets game build 1.0.2.1. The launcher selects `tools/six-catalog.exe` on Windows x64 or `tools/six-catalog` on Linux x64. Both executables include the reviewed placement corrections. Generated data stays local.

For a scanner or placement correction change, [compare the output](building.md#compare-the-native-and-reference-generators) before signing. A compatible signed build can change the release version, ZIP digest and three tool digests. Changes to destinations, inputs or commands require a launcher recipe update.

## Vehicle data compatibility

The public build runs independently of Real Car Logos. A first full import needs the [original v1.7 release](https://github.com/robin00795/gta6-real-car-logos/releases/tag/v1.7) and stock game files. The pack supplies differences against specific resources. The [offline importer](../plugins/six-vehicles/src/assets/offline.rs) reconstructs model bodies and saves some stock metadata alongside the changed files. Keep these inputs and outputs on the player's machine, out of Git, CI caches and release artifacts.

For ordinary Six Mods updates, test [reuse of an existing import](installation.md#reuse-a-vehicle-import-on-update). For a new pack version, review the upstream [credits](https://github.com/robin00795/gta6-real-car-logos/blob/v1.7/paquet/CREDITS.txt), validate the new resources and model list locally and update the ZIP and pack checksums, importer checks and private packer fixtures together. Record any required reimport in the changelog.

[Back to Six Mods](../README.md)
