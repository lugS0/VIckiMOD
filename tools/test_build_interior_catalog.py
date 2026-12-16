#!/usr/bin/env python3
"""Synthetic unit tests for `tools/build_interior_catalog.py`."""
import json
import struct
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_interior_catalog as bic  # noqa: E402


class BuildInteriorCatalogTests(unittest.TestCase):
    def test_excludes_unplaced_mlo_and_links_multifloor_elevator(self):
        limbo = bic.LIMBO_JOAAT
        archetypes = {
            100: {
                "name": 100,
                "key_name": "bk04_sky_lobby",
                "tags": [],
                "bb_min": [-8.0, -8.0, -2.0],
                "bb_max": [8.0, 8.0, 4.0],
                "rooms": [[limbo, [-8, -8, -2], [8, 8, 4], 0]],
            },
            101: {
                "name": 101,
                "key_name": "bk04_sky_1_gfa_bespoke",
                "tags": ["penthouse"],
                "bb_min": [-12.0, -12.0, -3.0],
                "bb_max": [12.0, 12.0, 5.0],
                "rooms": [[limbo, [-12, -12, -3], [12, 12, 5], 0]],
            },
            999: {
                "name": 999,
                "key_name": "unplaced_shell",
                "tags": [],
                "bb_min": [-5.0, -5.0, -2.0],
                "bb_max": [5.0, 5.0, 2.0],
                "rooms": [[limbo, [-5, -5, -2], [5, 5, 2], 0]],
            },
        }
        placements = [
            {"archetype": 100, "position": [-18.3, -900.1, 4.0], "rotation": [0, 0, 0, 1]},
            {"archetype": 101, "position": [-18.3, -900.1, 164.9], "rotation": [0, 0, 0, 1]},
        ]
        lookup = {100: "Pegassi Lobby"}  # 101 intentionally unlisted

        cat = bic.build_catalog_from_records(archetypes, placements, lookup)
        self.assertEqual(len(cat["interiors"]), 2)

        lobby, pent = cat["interiors"]
        self.assertEqual(lobby["display_name"], "Pegassi Lobby")
        self.assertFalse(lobby["is_unlisted_mlo"])
        self.assertEqual(lobby["elevator_priority"], "synthetic_fallback")
        self.assertEqual(len(lobby["elevator_stops"]), 1)
        self.assertEqual(lobby["elevator_stops"][0]["target_placement_id"], pent["placement_id"])

        self.assertTrue(pent["is_unlisted_mlo"])
        self.assertEqual(pent["category"], "penthouse_high_rise")
        self.assertTrue(pent["has_balcony_or_roof_entry"])

    def test_cli_roundtrip_and_keypad_preservation(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            src = tmp_path / "summary.json"
            out = tmp_path / "catalog.json"
            src.write_text(
                json.dumps({
                    "archetypes": [{
                        "name": 555,
                        "key_name": "moreau_keypad_garage",
                        "tags": ["keypad"],
                        "bb_min": [-5, -5, -2],
                        "bb_max": [5, 5, 3],
                        "rooms": [[bic.LIMBO_JOAAT, [-5, -5, -2], [5, 5, 3], 0]],
                    }],
                    "placements": [{"archetype": 555, "position": [100.0, 200.0, 5.0], "rotation": [0, 0, 0, 1]}],
                    "location_lookup": {"555": "Moreau Garage"},
                }),
                encoding="utf-8",
            )
            rc = bic.main(["--summary-json", str(src), "--out", str(out)])
            self.assertEqual(rc, 0)
            parsed = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(parsed["interiors"][0]["category"], "keypad_garage")
            self.assertTrue(parsed["interiors"][0]["preserve_native_keypad"])

    def test_extract_location_names_from_synthetic_common_rpf(self):
        xml_doc = (
            b'\xef\xbb\xbf<?xml version="1.0" encoding="UTF-8"?>'
            b"<GameShape__Data__LocationNameLoopkup>"
            b"<InteriorNames>"
            b'<Item key="SS72_GUN_1_GF"><Item><Name>Phil\'s Ammu-Nation</Name><Pos x="12.5" y="-34.0" z="4.2"/></Item></Item>'
            b'<Item key="BK04_SKY_1_GFA_BESPOKE"><Item><Name></Name></Item></Item>'
            b"</InteriorNames>"
            b"</GameShape__Data__LocationNameLoopkup>"
        )
        compressed_noise = zlib.compress(b"<OtherXml />")
        compressed_loc = zlib.compress(xml_doc)
        data_start = 16
        rpf_bytes = b"9FPR" + struct.pack("<I", data_start) + (b"\x00" * 8) + compressed_noise + b"\x00\x00" + compressed_loc

        with tempfile.TemporaryDirectory() as tmp:
            common_rpf = Path(tmp) / "common.rpf"
            common_rpf.write_bytes(rpf_bytes)
            loc_lookup, key_names, entry_pts = bic.extract_location_names_from_common_rpf(common_rpf)

        h_gun = bic.joaat_ci("SS72_GUN_1_GF")
        h_sky = bic.joaat_ci("BK04_SKY_1_GFA_BESPOKE")
        self.assertEqual(loc_lookup[h_gun], "Phil's Ammu-Nation")
        self.assertEqual(key_names[h_gun], "SS72_GUN_1_GF")
        self.assertEqual(entry_pts[h_gun], [[12.5, -34.0, 4.2]])
        self.assertEqual(loc_lookup[h_sky], "Bk04 Sky 1")
        self.assertEqual(key_names[h_sky], "BK04_SKY_1_GFA_BESPOKE")

    def test_generates_schedules_furniture_anchors_all_loot_kinds_and_enriches_existing(self):
        limbo = bic.LIMBO_JOAAT
        rooms = [
            [limbo, [-6, -6, -2], [6, 6, 4], 0],
            [0x1111_0001, [-5, -5, 0], [0, 0, 3], 1],
            [0x1111_0002, [0, 0, 0], [5, 5, 3], 2],
            [0x1111_0003, [-5, 0, 0], [0, 5, 3], 3],
            [0x1111_0004, [0, -5, 0], [5, 0, 3], 4],
        ]
        archetypes = {
            201: {"name": 201, "key_name": "shorefront_bank_1", "tags": ["bank"], "bb_min": [-6, -6, -2], "bb_max": [6, 6, 4], "rooms": rooms},
            202: {"name": 202, "key_name": "vice_gang_stash", "tags": ["gang"], "bb_min": [-6, -6, -2], "bb_max": [6, 6, 4], "rooms": rooms},
            203: {"name": 203, "key_name": "ocean_house_01", "tags": ["house"], "bb_min": [-6, -6, -2], "bb_max": [6, 6, 4], "rooms": rooms},
        }
        placements = [
            {"archetype": 201, "position": [0.0, 0.0, 5.0], "rotation": [0, 0, 0, 1]},
            {"archetype": 202, "position": [50.0, 0.0, 5.0], "rotation": [0, 0, 0, 1]},
            {"archetype": 203, "position": [100.0, 0.0, 5.0], "rotation": [0, 0, 0, 1]},
        ]
        cat = bic.build_catalog_from_records(archetypes, placements, {})
        all_loot_kinds = {l["kind"] for p in cat["interiors"] for l in p["loot_spawns"]}
        self.assertEqual(all_loot_kinds, {"loose_cash", "ammo", "medical_snack", "drug_brick", "jewelry", "safe"})
        house = cat["interiors"][2]
        self.assertEqual({a["kind"] for a in house["prop_anchors"]}, {"sleep_bed", "wardrobe_mirror", "radio_toggle", "sit"})
        self.assertEqual(house["npc_schedules"][0]["role"], "resident")

        # Verify --enrich-existing upgrades an un-enriched catalog cleanly
        with tempfile.TemporaryDirectory() as tmp:
            cat_file = Path(tmp) / "cat.json"
            stripped = json.loads(json.dumps(cat))
            for entry in stripped["interiors"]:
                entry["prop_anchors"] = []
                entry["npc_schedules"] = []
            cat_file.write_text(json.dumps(stripped), encoding="utf-8")
            rc = bic.main(["--enrich-existing", str(cat_file), "--out", str(cat_file)])
            self.assertEqual(rc, 0)
            enriched = json.loads(cat_file.read_text(encoding="utf-8"))
            self.assertTrue(all(len(e["prop_anchors"]) >= 2 for e in enriched["interiors"]))
            self.assertTrue(all(len(e["npc_schedules"]) >= 1 for e in enriched["interiors"]))


if __name__ == "__main__":
    unittest.main()
