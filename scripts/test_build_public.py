"""Offline public release and end-user setup tests. No local game or installation."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_public as release
import check_linux_tools
import check_player_install
import setup_mods as setup

SHA = "1" * 40


class ReleaseFixture(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="VIckiMOD public ")
        self.addCleanup(temp.cleanup)
        # Hosted Windows TEMP can contain a short user name (RUNNER~1).
        # Canonicalize only the fixture root, never the files being verified.
        self.base = Path(temp.name).resolve(strict=True)
        # platform.machine() can run a Windows subprocess inside a mocked importer.
        machine = patch.object(setup.platform, "machine", return_value="x86_64")
        machine.start()
        self.addCleanup(machine.stop)
        self.build = self.base / release.TARGET / "release"
        self.build.mkdir(parents=True)
        self.linux = self.base / release.LINUX / "release/vickimod-catalog"
        self.linux.parent.mkdir(parents=True)
        self.linux.write_bytes(b"\x7fELF\x02\x01\x01" + bytes(9) + b"\x03\0\x3e\0" + bytes(44))
        self.logos = self.linux.with_name("vickimod-logos")
        self.logos.write_bytes(self.linux.read_bytes() + b"importer")
        for name in release.BINARIES.values():
            data = bytearray(128)
            data[:2] = b"MZ"
            data[60] = 64
            data[64:70] = b"PE\0\0\x64\x86"
            data[88:90] = b"\x0b\x02"
            if name.endswith(".dll"):
                data[87] = 0x20
            (self.build / name).write_bytes(data)



class PublicTests(ReleaseFixture):
    def make_package(self):
        package = self.base / "package"
        for name, data in release.payload(self.build, "0.1.0", SHA).items():
            dest = package / name
            dest.parent.mkdir(exist_ok=True, parents=True)
            dest.write_bytes(data)
        return package

    def inputs(self, **changes):
        defaults = dict(out=self.base / "fresh", game_dir=None, catalog=None,
                        generate_catalog=False, vehicle_list=None, logos_zip=None, jobs=4)
        return argparse.Namespace(**(defaults | changes))

    def test_public_archive_has_only_reviewed_inputs(self):
        for name in ("personal.asi", "logos.pak", "settings.json", "vickimod_core.pdb", "vicki.exe",
                     "vickimod_playground.dll", "vickimod_permit.dll", "dev_map.enabled"):
            (self.build / name).write_bytes(b"private")
        payload = release.payload(self.build, "0.1.0", SHA)
        self.assertTrue(payload[release.pack.README].startswith(b"VIckiMOD 0.1.0 | Windows x64"))
        self.assertIn(b"Browse VIckiMOD", payload[release.pack.README])
        expected = {
            "LICENSE.txt", "README-FIRST.txt", "mods/vickimod_core.dll", "tools/setup_mods.py",
            "tools/vickimod-catalog.exe", "tools/vickimod-catalog",
            "tools/vickimod-logos.exe", "tools/vickimod-logos", "tools/vickimod_coop_server.exe", "mods/vickimod/feature-notices.txt",
            *(f"optional/vickimod_{name}.asi" for name in (
                "activities", "coop", "districts", "gps", "interiors", "properties", "robberies", "story", "vehicles")),
            *(f"mods/vickimod/{name}.example.json" for name in ("districts", "gps", "story", "vehicles")),
            *("mods/vickimod/catalog/" + path for path in (
                "coop/missions_coop.json", "overrides/flagship_venues.json",
                "properties/leonida_properties.json", "robberies/leonida_scores.json")),
        }
        self.assertEqual(set(payload), expected)
        out = self.base / release.pack.VICKIMOD
        digest = release.pack.write_archive(out, payload.items(), 1)
        self.assertEqual(digest, hashlib.sha256(out.read_bytes()).hexdigest())
        with zipfile.ZipFile(out) as z:
            self.assertCountEqual(z.namelist(), [*expected, "SHA256SUMS.txt"])
            for name in expected:
                self.assertEqual(z.read(name), payload[name])

    def test_validation_core_is_rejected_even_with_valid_pe_headers(self):
        core = self.build / "vickimod_core.dll"
        core.write_bytes(core.read_bytes() + release.pack.VALIDATION_MARKER)
        with self.assertRaisesRegex(ValueError, "Validation build"):
            release.payload(self.build, "0.1.0", SHA)

    def test_wrong_binary_missing_tool_or_local_path_stops_build(self):
        core = self.build / "vickimod_core.dll"
        with self.assertRaisesRegex(ValueError, "Windows x64"):
            core.write_bytes((self.build / "vickimod-logos.exe").read_bytes())
            release.payload(self.build, "0.1.0", SHA)
        exe = self.build / "vickimod-logos.exe"
        exe.write_bytes(exe.read_bytes() + str(release.ROOT).encode("utf-16le"))
        with self.assertRaisesRegex(ValueError, "build path"):
            release.windows_binary(exe, exe.read_bytes())
        core.unlink()
        with self.assertRaises(FileNotFoundError):
            release.payload(self.build, "0.1.0", SHA)

    def test_code_rebuilds_keep_data_keys_and_catalog_changes_are_independent(self):
        def keys(version, pin):
            tools = (release.LOGOS_TOOL, release.CATALOG_TOOL, *release.LINUX_TOOLS)
            doc = release.mod_manifest(version, pin, dict.fromkeys(tools, pin))
            return {
                feature["id"]: (doc["gameBuild"], feature["dataVersion"], feature["dataFormat"],
                                tuple(item["sha256"] for item in feature["inputs"]))
                for component in doc["components"] for feature in component.get("features", [])
            }

        current = keys("0.1.0", "a" * 64)
        self.assertEqual(current["real-car-logos"][:3], (setup.GAME, "1.9.0", 1))
        self.assertEqual(current["catalog"], (setup.GAME, "1.0.0", 1, ()))
        self.assertEqual(keys("0.2.0", "b" * 64), current)
        with patch.object(release, "CATALOG_DATA_VERSION", "1.1.0"):
            updated = keys("0.2.0", "b" * 64)
        self.assertNotEqual(updated["catalog"], current["catalog"])
        self.assertEqual(updated["real-car-logos"], current["real-car-logos"])

    def test_split_zip_hashes_follow_payload_changes_only(self):
        files = release.payload(self.build, "0.1.0", SHA)

        def hashes(version):
            out = self.base / version
            release.assemble(out, files, version, SHA, "Test notes")
            for name in (*release.ARCHIVES.values(), release.pack.VICKIMOD):
                with zipfile.ZipFile(out / name) as z:
                    for entry in z.infolist():
                        self.assertEqual(entry.date_time, (1980, 1, 1, 0, 0, 0))
            return {key: release.pack.digest((out / name).read_bytes())
                    for key, name in release.ARCHIVES.items()}

        before = hashes("0.1.0")
        original = {p.name: p.read_bytes() for p in (self.base / "0.1.0").iterdir()}
        self.assertEqual(hashes("0.1.0"), before)
        self.assertEqual(original, {p.name: p.read_bytes() for p in (self.base / "0.1.0").iterdir()})
        files.update(release.static_files("0.1.1", SHA))
        files["optional/vickimod_gps.asi"] += b"update"
        after = hashes("0.1.1")
        self.assertEqual({k for k in before if before[k] != after[k]}, {"core", "gps"})

    def test_changed_package_never_reaches_player_smoke(self):
        files = release.payload(self.build, "0.1.0", SHA)
        (release.ROOT / "target").mkdir(exist_ok=True)
        with (patch.object(release, "payload", return_value=files),
              patch.object(subprocess, "run"),
              patch.object(sys, "platform", "win32"),
              patch.object(release, "assemble"),
              patch.object(release, "read_zip", return_value=files | {"mods/vickimod_core.dll": b"other"}),
              patch.object(check_player_install, "check") as smoke):
            with self.assertRaisesRegex(ValueError, "differ from the local build"):
                release.build(self.base / "changed", "0.1.0", SHA, "notes")
            smoke.assert_not_called()

    def test_build_emits_unsigned_manifest_for_the_actual_package(self):
        version = "2.1.0-rc.2"
        files = release.payload(self.build, version, SHA)
        # All tool pins must be computed from the actual ZIP.
        files[release.CATALOG_TOOL] += b"windows"
        files[release.LINUX_TOOL] += b"linux"
        files[release.LINUX_LOGOS_TOOL] += b"native"
        files[release.LOGOS_TOOL] += b"win32"
        out = self.base / "fresh release"
        (release.ROOT / "target").mkdir(exist_ok=True)
        with (patch.object(release, "payload", return_value=files),
              patch.object(check_player_install, "check") as smoke,
              patch.object(subprocess, "run") as run):
            release.build(out, version, SHA, "Test notes")
        if sys.platform == "win32":
            smoke.assert_called_once_with(release.ROOT, files)
        else:
            smoke.assert_not_called()
        self.assertEqual(run.call_count, 2)
        for tool in ("vickimod-catalog", "vickimod-logos"):
            self.assertIn(tool, run.call_args.args[0])
        for call, target in zip(run.call_args_list, (release.TARGET, release.LINUX), strict=True):
            flags = call.kwargs["env"]["CARGO_ENCODED_RUSTFLAGS"].split("\x1f")
            self.assertEqual("-Clink-arg=/Brepro" in flags, target == release.TARGET)
            self.assertEqual(call.args[0][:2], ["cargo", "build"])
            self.assertIn(target, call.args[0])
            self.assertIn("--locked", call.args[0])
        self.assertCountEqual((p.name for p in out.iterdir()),
                              release.UNSIGNED | {release.NOTES})
        manifest = (out / "vicki-mod.json").read_bytes()
        self.assertNotIn(b"\r", manifest)
        doc = json.loads(manifest)
        self.assertEqual((doc["schema"], doc["id"], doc["version"], doc["gameBuild"]),
                         (1, "vickimod", version, setup.GAME))
        package = out / release.pack.VICKIMOD
        sha = hashlib.sha256(package.read_bytes()).hexdigest()
        self.assertEqual(doc["package"], {"file": package.name, "sha256": sha})
        hashes = {name: hashlib.sha256((out / name).read_bytes()).hexdigest()
                  for name in release.UNSIGNED - {release.pack.SUMS}}
        self.assertEqual((out / release.pack.SUMS).read_bytes(), release.pack.manifest(hashes))
        core, vehicles, interiors = doc["components"]
        self.assertEqual(core["install"], [{"from": n, "to": n} for n in sorted(setup.BASE_FILES)])
        self.assertEqual(vehicles["requires"], [core["id"]])
        self.assertEqual(vehicles["install"], [{"from": "optional/vickimod_vehicles.asi", "to": "mods/vickimod_vehicles.asi"}])
        feature, = vehicles["features"]
        logos, names = feature["inputs"]
        self.assertEqual((logos["version"], names["version"]), ("1.9", "1.9"))
        self.assertEqual((logos["bytes"], logos["sha256"]), (328522826, setup.LOGOS_SHA256))
        self.assertTrue(logos["url"].endswith("/v1.9/Vrais-Logos-Voitures-1.9.zip"))
        self.assertTrue(names["url"].endswith("/v1.9/docs/VEHICLES.md"))
        self.assertEqual(feature["inputs"][1]["requiredOutputs"], ["vehicle-assets/models.json"])
        tool, credits = feature["prepare"]
        self.assertEqual(credits["member"], "Vrais-Logos-Voitures-1.9/CREDITS.txt")
        self.assertEqual(credits["to"], "real-car-logos-credits.txt")
        self.assertEqual((interiors["id"], interiors["name"], interiors["requires"]),
                         ("interiors", "VIckiMOD Interiors", [core["id"]]))
        self.assertEqual(interiors["install"],
                         [{"from": "optional/vickimod_interiors.asi", "to": "mods/vickimod_interiors.asi"}])
        catalog, = interiors["features"]
        self.assertEqual((catalog["id"], catalog["name"], catalog.get("optional", False)),
                         ("catalog", "Interior catalog", False))
        self.assertEqual((catalog["dataVersion"], catalog["dataFormat"], catalog["estimatedOutputBytes"]),
                         ("1.0.0", 1, 10000000))
        self.assertEqual(catalog["install"], {"to": "mods/vickimod/catalog/generated/",
                                              "files": ["interiors_catalog.json"]})
        with zipfile.ZipFile(package) as z:
            self.assertNotIn("vicki-mod.json", z.namelist())
            self.assertEqual(tool["path"], "tools/vickimod-logos.exe")
            self.assertEqual(tool["linuxPath"], "tools/vickimod-logos")
            self.assertEqual(tool["linuxSha256"], hashlib.sha256(z.read(tool["linuxPath"])).hexdigest())
            self.assertEqual(tool["sha256"], hashlib.sha256(z.read(tool["path"])).hexdigest())
            self.assertEqual(catalog["inputs"], [])
            self.assertEqual(catalog["prepare"], [{
                "type": "interior-catalog", "path": "tools/vickimod-catalog.exe",
                "sha256": hashlib.sha256(z.read("tools/vickimod-catalog.exe")).hexdigest(),
                "linuxPath": "tools/vickimod-catalog",
                "linuxSha256": hashlib.sha256(z.read("tools/vickimod-catalog")).hexdigest(),
            }])

        # Recreate from release files alone, with no build, Git command or signing.
        with (patch.object(release, "release_info", return_value=(version, "")),
              patch.object(sys, "argv", ["build_public.py", "--manifest-only", str(out)]),
              patch.object(subprocess, "run") as run):
            release.main()
            run.assert_not_called()
        self.assertEqual((out / "vicki-mod.json").read_bytes(), manifest)

    def test_manifest_rejects_wrong_platform_even_with_consistent_checksums(self):
        package = self.base / release.pack.VICKIMOD
        for dest, src, message in (
            (release.LINUX_LOGOS_TOOL, release.LOGOS_TOOL, "Linux x64"),
            (release.LOGOS_TOOL, release.LINUX_LOGOS_TOOL, "Windows x64"),
        ):
            files = release.payload(self.build, "0.1.0", SHA)
            files[dest] = files[src]
            sha = release.pack.write_archive(package, files.items(), 1)
            (self.base / release.pack.SUMS).write_bytes(release.pack.manifest({package.name: sha}))
            with self.assertRaisesRegex(ValueError, message):
                release.write_mod_manifest(self.base, "0.1.0")

    def test_linux_importer_is_required_and_checked_before_execution(self):
        package = self.base / release.pack.VICKIMOD
        package.write_bytes(b"tampered")
        with patch.object(subprocess, "run") as run, self.assertRaisesRegex(ValueError, "checksum"):
            check_linux_tools.check(package, "a" * 64)
        run.assert_not_called()
        self.logos.unlink()
        with self.assertRaises(FileNotFoundError):
            release.payload(self.build, "0.1.0", SHA)

    def test_setup_selects_only_native_executables(self):
        for host, arch, suffix in (("win32", "AMD64", ".exe"), ("linux", "x86_64", "")):
            with patch.object(sys, "platform", host), patch.object(setup.platform, "machine", return_value=arch):
                for name in ("vickimod-catalog", "vickimod-logos"):
                    self.assertEqual(setup.native_tool(name), setup.ROOT / "tools" / (name + suffix))
        with patch.object(sys, "platform", "darwin"), self.assertRaisesRegex(ValueError, "x64"):
            setup.native_tool("vickimod-logos")

    def test_rejects_windows_executable_in_linux_slot(self):
        self.linux.write_bytes((self.build / "vickimod-catalog.exe").read_bytes())
        with self.assertRaisesRegex(ValueError, "Linux x64"):
            release.payload(self.build, "0.1.0", SHA)

    def test_manifest_refuses_inconsistent_files_or_an_existing_signature(self):
        version = "1.0.1"
        package = self.base / release.pack.VICKIMOD
        sums = self.base / release.pack.SUMS
        files = release.payload(self.build, version, SHA)
        sha = release.pack.write_archive(package, files.items(), 1)
        sums.write_bytes(release.pack.manifest({package.name: "0" * 64}))
        with self.assertRaisesRegex(ValueError, "ZIP checksum"):
            release.write_mod_manifest(self.base, version)
        sums.write_bytes(release.pack.manifest({package.name: sha}))
        with self.assertRaisesRegex(ValueError, "versions differ"):
            release.write_mod_manifest(self.base, "1.0.2")
        files.pop("tools/vickimod-logos.exe")
        sha = release.pack.write_archive(package, files.items(), 1)
        sums.write_bytes(release.pack.manifest({package.name: sha}))
        with self.assertRaisesRegex(ValueError, "inventory"):
            release.write_mod_manifest(self.base, version)
        self.assertFalse((self.base / "vicki-mod.json").exists())
        (self.base / "vicki-mod.json.sig").write_bytes(b"existing")
        with self.assertRaisesRegex(ValueError, "signed manifest"):
            release.build(self.base, version, SHA, "")
        self.assertEqual((self.base / "vicki-mod.json.sig").read_bytes(), b"existing")
        self.assertEqual(hashlib.sha256(package.read_bytes()).hexdigest(), sha)

    def test_tag_and_changelog_must_agree_with_main(self):
        version, notes = release.release_info()
        self.assertTrue(notes)
        for bad in ("1.0", "v1.0.0", "01.0.0", "1.0.0-rc.01", "1.0.0+draft", "1.0.0-alpha.1"):
            self.assertIsNone(release.VERSION.fullmatch(bad))
        with self.assertRaises(ValueError):
            release.check_tag("v" + version + ".old", SHA, version)
        for end in ("", "-beta.1", "-rc.2"):
            v = "1.0.0" + end
            with patch.object(release, "git", side_effect=[SHA, SHA, SHA, "", ""]) as git:
                self.assertEqual(release.check_tag("v" + v, SHA, v), SHA)
                git.assert_any_call("merge-base", "--is-ancestor", SHA, "refs/remotes/origin/main")
        for replies in ([SHA, SHA, "2" * 40], [SHA, "2" * 40], [SHA, SHA, SHA, "", " M Cargo.toml"]):
            with patch.object(release, "git", side_effect=replies), self.assertRaises(ValueError):
                release.check_tag("v" + version, SHA, version)
        with patch.object(release, "git", side_effect=[SHA, SHA, SHA, subprocess.CalledProcessError(1, "git")]):
            with self.assertRaises(subprocess.CalledProcessError):
                release.check_tag("v" + version, SHA, version)

    def test_setup_only_enables_selected_plugins_and_preserves_existing_data(self):
        package = self.make_package()
        (package / "mods/extra.asi").write_bytes(b"local")
        (package / setup.DATA / "story.json").write_bytes(b"local")
        catalog = self.base / "catalog.json"
        catalog.write_text(json.dumps({"schema_version": 1, "game_build": setup.GAME,
                                       "interiors": [{"placement_id": 1}]}))
        args = self.inputs(catalog=catalog)
        with patch.object(setup, "ROOT", package), patch.object(subprocess, "run") as run:
            setup.prepare(args)
            run.assert_not_called()
            mods = args.out / "mods"
            self.assertEqual([p.name for p in mods.glob("*.asi")], ["vickimod_interiors.asi"])
            self.assertFalse((mods / "vickimod/story.json").exists())
            self.assertEqual((mods / "vickimod" / setup.CATALOG).read_bytes(), catalog.read_bytes())
            with self.assertRaisesRegex(ValueError, "new output"):
                setup.prepare(args)
            self.assertTrue((mods / "vickimod_core.dll").is_file())
            empty = self.inputs(out=self.base / "core")
            setup.prepare(empty)
            self.assertFalse(list((empty.out / "mods").glob("*.asi")))

    def test_scan_uses_selected_worker_count_and_local_tools(self):
        package = self.make_package()
        game = self.base / "game"
        game.mkdir()
        for name in ("levels.rpf", "common.rpf"):
            (game / name).write_bytes(b"fixture")

        def scan(command, check):
            self.assertTrue(check)
            tool = "vickimod-catalog.exe" if sys.platform == "win32" else "vickimod-catalog"
            self.assertEqual(command[:-1], [package / "tools" / tool, "generate",
                                            "--game-dir", game, "--jobs", "2", "--out"])
            command[-1].write_text(json.dumps({"schema_version": 1, "game_build": setup.GAME,
                                              "interiors": [{"placement_id": 1}]}))
            command[-1].with_suffix(".review.json").write_text("[]")

        with patch.object(setup, "ROOT", package), patch.object(subprocess, "run", side_effect=scan):
            with patch.object(sys, "argv", ["setup_mods.py", "--game-dir", str(game),
                                            "--generate-catalog", "--jobs", "2",
                                            "--out", str(self.base / "fresh")]):
                setup.main()
        self.assertTrue((self.base / "fresh/mods/vickimod_interiors.asi").is_file())
        self.assertFalse(list((self.base / "fresh").rglob("*.review.json")))

    def test_vehicles_can_run_without_scanner_or_model_list(self):
        package = self.make_package()
        game = self.base / "game"
        pools = game / "data/ttdb/vehicles"
        pools.mkdir(parents=True)
        for name in ("levels.rpf", "data.rpf", "packs.rpf"):
            (game / name).write_bytes(b"stock")
        for name in ("vehicles", "vehicles_loose_0_1", "vehicles_loose_1_1"):
            (pools / f"ttdb_{name}.ttpf").write_bytes(b"stock")
        source = self.base / "logos.zip"
        with zipfile.ZipFile(source, "w") as z:
            z.writestr("Vrais-Logos-Voitures-1.9/CREDITS.txt", b"credits")

        def offline(command, check):
            self.assertTrue(check)
            tool = "vickimod-logos.exe" if sys.platform == "win32" else "vickimod-logos"
            self.assertEqual(command[:-1], [package / "tools" / tool, "--offline", source, game])
            data = command[-1]
            (data / "vehicle-assets").mkdir(parents=True)
            (data / "vehicle-textures.vickimod").write_bytes(b"textures")
            for name in ("catalog", "labels", "tables"):
                (data / "vehicle-assets" / f"{name}.json").write_bytes(b"{}")

        args = self.inputs(game_dir=game, logos_zip=source)
        with patch.object(subprocess, "run") as run, self.assertRaisesRegex(ValueError, "ZIP checksum"):
            setup.prepare(args)
        run.assert_not_called()
        self.assertFalse(args.out.exists())
        with (patch.object(setup, "ROOT", package),
              patch.object(setup, "LOGOS_SHA256", hashlib.sha256(source.read_bytes()).hexdigest()),
              patch.object(subprocess, "run", side_effect=offline)):
            setup.prepare(args)
        mods = args.out / "mods"
        self.assertEqual([p.name for p in mods.glob("*.asi")], ["vickimod_vehicles.asi"])
        self.assertEqual((mods / "vickimod/real-car-logos-credits.txt").read_bytes(), b"credits")

    def test_invalid_catalog_and_incomplete_import_leave_no_installation(self):
        bad = self.base / "bad.json"
        bad.write_text('{"schema_version":1,"game_build":"wrong","interiors":[{}]}')
        args = self.inputs(catalog=bad)
        with self.assertRaisesRegex(ValueError, "catalog"):
            setup.prepare(args)
        self.assertFalse(args.out.exists())
        with self.assertRaisesRegex(ValueError, "--logos-zip"):
            setup.prepare(self.inputs(vehicle_list=bad))
        with self.assertRaisesRegex(ValueError, "outside the game"):
            setup.prepare(self.inputs(game_dir=self.base))
        with patch.object(setup, "check_inputs"), patch.object(subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "vehicle-textures"):
                setup.prepare(self.inputs(logos_zip=self.base / "logos.zip", game_dir=self.base / "game"))
            self.assertEqual(run.call_args.args[0][1], "--offline")
            self.assertFalse(args.out.exists())

    def test_release_workflow_only_runs_for_tags_and_keeps_write_access_isolated(self):
        workflows = release.ROOT / ".github/workflows"
        self.assertEqual([p.name for p in workflows.glob("*.y*ml")], ["release.yml"])
        text = (workflows / "release.yml").read_text("utf-8")
        triggers = text.split("on:\n", 1)[1].split("\n\n", 1)[0]
        base = "v[0-9]+.[0-9]+.[0-9]+"
        patterns = [base, base + "-beta.[0-9]+", base + "-rc.[0-9]+"]
        self.assertEqual(triggers, "  push:\n    tags:\n" + "\n".join(f"      - '{p}'" for p in patterns))
        self.assertNotRegex(text, "pull_request|workflow_dispatch|--friends|pack_vickimod|--clobber|schedule:")
        for action in re.findall(r"uses: (\S+)", text):
            self.assertRegex(action, r"^actions/[a-z-]+@[0-9a-f]{40}$")
        build, draft = text.split("\n  draft:\n")
        self.assertIn("github.event.created && !github.event.deleted && !github.event.forced", build)
        self.assertNotRegex(build, "contents: write|GH_TOKEN")
        self.assertIn("persist-credentials: false", build)
        self.assertIn("scripts/build_public.py --tag", build)
        self.assertEqual(re.findall(r"(?m)^\s*(dist/.+)$", build), [
            "dist/public/vickimod-win64.zip", "dist/public/vickimod-*-win64.zip", "dist/public/vickimod-index.json", "dist/public/vicki-mod.json",
            "dist/public/SHA256SUMS.txt", "dist/public/release-notes.md"])
        linux = build.split("\n  linux:\n")[1]
        for required in ("needs: build", "contents: read", "digest-mismatch: error",
                         "needs.build.outputs.artifact", "needs.build.outputs.sha256",
                         "scripts/check_linux_tools.py", "cargo test --locked", "cargo clippy --locked"):
            self.assertIn(required, linux)
        self.assertIn("needs: [build, linux]", draft)
        self.assertIn("contents: write", draft)
        self.assertNotRegex(draft, r"actions/checkout|--draft=false|ssh-keygen|release edit|\.sig\b")
        self.assertRegex(draft, r"gh release create .* --draft --verify-tag")
        for check in ("digest-mismatch: error", "needs.build.outputs.artifact", "needs.build.outputs.sums",
                      "$remote -cne $env:TAG_ID", "--target $env:BUILD_COMMIT", "--prerelease", "--latest=false"):
            self.assertIn(check, draft)


if __name__ == "__main__":
    unittest.main()
