"""Check the offline import comparison with a tiny, synthetic profile."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import check_vehicle_import as check
import pack_vickimod as pack


class ImportParity(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.release = root / "pack.zip"
        with ZipFile(self.release, "w") as archive:
            archive.writestr("Vrais-Logos-Voitures-1.9/CREDITS.txt", b"credits")
        self.output = root / "profile"
        self.assets = self.output / "vehicle-assets"
        self.assets.mkdir(parents=True)
        self.catalog = self.assets / "catalog.json"
        self.catalog.write_bytes(b"{}")
        self.textures = self.output / "vehicle-textures.vickimod"
        self.textures.write_bytes(b"test")
        hashes = {
            "vehicle-assets/catalog.json": pack.digest(b"{}"),
            "vehicle-textures.vickimod": pack.digest(b"test"),
            "real-car-logos-credits.txt": pack.digest(b"credits"),
        }
        for override in (
            patch.object(pack, "CREDITS", pack.digest(b"credits")),
            patch.object(check, "WITHOUT_NAMES", (3, 13, pack.digest(pack.manifest(hashes)))),
        ):
            override.start()
            self.addCleanup(override.stop)

    def test_inventory_checks_bytes_paths_and_names_choice(self):
        hashes = check.verify(self.output, self.release, False)
        self.assertEqual(hashes["real-car-logos-credits.txt"], pack.CREDITS)
        self.assertFalse((self.output / "real-car-logos-credits.txt").exists())
        with self.assertRaisesRegex(ValueError, "inventory"):
            check.verify(self.output, self.release, True)
        self.catalog.write_bytes(b"[]")
        with self.assertRaisesRegex(ValueError, "inventory"):
            check.verify(self.output, self.release, False)
        self.catalog.write_bytes(b"{}")
        self.textures.rename(self.output / "renamed.vickimod")
        with self.assertRaisesRegex(ValueError, "inventory"):
            check.verify(self.output, self.release, False)

    def test_rejects_unexpected_subdirectories_and_duplicate_credits(self):
        (self.assets / "stream").mkdir()
        with self.assertRaisesRegex(ValueError, "Unexpected entry"):
            check.inventory(self.output, self.release)
        (self.assets / "stream").rmdir()
        (self.output / "real-car-logos-credits.txt").write_bytes(b"credits")
        with self.assertRaisesRegex(ValueError, "Unexpected entry"):
            check.inventory(self.output, self.release)
