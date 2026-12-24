"""Exercise the draft lifecycle using real SSH signatures and no remote operations."""
import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_public as build
import finalize_release as release
from test_build_public import ReleaseFixture, SHA


class DraftTests(ReleaseFixture):
    def setUp(self):
        super().setUp()
        self.version = "0.1.0-rc.1"
        self.out = self.base / "packages"
        self.out.mkdir()
        self.files = build.payload(self.build, self.version, SHA)
        with contextlib.redirect_stdout(io.StringIO()):
            build.assemble(self.out, self.files, self.version, SHA, "Notes")
        self.pin = build.pack.digest((self.out / build.pack.SUMS).read_bytes())
        self.draft = release.LocalDraft(self.out, self.base / "draft")

    def signer(self):
        key = self.base / "test"
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
        return {"key": key, "publisher": " ".join(key.with_suffix(".pub").read_text().split()[:2])}

    def test_signed_tag_object_requires_the_expected_key_and_embedded_name(self):
        # Use only loose Git objects in a disposable repository. Never create a tag ref.
        signer = self.signer()
        def git(*args, data=b""):
            return subprocess.check_output(["git", *args], cwd=self.base, input=data).decode().strip()

        git("init", "-q")
        tree = git("mktree")
        commit = git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                     "commit-tree", tree, "-m", "Fixture")
        tag = "v" + self.version
        message = (f"object {commit}\ntype commit\ntag {tag}\n"
                   "tagger Test <test@example.invalid> 1700000000 +0000\n\nTest\n").encode()
        signature = subprocess.check_output(
            ["ssh-keygen", "-Y", "sign", "-n", "git", "-f", signer["key"]], input=message)
        oid = git("mktag", data=message + signature)
        def resolve(*args):
            return git(*(arg.replace("refs/tags/" + tag, oid) for arg in args))

        with patch.object(build, "git", side_effect=resolve):
            with patch.object(build, "PUBLISHER", signer["publisher"]):
                self.assertEqual(build.verify_tag(tag), oid)
            with self.assertRaises(subprocess.CalledProcessError):
                build.verify_tag(tag)
        with patch.object(build, "git", return_value=(message + signature).decode().strip()):
            with self.assertRaisesRegex(ValueError, "annotated tag"):
                build.verify_tag("v9.9.9")

    def test_packages_are_independent_with_disjoint_paths(self):
        index = json.loads((self.out / build.INDEX).read_bytes())
        self.assertEqual([p["id"] for p in index["packages"]], ["core", *build.PLUGINS])
        seen = set()
        for item in index["packages"]:
            key = item["id"]
            self.assertEqual(item["requires"], [] if key == "core" else ["core"])
            path = self.out / item["file"]
            self.assertEqual(item["bytes"], path.stat().st_size)
            self.assertEqual(item["sha256"], build.pack.digest(path.read_bytes()))
            with zipfile.ZipFile(path) as z:
                self.assertFalse(seen.intersection(z.namelist()))
                seen.update(z.namelist())
                plugins = [n for n in z.namelist() if n.endswith(".asi")]
                self.assertEqual(plugins, [] if key == "core" else [f"optional/vickimod_{key}.asi"])
                for name in z.namelist():
                    if name in self.files:
                        self.assertEqual(z.read(name), self.files[name])
                self.assertEqual("mods/vickimod_core.dll" in z.namelist(), key == "core")
                for tool in [build.LINUX_TOOL, build.CATALOG_TOOL]:
                    self.assertEqual(tool in z.namelist(), key == "interiors")
                for tool in [build.LINUX_LOGOS_TOOL, build.LOGOS_TOOL]:
                    self.assertEqual(tool in z.namelist(), key == "vehicles")
        self.assertTrue(set(self.files) <= seen)

    def test_review_never_signs_and_untrusted_inputs_never_reach_signer(self):
        with patch.object(release, "sign") as sign, patch.object(release, "gh") as gh:
            release.finalize(self.draft, self.version, SHA, self.pin)
            with self.assertRaisesRegex(ValueError, "checksum pin"):
                release.finalize(self.draft, self.version, SHA, "0" * 64, write=True)
            (self.draft.folder / build.ARCHIVES["gps"]).write_bytes(b"tampered")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                release.finalize(self.draft, self.version, SHA, self.pin, write=True)
            (self.draft.folder / "extra.exe").write_bytes(b"extra")
            with self.assertRaisesRegex(ValueError, "inventory"):
                release.finalize(self.draft, self.version, SHA, self.pin, write=True)
            sign.assert_not_called()
            gh.assert_not_called()
        self.assertFalse(self.draft.finished)

    def test_selected_downloads_need_only_core_index_and_selected_plugins(self):
        signer = self.signer()
        release.finalize(self.draft, self.version, SHA, self.pin, **signer, write=True)
        selected = self.base / "downloads"
        selected.mkdir()
        for name in [build.INDEX, build.INDEX + ".sig", build.ARCHIVES["gps"], build.ARCHIVES["core"]]:
            (selected / name).write_bytes((self.draft.folder / name).read_bytes())
        release.verify_downloads(selected, self.version, ["gps"], signer["publisher"])
        with self.assertRaisesRegex(ValueError, "Wrong release"):
            release.verify_downloads(selected, "9.9.9", ["gps"], signer["publisher"])
        (selected / build.ARCHIVES["core"]).write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Wrong package"):
            release.verify_downloads(selected, self.version, ["gps"], signer["publisher"])

    def test_rehashed_foreign_plugin_is_rejected(self):
        folder = self.draft.folder
        files = build.part_files("gps", self.files)
        files["optional/vickimod_gps.asi"] += b"other"
        build.pack.write_archive(folder / build.ARCHIVES["gps"], files.items(), 1,
                                 inventory="checksums/gps.txt")
        hashes = {n: build.pack.digest((folder / n).read_bytes())
                  for n in build.UNSIGNED - {build.INDEX, build.pack.SUMS}}
        index = build.index_bytes(folder, self.version, SHA, hashes)
        hashes[build.INDEX] = build.pack.digest(index)
        (folder / build.INDEX).write_bytes(index)
        (folder / build.pack.SUMS).write_bytes(build.pack.manifest(hashes))
        with self.assertRaisesRegex(ValueError, "Component differs"):
            build.verify_assets(folder, self.version, SHA)

    def test_resume_after_interrupted_upload_and_reject_swapped_signatures(self):
        signer = self.signer()
        original = self.draft.upload
        with patch.object(self.draft, "upload", side_effect=lambda paths: original(paths[:1])):
            with self.assertRaisesRegex(ValueError, "Missing signatures"):
                release.finalize(self.draft, self.version, SHA, self.pin, **signer, write=True)
        self.assertFalse(self.draft.finished)
        with patch.object(release, "sign", wraps=release.sign) as sign:
            release.finalize(self.draft, self.version, SHA, self.pin, **signer, write=True)
            self.assertEqual(sign.call_count, 1)
        self.assertTrue(self.draft.finished)
        path = self.draft.folder / build.INDEX
        with self.assertRaises(subprocess.CalledProcessError):
            release.check_signature(path, "vicki-mod-v1", signer["publisher"])
        with self.assertRaises(subprocess.CalledProcessError):
            release.check_signature(path, "vickimod-index-v1", build.PUBLISHER)

    def test_changed_draft_stops_before_upload(self):
        initial = self.draft.inspect()
        with (patch.object(self.draft, "inspect", side_effect=[initial, {}]),
              patch.object(release, "sign"), patch.object(self.draft, "upload") as upload):
            with self.assertRaisesRegex(ValueError, "changed during review"):
                release.finalize(self.draft, self.version, SHA, self.pin, write=True)
            upload.assert_not_called()
        self.assertFalse(self.draft.finished)

    def test_simulated_github_api_binds_id_tag_channel_and_remote_bytes(self):
        tag = "v" + self.version
        signer = self.signer()
        data = {name: (self.out / name).read_bytes() for name in sorted(build.UNSIGNED)}
        notes = build.release_notes(self.version, "Notes")
        state = {"tag_name": tag, "draft": True, "prerelease": True, "body": notes,
                 "name": "VIckiMOD " + tag, "html_url": "simulated"}
        downloads = []

        def fake(*args):
            if args[:2] == ("release", "view"):
                return b'{"databaseId":123}'
            if args[:2] == ("release", "upload"):
                self.assertTrue(state["draft"])
                self.assertEqual(args[2:5], (tag, "--repo", "github.com/lugS0/VIckiMOD"))
                for path in args[5:]:
                    self.assertNotIn(path.name, data)
                    data[path.name] = path.read_bytes()
                return b""
            self.assertEqual(args[:3], ("api", "--hostname", "github.com"))
            prefix = "repos/lugS0/VIckiMOD/"
            self.assertTrue(args[3].startswith(prefix))
            endpoint = args[3][len(prefix):]
            if endpoint == "git/ref/tags/" + tag:
                return json.dumps({"object": {"sha": "2"*40, "type": "tag"}})
            if endpoint.startswith("releases/assets/"):
                self.assertEqual(args[4:], ("-H", "Accept: application/octet-stream"))
                name = list(data)[int(endpoint.split("/")[-1])]
                downloads.append(name)
                return data[name]
            self.assertEqual(endpoint, "releases/123")
            if args[4:]:
                self.assertEqual(args[4:], ("--method", "PATCH", "-F", "draft=false",
                                            "-f", "make_latest=false"))
                self.assertEqual(set(downloads), build.UNSIGNED | release.SIGNATURES)
                state["draft"] = False
            assets = [{"id": i, "name": n, "state": "uploaded", "size": len(data[n]),
                       "download_count": downloads.count(n)} for i, n in enumerate(data)]
            return json.dumps({**state, "assets": assets})

        with patch.object(release, "gh", side_effect=fake):
            draft = release.GitHubDraft(tag, "2"*40, notes)
            with self.assertRaisesRegex(ValueError, "Remote tag"):
                release.GitHubDraft(tag, "3"*40, notes).inspect()
            release.finalize(draft, self.version, SHA, self.pin, **signer, write=True)
            self.assertFalse(state["draft"])
            with self.assertRaisesRegex(ValueError, "Unexpected draft"):
                draft.inspect()
