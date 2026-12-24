"""Offline parity gate using synthetic inputs. Requires the normal Rust toolchain."""

import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib

import compare_catalog as check


class CatalogParity(unittest.TestCase):
    def test_catalog_review_and_refresh(self):
        # A shared archetype, two floors, a broken shell and an unknown tenant.
        with tempfile.TemporaryDirectory(prefix="catalog parity ") as temp:
            root = Path(temp)
            key = "SYNTHETIC_FLOOR"
            h = 3238411975  # joaat_ci("SYNTHETIC_FLOOR")
            rooms = [[n, [-4, -3, 0], [5, 4, 3], 0] for n in (0xe69e4c84, 42, 43, 44)]
            summary = {
                "archetypes": [
                    {"name": h, "key_name": key, "rooms": rooms, "default_entity_sets": [10]},
                    {"name": 2, "key_name": "DN20_BNK_1_GF", "rooms": rooms},
                    {"name": 3, "rooms": []},
                ],
                "placements": [
                    {"archetype": arch, "position": [x, 2, z], "rotation": [0, 0, 0.6, 0.8],
                     "scale_xy": 1.25, "scale_z": 0.875}
                    for arch, x, z in [(h, 1, 0), (h, 1, 6), (2, 100, 0), (3, 1000, 0)]
                ],
            }
            source = root / "summary.json"
            source.write_text(json.dumps(summary), "utf-8")
            common = root / "common.rpf"
            xml = (f'<GameShape__Data__LocationNameLoopkup><InteriorNames><Item key="{key}">'
                   '<Item><Name value="LOCATION_DYNAMIX_FITNESS_NAME"/><Pos x="1" y="2" z="0"/></Item>'
                   '</Item></InteriorNames></GameShape__Data__LocationNameLoopkup>')
            common.write_bytes(b"9FPR" + struct.pack("<I", 8) + zlib.compress(xml.encode()))
            previous = root / "expected-0.json"
            for index, args in enumerate([
                ["--summary-json", source],
                ["--enrich-existing", previous],
                ["--enrich-existing", previous, "--refresh-locations", common],
            ]):
                with self.subTest(step=index):
                    expected = root / f"expected-{index}.json"
                    actual = root / f"actual-{index}.json"
                    subprocess.run([sys.executable, "-I", "-B", check.ROOT / "tools/build_interior_catalog.py",
                                    *args, "--out", expected], check=True)
                    subprocess.run(["cargo", "run", "--locked", "--quiet", "-p", "vickimod-catalog", "--",
                                    "generate", *args, "--out", actual], cwd=check.ROOT, check=True)
                    check.verify(expected, actual)
                    self.assertEqual(len(json.loads(actual.read_bytes())["interiors"]), 3)
                    if index == 2:
                        self.assertEqual(json.loads(actual.read_bytes())["interiors"][0]["category"],
                                         "native_business")

    def test_comparison_detects_field_order_type_and_numeric_regressions(self):
        check.compare({"x": 1, "y": 2}, {"y": 2, "x": 1})
        for candidate in [[1, 2, 0], [0, 2, 1], [False, 1, 2], [0, 1, 2.0000000000000004]]:
            with self.assertRaises(ValueError):
                check.compare({"entries": [0, 1, 2]}, {"entries": candidate})
        with self.assertRaises(ValueError):
            check.compare({"left": []}, {"right": []})
