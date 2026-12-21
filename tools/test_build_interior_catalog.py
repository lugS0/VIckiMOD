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
    def test_vinyl_rotation_only_changes_the_reviewed_instance_once(self):
        profile = {
            "placement_id": 565, "archetype_hash": 0x09DE09B8,
            "display_name": "LOCATION_VICEVINYL_NAME", "category": "public_commercial",
            "transform": {
                "pos": dict(x=-392.558, y=1683.548, z=2.180),
                "rot": dict(x=0, y=0, z=0.503773, w=0.863836),
                "scale_xy": 1, "scale_z": 1,
            },
            "rooms": [dict(name_hash=42, local_aabb=dict(
                min=dict(x=-9, y=-24, z=0), max=dict(x=10, y=-4, z=7)))],
            "npc_schedules": [{}], "prop_anchors": [{}],
        }
        moved = dict(profile, transform=dict(profile["transform"], pos=dict(x=0, y=0, z=0)))
        self.assertFalse(bic.correct_placement(moved))
        profile["placement_id"] = 566
        bic.apply_venue(profile, "NM05B_MOD_1_BESPOKE", [], profile["display_name"], False)
        self.assertFalse(bic.correct_placement(dict(profile, archetype_hash=1)))
        catalog = bic.enrich_existing_catalog({"interiors": [profile]})
        self.assertAlmostEqual(profile["transform"]["rot"]["z"], -0.503773)
        self.assertGreater(profile["world_aabb"]["max"]["x"], -367)
        self.assertEqual(profile["category"], "native_business")
        self.assertFalse(profile["npc_schedules"] or profile["prop_anchors"] or profile["loot_spawns"])
        self.assertTrue(profile["rooms"])
        before = json.dumps(catalog)
        self.assertEqual(json.dumps(bic.enrich_existing_catalog(catalog)), before)

    def test_distant_single_tenant_does_not_name_another_placement(self):
        pos = dict(x=0, y=0, z=0)
        entry = dict(archetype_hash=9, transform=dict(pos=pos), world_aabb=dict(min=pos, max=pos))
        self.assertEqual(bic.match_location(entry, {9: "Bank"}, {9: [[100, 0, 0]]}, {}), "")
        self.assertEqual(entry["entry_pos"], pos)

    def test_failed_refresh_preserves_the_previous_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "catalog.json"
            bic.write_json(path, {"version": 1})
            with self.assertRaises(ValueError):
                bic.write_json(path, {"version": float("nan")})
            self.assertEqual(json.loads(path.read_text()), {"version": 1})
            self.assertEqual(list(path.parent.iterdir()), [path])

    def test_titles_and_tokens_avoid_false_positives(self):
        for key, title, expected in [
            ("NM09_GYM_1_GFA", "LOCATION_DYNAMIX_FITNESS_NAME", "native_business"),
            ("NM05B_MOD_1_BESPOKE", "LOCATION_VICEVINYL_NAME", "native_business"),
            ("DN05B_CLT_10_GFA", "LOCATION_TELEGRAPHE_NAME", "native_business"),
            ("INT_CLT_1", "LOCATION_DRIPDROPS_NAME", "illegal_shop_front"),
            ("WHATEVER", "LOCATION_FLEECABANK_NAME", "high_security_bank"),
            ("DN20_BNK_1_GF", "", "high_security_bank"),
            ("SS_WHS_1", "LOCATION_KOLT_STASH_HOUSE_NAME", "gang_compound"),
            ("SS_HSE_1", "LOCATION_DYNAMIX_FITNESS_NAME", "native_business"),
            ("INT_DEL_26", "", "unknown_unlisted"),
            ("INT_GRG_3", "LOCATION_RESIDENTIAL_HOUSE_NAME", "unknown_unlisted"),
            ("HARBOR_FOREST", "Corked Winebank", "unknown_unlisted"),
            ("", "Donovanbanks Jewelry", "public_commercial"),
        ]:
            self.assertEqual(bic.classify_venue(key, [], title)[0], expected)

    def test_shared_model_matches_titles_by_position_and_leaves_unknown_empty(self):
        xml = b"""<GameShape__Data__LocationNameLoopkup><InteriorNames><Item key="SHARED">
            <Item><Name>Gym</Name><Pos x="1" y="0" z="0"/></Item>
            <Item><Name>Bank</Name><Pos x="101" y="0" z="0"/></Item>
            <Item><Name/><Pos x="201" y="0" z="0"/></Item>
        </Item></InteriorNames></GameShape__Data__LocationNameLoopkup>"""
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "common.rpf"
            path.write_bytes(b"9FPR" + struct.pack("<I", 8) + zlib.compress(xml))
            titles = {}
            names, keys, points = bic.extract_location_names_from_common_rpf(path, titles)
            h = bic.joaat_ci("SHARED")
            cat = bic.build_catalog_from_records(
                {h: {"key_name": keys[h], "rooms": [[42, [-2, -2, -1], [2, 2, 4], 0]]}},
                [{"position": [x, 0, 0], "archetype": h} for x in (100, 0, 200)],
                names, points, titles,
            )
            bank, gym, unknown = cat["interiors"]
            self.assertEqual(bank["display_name"], "Bank")
            self.assertEqual(bank["loot_spawns"][0]["kind"], "safe")
            self.assertEqual(gym["display_name"], "Gym")
            self.assertEqual(gym["open_hour"], gym["close_hour"])
            self.assertFalse(gym["has_commercial_alarm"] or gym["loot_spawns"] or gym["npc_schedules"])
            self.assertEqual(unknown["category"], "unknown_unlisted")
            unknown.update(npc_schedules=[{}], prop_anchors=[{}], loot_spawns=[{}])
            source, out = Path(tmp) / "before.json", Path(tmp) / "after.json"
            source.write_text(json.dumps(cat), encoding="utf-8")
            bic.main(["--enrich-existing", str(source), "--refresh-locations", str(path), "--out", str(out)])
            profiles = json.loads(out.read_text(encoding="utf-8"))["interiors"]
            self.assertEqual([p["placement_id"] for p in profiles], [1, 2, 3])
            for field in ("npc_schedules", "prop_anchors", "loot_spawns"):
                self.assertFalse(profiles[2][field])
            review = json.loads(out.with_suffix(".review.json").read_text(encoding="utf-8"))
            self.assertEqual([r["placement_id"] for r in review], [3])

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
