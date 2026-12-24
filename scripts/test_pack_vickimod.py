"""Small, local-only fixtures for the public and private ZIP boundaries."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import pack_vickimod as pack


class Packaging(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def put(self, name, data):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_private_filenames_and_checksums_stay_in_friends_folder(self):
        public = self.put("vickimod-win64.zip", b"public")
        with (
            patch.object(pack, "DIST", self.root),
            patch.object(pack, "public_files", return_value={}),
            patch.object(pack, "private_files", return_value=[("sample", b"private")]),
            patch("sys.argv", ["pack_vickimod.py", "--friends"]),
        ):
            pack.main()
        self.assertEqual(public.read_bytes(), b"public")
        folder = self.root / "friends"
        for name in ("vickimod-win64.zip", "vicki-vickimod-win64.zip"):
            sha = pack.digest((folder / name).read_bytes())
            self.assertEqual((folder / (name + ".sha256")).read_text(), f"{sha}  {name}\n")

    def test_public_repack_ignores_personal_and_private_files(self):
        for name in pack.PUBLIC:
            self.put(name, b"public")
        self.put(pack.SUMS, pack.manifest({p: pack.digest(b"public") for p in pack.PUBLIC}))
        # A staged validation profile can have developer plugins in either directory.
        for folder in ("mods", "optional"):
            for plugin in ("vickimod_playground", "vickimod_permit", "vickimod_workshop"):
                name = f"{folder}/{plugin}.asi"
                self.assertNotIn(name, pack.PUBLIC)
                self.put(name, b"developer only")
        for name in ("vehicle-textures.vickimod", "vehicle-assets/catalog.json", "saves/local.json",
                     "logs/test.txt", "vehicles.json", "logos.pak", "dev_map.enabled"):
            self.put(pack.DATA + name, b"private")
        self.assertEqual(set(pack.public_files(self.root)), pack.PUBLIC)
        self.put("mods/vickimod_vehicles.asi", b"changed")
        with self.assertRaisesRegex(ValueError, "checksums"):
            pack.public_files(self.root)

    def test_repack_refuses_checksummed_validation_core(self):
        files = {p: b"player" for p in pack.PUBLIC}
        files["optional/vickimod_properties.asi"] += pack.VALIDATION_MARKER
        for name, data in files.items():
            self.put(name, data)
        self.put(pack.SUMS, pack.manifest({p: pack.digest(b) for p, b in files.items()}))
        with self.assertRaisesRegex(ValueError, "Validation build"):
            pack.public_files(self.root)
        with self.assertRaisesRegex(ValueError, "Validation build"):
            pack.write_archive(self.root / "player.zip", files.items(), 1)
        self.assertFalse((self.root / "player.zip").exists())

    def test_unsafe_or_duplicate_paths_leave_previous_zip_intact(self):
        out = self.put("friends.zip", b"prior")
        for entry in ("../x", "mods/../x", "C:/x", "/root", "a\\b", "MODS/B", pack.SUMS):
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                pack.write_archive(out, [("mods/b", b"a"), (entry, b"b")], 1)
            self.assertEqual(out.read_bytes(), b"prior")

    def test_catalog_controls_resources_and_rejects_corruption(self):
        import json
        release = self.root / "local.zip"
        with ZipFile(release, "w") as z:
            z.writestr("Vrais-Logos-Voitures-1.7/CREDITS.txt", b"credits")
            z.writestr("installer.exe", b"unused")
        model, stock, meta, resized = map(pack.digest, (b"model", b"stock", b"meta", b"resized"))
        index = json.dumps({
            "assets": [{"system": 8, "target": model}, {"system": None, "target": meta, "original": stock}],
            "resized": {"original": stock, "target": resized},
        }).encode()
        self.put("vehicle-assets/catalog.json", index)
        for data in (b"model", b"stock", b"meta"):
            self.put("vehicle-assets/" + pack.digest(data), data)
        self.put("vehicle-assets/vehicles_cars_sport.zmt", b"resized")
        self.put("vehicle-assets/stream/temp.zft", b"unused")
        self.put("vehicle-assets/" + pack.digest(b"unused"), b"unused")
        with patch.object(pack, "CREDITS", pack.digest(b"credits")), patch.object(
            pack, "V17", {"vehicle-assets/catalog.json": pack.digest(index)}
        ):
            files = dict(pack.vehicle_files(self.root, release))
            self.assertEqual(set(files.values()), {b"credits", index, b"model", b"stock", b"meta", b"resized"})
            self.put("vehicle-assets/" + model, b"wrong")
            with self.assertRaisesRegex(ValueError, model):
                dict(pack.vehicle_files(self.root, release))
            self.put("vehicle-assets/catalog.json", b"{}")
            with self.assertRaisesRegex(ValueError, "catalog.json"):
                dict(pack.vehicle_files(self.root, release))

    def test_private_instructions_preserve_build_ids(self):
        staged = (b"VIckiMOD 0.1.0\nVIckiMOD commit abc\nVIcki main commit def\n"
                  b"VIcki 0.8.1 build def-000\nInstallation\nOptional plugins\nVehicle assets\n")
        with patch.object(pack, "vehicle_files", return_value=[]):
            files = dict(pack.private_files({pack.README: staged}, None, None))
        self.assertIn(b"VIckiMOD 0.1.0\r\nVIckiMOD commit abc", files[pack.README])
        self.assertIn(b"VIcki main commit def\r\nVIcki 0.8.1 build def-000", files[pack.README])

    def test_combined_bundle_requires_the_matching_clean_runtime(self):
        runtime = self.root / pack.VICKI
        with ZipFile(runtime, "w") as z:
            z.writestr("vicki-runtime/BUILD.txt", "Build ID: right\nProfile: Lean\nMods: excluded\n")
            for exe in ("vicki.exe", "vicki-launcher.exe"):
                z.writestr("vicki-runtime/" + exe, b"VODKA-BUILD-ID:right;")
        self.put(pack.SUMS, pack.manifest({pack.VICKI: pack.digest(runtime.read_bytes())}))
        staged = {
            pack.README: b"VIckiMOD 1.0\nVIcki 1.0 build right\nInstallation\nOptional plugins\nVehicle assets\n",
            "mods/vickimod_core.dll": b"core",
        }
        with patch.object(pack, "vehicle_files", return_value=[]):
            files = dict(pack.private_files(staged, None, None, runtime))
        self.assertEqual(files["vicki-runtime/mods/vickimod_core.dll"], b"core")
        self.assertIn(b"Open vicki-launcher.exe", files[pack.README])
        with ZipFile(runtime, "a") as z:
            z.writestr("vicki-runtime/data/7952987A/saves/private", b"private")
        self.put(pack.SUMS, pack.manifest({pack.VICKI: pack.digest(runtime.read_bytes())}))
        with self.assertRaisesRegex(ValueError, "builds differ"):
            dict(pack.runtime_files(runtime, "VIcki 0.8.1 build wrong"))
        with self.assertRaisesRegex(ValueError, "Unexpected VIcki entry"):
            dict(pack.runtime_files(runtime, "VIcki 0.8.1 build right"))


if __name__ == "__main__":
    unittest.main()
