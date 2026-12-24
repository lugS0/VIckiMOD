#!/usr/bin/env python3
"""Offline Mod 01 Interior Catalog Generator (`levels.rpf` + `LocationNameLoopkup`).

Reads `CMloArchetypeDef`, `CMloInstanceDef`, and `CMloRoomDef` definitions (either
from a pre-extracted JSON summary or directly from `levels.rpf` via
`mandy/tools/world_interior_names.py`) and builds a
`vickimod_sdk::catalog::InteriorCatalog` JSON file:
  - Excludes unplaced MLO archetypes (e.g. the 2 unplaced `CMloArchetypeDef`s)
    and broken zero-room shells.
  - Classifies venue categories, default open/close hours, and keypad-garage flags.
  - Detects multi-floor XY-stacked placements (`xy_dist <= 22.0m`, `|dz| >= 3.5m`)
    to wire `synthetic_fallback` elevator floor-picker stops when no stairs/cab exist.
  - Assigns clean fallback HUD location banners to unlisted placed MLOs.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import re
import struct
import sys
import tempfile
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path

LIMBO_JOAAT = 0xE69E_4C84
ZLIB_HEADER_RE = re.compile(rb"\x78[\x01\x5e\x9c\xda]")
UTF8_BOM = b"\xef\xbb\xbf"


def joaat_ci(name: str) -> int:
    h = 0
    for ch in name:
        c = ord(ch.lower())
        b = c if c <= 0xFF else ord("?")
        h = (h + b) & 0xFFFFFFFF
        h = (h + (h << 10)) & 0xFFFFFFFF
        h ^= h >> 6
    h = (h + (h << 3)) & 0xFFFFFFFF
    h ^= h >> 11
    return (h + (h << 15)) & 0xFFFFFFFF


def quat_conjugate(q: list[float]) -> list[float]:
    return [-q[0], -q[1], -q[2], q[3]]


def quat_rotate_vec3(q: list[float], v: list[float]) -> list[float]:
    qx, qy, qz, qw = q
    vx, vy, vz = v
    tx = 2.0 * (qy * vz - qz * vy)
    ty = 2.0 * (qz * vx - qx * vz)
    tz = 2.0 * (qx * vy - qy * vx)
    return [
        vx + qw * tx + (qy * tz - qz * ty),
        vy + qw * ty + (qz * tx - qx * tz),
        vz + qw * tz + (qx * ty - qy * tx),
    ]


def transform_local_aabb(
    bb_min: list[float],
    bb_max: list[float],
    pos: list[float],
    rot: list[float],
    scale_xy: float,
    scale_z: float,
) -> dict:
    wrot = quat_conjugate(rot)
    xs = [bb_min[0] * scale_xy, bb_max[0] * scale_xy]
    ys = [bb_min[1] * scale_xy, bb_max[1] * scale_xy]
    zs = [bb_min[2] * scale_z, bb_max[2] * scale_z]
    wmin = [math.inf, math.inf, math.inf]
    wmax = [-math.inf, -math.inf, -math.inf]
    for x in xs:
        for y in ys:
            for z in zs:
                rx, ry, rz = quat_rotate_vec3(wrot, [x, y, z])
                px, py, pz = rx + pos[0], ry + pos[1], rz + pos[2]
                wmin[0], wmin[1], wmin[2] = min(wmin[0], px), min(wmin[1], py), min(wmin[2], pz)
                wmax[0], wmax[1], wmax[2] = max(wmax[0], px), max(wmax[1], py), max(wmax[2], pz)
    return {
        "min": {"x": wmin[0], "y": wmin[1], "z": wmin[2]},
        "max": {"x": wmax[0], "y": wmax[1], "z": wmax[2]},
    }


def _words(value: str) -> set[str]:
    return set(re.findall(r"[a-z0-9ñ]+", value.casefold()))


# Named shop/service models in the title's InteriorNames lookup. Avoid
# promoting an apartment, warehouse or hotel from words in a title alone.
BUSINESS_MODELS = {"mod", "clt", "gym", "tat", "har", "gun", "cnv", "ffd",
                   "del", "lqr", "pwn", "jwl", "gas", "bar"}


def classify_venue(key_name: str, tags: list[str], title: str = "") -> tuple[str, int, int, bool, bool]:
    """Match whole title tokens first, then model abbreviations. Never guess from substrings."""
    key = _words(" ".join([key_name, *tags]))
    name = _words(title)
    words = key | name
    if "keypad" in words or {"garage", "code"} <= words:
        return ("keypad_garage", 0, 0, True, False)
    # Unverified garage/lockup entrances can have native puzzles. Do not add a second way in.
    if key & {"grg", "lok"} or {"lakeside", "bank", "shed"} <= name:
        return ("unknown_unlisted", 0, 0, False, False)
    if ("front" in words and words & {"illegal", "backroom"}) or "dripdrops" in name:
        return ("illegal_shop_front", 10, 22, False, True)
    if (words & {"compound", "gang", "cartel", "stashhouse", "drugstorageshack",
                 "illegalcampsite", "sound4sound", "slatortowing", "kingpinbowling"}
            or "stash" in key or {"stash", "house"} <= name or {"synthetics", "lab"} <= name
            or {"polilla", "negra", "safehouse"} <= name or {"houselockup", "ptt"} <= name
            or {"janjaks", "garage"} <= name or {"june", "importexport"} <= name):
        return ("gang_compound", 0, 0, False, False)
    if words & {"bank", "fleecabank", "sinfronteranationalbank", "shorefront", "shorefronthq", "coopbanking", "vault"}:
        return ("high_security_bank", 9, 17, False, True)
    if "penthouse" in words or "sky" in key:
        return ("penthouse_high_rise", 0, 0, False, True)
    if name and (_words(key_name) & BUSINESS_MODELS
                 or name & {"vicevinyl", "gym", "fitness", "venusfitness"}
                 or {"jackson", "firearms"} <= name):
        return ("native_business", 0, 0, False, False)
    if not name and _words(key_name) & BUSINESS_MODELS:
        # A shop model without a matching tenant needs review before it can
        # safely receive staff, loot or an alarm.
        return ("unknown_unlisted", 0, 0, False, False)
    if (name & {"shop", "jewelers", "jewelry", "pawn", "pawnshop", "empeños", "empeno",
                "salon", "barber", "deli", "store", "coffee", "volcanocoffee", "minimart",
                "restaurant", "hotel", "motel", "club", "bar", "247", "firearms", "supermarket",
                "xerogastation", "rongasstation", "starletmotel", "yhotel", "aparthotel", "cafe"}
            or key & {"club", "shop", "pawn", "store", "motel", "salon"}):
        return ("public_commercial", 8, 22, False, True)
    if "bnk" in key:
        return ("high_security_bank", 9, 17, False, True)
    if words & {"warehouse", "hangar"} or "whs" in key:
        return ("industrial_warehouse", 7, 19, False, True)
    if words & {"residence", "villa", "apartment", "apartments", "condominium", "condominiums", "condos"} or key & {"hse", "house", "apt"}:
        return ("private_residence", 0, 0, False, False)
    return ("unknown_unlisted", 0, 0, False, False)


def apply_venue(entry: dict, key: str, tags: list[str], title: str, has_balcony: bool) -> None:
    cat, opened, closed, keypad, alarm = classify_venue(key, tags, title)
    words = _words(title + " " + key)
    entry.update(
        display_name=title or f"Leonida Interior #{entry['placement_id']}",
        is_unlisted_mlo=not title, category=cat, open_hour=opened, close_hour=closed,
        preserve_native_keypad=keypad, has_commercial_alarm=alarm,
        has_balcony_or_roof_entry=has_balcony or cat == "penthouse_high_rise",
        is_fence_or_pawn=cat in {"public_commercial", "native_business"} and bool(
            words & {"pawn", "pawnshop", "pawncity", "pwn", "empenos", "empeños", "empeno", "fence", "salvage"}
        ),
    )
    for room in entry["rooms"]:
        room["restricted"] = room["name_hash"] != LIMBO_JOAAT and cat in {
            "high_security_bank", "gang_compound", "private_residence", "penthouse_high_rise"
        }


def _aabb_distance(p: list[float], world_aabb: dict) -> float:
    lo = world_aabb["min"]
    hi = world_aabb["max"]
    dx = max(lo["x"] - p[0], 0.0, p[0] - hi["x"])
    dy = max(lo["y"] - p[1], 0.0, p[1] - hi["y"])
    dz = max(lo["z"] - p[2], 0.0, p[2] - hi["z"])
    return math.sqrt(dx * dx + dy * dy + dz * dz)


def _room_world_points(
    rooms: list[dict],
    pos: list[float],
    rot: list[float],
    scale_xy: float,
    scale_z: float,
    z_offset: float = 0.85,
) -> list[list[float]]:
    """Returns world-space points inside non-limbo rooms (falling back to placement pos)."""
    non_limbo = [r for r in rooms if r.get("name_hash") != LIMBO_JOAAT]
    centers: list[list[float]] = []
    wrot = quat_conjugate(rot)
    for r in non_limbo[:4]:
        lmin = r["local_aabb"]["min"]
        lmax = r["local_aabb"]["max"]
        lx = 0.5 * (lmin["x"] + lmax["x"]) * scale_xy
        ly = 0.5 * (lmin["y"] + lmax["y"]) * scale_xy
        lz = (lmin["z"] + z_offset) * scale_z
        rx, ry, rz = quat_rotate_vec3(wrot, [lx, ly, lz])
        centers.append([pos[0] + rx, pos[1] + ry, pos[2] + rz])
    if not centers:
        centers = [[pos[0], pos[1], pos[2] + 0.5]]
    return centers


def _auto_loot_spawns(
    category: str,
    rooms: list[dict],
    pos: list[float],
    rot: list[float],
    scale_xy: float,
    scale_z: float,
) -> list[dict]:
    """Generates 1..=4 room-accurate loot spawns across all 6 LootKinds."""
    centers = _room_world_points(rooms, pos, rot, scale_xy, scale_z, z_offset=0.85)

    if category == "high_security_bank":
        kinds = [("safe", 45000), ("jewelry", 12000), ("loose_cash", 6500), ("ammo", 2500)]
    elif category in ("gang_compound", "illegal_shop_front"):
        kinds = [("drug_brick", 8500), ("safe", 18000), ("ammo", 2200), ("medical_snack", 900)]
    elif category == "penthouse_high_rise":
        kinds = [("jewelry", 14000), ("safe", 25000), ("loose_cash", 4500), ("medical_snack", 1200)]
    elif category == "public_commercial":
        kinds = [("loose_cash", 1800), ("safe", 7500), ("medical_snack", 600)]
    elif category == "private_residence":
        kinds = [("jewelry", 3500), ("loose_cash", 1400), ("medical_snack", 500), ("safe", 6000)]
    else:
        kinds = [("loose_cash", 1500), ("ammo", 1200), ("jewelry", 2500), ("medical_snack", 500)]

    out = []
    for idx, center in enumerate(centers[:4]):
        kind, val = kinds[idx % len(kinds)]
        out.append({
            "slot_index": idx,
            "kind": kind,
            "prop_hash": 0,
            "pos": {"x": center[0], "y": center[1], "z": center[2]},
            "base_value": val,
        })
    return out


def _quat_yaw_deg(rot: list[float]) -> float:
    wrot = quat_conjugate(rot)
    x, y, z, w = wrot
    siny_cosp = 2.0 * (w * z + x * y)
    cosy_cosp = 1.0 - 2.0 * (y * y + z * z)
    return math.degrees(math.atan2(siny_cosp, cosy_cosp)) % 360.0


def _auto_prop_anchors(
    category: str,
    rooms: list[dict],
    pos: list[float],
    rot: list[float],
    scale_xy: float,
    scale_z: float,
) -> list[dict]:
    """Generates diegetic furniture interaction anchors (`Sit`, `SleepBed`, `WardrobeMirror`, `RadioToggle`)."""
    non_limbo_count = sum(1 for r in rooms if r.get("name_hash") != LIMBO_JOAAT)
    centers = _room_world_points(rooms, pos, rot, scale_xy, scale_z, z_offset=0.6)
    heading = _quat_yaw_deg(rot)

    if category in ("private_residence", "penthouse_high_rise"):
        kinds = ["sleep_bed", "wardrobe_mirror", "radio_toggle", "sit"]
        cap = min(4, max(2, non_limbo_count))
    elif category == "public_commercial":
        kinds = ["sit", "radio_toggle", "wardrobe_mirror"]
        cap = min(3, max(2, non_limbo_count))
    else:
        kinds = ["sit", "radio_toggle"]
        cap = 2

    out = []
    for idx in range(cap):
        base_pt = centers[idx % len(centers)]
        ox = 1.2 if (idx % 2 == 0) else -1.2
        oy = 0.8 if (idx < 2) else -0.8
        out.append({
            "kind": kinds[idx % len(kinds)],
            "prop_hash": 0,
            "pos": {"x": base_pt[0] + ox, "y": base_pt[1] + oy, "z": base_pt[2]},
            "heading_deg": heading,
        })
    return out


def _auto_npc_schedules(
    category: str,
    open_hour: int,
    close_hour: int,
    rooms: list[dict],
    pos: list[float],
    rot: list[float],
    scale_xy: float,
    scale_z: float,
) -> list[dict]:
    """Generates day/night ambient NPC schedule shifts matching venue category & open hours."""
    if category == "keypad_garage":
        return []
    centers = _room_world_points(rooms, pos, rot, scale_xy, scale_z, z_offset=0.9)

    if category == "high_security_bank":
        shifts = [("clerk", 9, 17), ("armed_guard", 9, 17), ("armed_guard", 17, 9)]
    elif category in ("gang_compound", "illegal_shop_front"):
        shifts = [("gang_member", 0, 0), ("armed_guard", 0, 0)]
    elif category == "public_commercial" and open_hour == close_hour:
        shifts = [("clerk", 0, 0), ("patron", 0, 0)]
    elif category == "public_commercial":
        shifts = [
            ("clerk", open_hour, close_hour),
            ("patron", open_hour, close_hour),
            ("janitor", close_hour, (close_hour + 2) % 24),
        ]
    elif category in ("private_residence", "penthouse_high_rise"):
        shifts = [("resident", 19, 8)]
    elif category == "industrial_warehouse":
        shifts = [("clerk", 7, 19), ("armed_guard", 19, 7)]
    else:
        shifts = [("janitor", 10, 18)]

    out = []
    for idx, (role, sh, eh) in enumerate(shifts):
        pt = centers[idx % len(centers)]
        out.append({
            "role": role,
            "ped_model_hash": 0,
            "start_hour": int(sh),
            "end_hour": int(eh),
            "spawn_pos": {"x": pt[0], "y": pt[1], "z": pt[2]},
            "scenario_hash": 0,
        })
    return out


# World-to-local rotation corrections verified for individual instances.
# Match the source transform, independent of catalog ordering and title.
CORRECTIONS = json.loads(
    (Path(__file__).resolve().parents[1] / "catalog" / "placement_corrections.json").read_text(encoding="utf-8")
)


def correct_placement(entry: dict) -> bool:
    for fix in CORRECTIONS:
        if entry.get("archetype_hash") != fix["archetype_hash"]:
            continue
        tr = entry["transform"]
        pos = [tr["pos"][axis] for axis in "xyz"]
        raw = [tr["rot"][axis] for axis in "xyzw"]
        if math.dist(pos, fix["position"]) <= 0.01 and math.dist(raw, fix["source_rotation"]) <= 1e-5:
            break
    else:
        return False
    rooms = [r["local_aabb"] for r in entry["rooms"] if r["name_hash"] not in (0, LIMBO_JOAAT)]
    if not rooms:
        return False
    rot = quat_conjugate(raw)
    tr["rot"] = dict(zip("xyzw", rot))
    # The grid must also cover the newly rotated ends of the two long rooms.
    lo = [min(b["min"][axis] for b in rooms) for axis in "xyz"]
    hi = [max(b["max"][axis] for b in rooms) for axis in "xyz"]
    entry["world_aabb"] = transform_local_aabb(lo, hi, pos, rot, tr["scale_xy"], tr["scale_z"])
    return True


def enrich_existing_catalog(catalog: dict, *, regenerate: bool = False) -> dict:
    """Populates `loot_spawns`, `prop_anchors`, and `npc_schedules` for an existing catalog JSON."""
    for entry in catalog["interiors"]:
        correct_placement(entry)
        if entry.get("category") == "native_business":
            entry.update(loot_spawns=[], prop_anchors=[], npc_schedules=[], has_commercial_alarm=False)
    native = {p["placement_id"] for p in catalog["interiors"]
              if p.get("category", "unknown_unlisted") in {"unknown_unlisted", "keypad_garage"}
              or p.get("preserve_native_keypad")}
    for entry in catalog["interiors"]:
        entry["elevator_stops"] = [s for s in entry.get("elevator_stops", [])
                                   if s["target_placement_id"] not in native and entry["placement_id"] not in native]
        if not entry["elevator_stops"] and entry.get("elevator_priority") == "synthetic_fallback":
            entry["elevator_priority"] = "physical_stairs_or_balcony"
        if entry["placement_id"] in native:
            entry.update(loot_spawns=[], prop_anchors=[], npc_schedules=[], entity_sets=[],
                         has_commercial_alarm=False, has_balcony_or_roof_entry=False, is_fence_or_pawn=False)
            continue
        if entry.get("category") == "native_business":
            continue
        tr = entry.get("transform") or {}
        p_obj = tr.get("pos") or {}
        r_obj = tr.get("rot") or {}
        pos = [float(p_obj.get("x", 0.0)), float(p_obj.get("y", 0.0)), float(p_obj.get("z", 0.0))]
        rot = [
            float(r_obj.get("x", 0.0)),
            float(r_obj.get("y", 0.0)),
            float(r_obj.get("z", 0.0)),
            float(r_obj.get("w", 1.0)),
        ]
        scale_xy = float(tr.get("scale_xy", 1.0))
        scale_z = float(tr.get("scale_z", 1.0))
        rooms = entry.get("rooms") or []
        cat = entry.get("category", "unknown_unlisted")
        open_h = int(entry.get("open_hour", 8))
        close_h = int(entry.get("close_hour", 20))

        entry["loot_spawns"] = _auto_loot_spawns(cat, rooms, pos, rot, scale_xy, scale_z)
        if regenerate or not entry.get("prop_anchors"):
            entry["prop_anchors"] = _auto_prop_anchors(cat, rooms, pos, rot, scale_xy, scale_z)
        if regenerate or not entry.get("npc_schedules"):
            entry["npc_schedules"] = _auto_npc_schedules(
                cat, open_h, close_h, rooms, pos, rot, scale_xy, scale_z
            )
        if cat == "public_commercial" and open_h == close_h and not entry.get("has_commercial_alarm"):
            # Always-open gyms should not be burglary targets.
            entry["loot_spawns"] = []
            entry["prop_anchors"] = []
    return catalog


def match_location(entry, names, points, titles_by_point):
    """Resolve name and position as a pair. Reused models can have many unrelated tenants."""
    h = entry["archetype_hash"]
    origin = [entry["transform"]["pos"][axis] for axis in "xyz"]
    candidates = (points or {}).get(h, [])
    title = names.get(h, "").strip()
    entry["entry_pos"] = entry["transform"]["pos"].copy()
    if candidates:
        box = entry["world_aabb"]
        point = min(candidates, key=lambda pt: (_aabb_distance(pt, box), math.dist(pt, origin)))
        if _aabb_distance(point, box) <= 45.0:
            entry["entry_pos"] = dict(zip("xyz", point))
            title = (titles_by_point or {}).get((h, *point), title)
        else:
            title = ""
    title = title.strip()
    return "" if title.upper() == "INVALID" else title


def refresh_locations(catalog: dict, common_rpf: Path) -> dict:
    """Regenerate profiles without rescanning geometry or renumbering save records."""
    titles = {}
    names, keys, points = extract_location_names_from_common_rpf(common_rpf, titles)
    for entry in catalog["interiors"]:
        correct_placement(entry)
        title = match_location(entry, names, points, titles)
        apply_venue(entry, keys.get(entry["archetype_hash"], ""), [], title,
                    entry.get("has_balcony_or_roof_entry", False))
    return enrich_existing_catalog(catalog, regenerate=True)


def build_catalog_from_records(
    archetypes: dict[int, dict],
    placements: list[dict],
    location_lookup: dict[int, str],
    entry_points_by_hash: dict[int, list[list[float]]] | None = None,
    titles_by_point: dict | None = None,
) -> dict:
    """Builds a `vickimod_sdk::catalog::InteriorCatalog` dictionary from parsed records."""
    interiors = []
    next_pid = 1

    for pl in placements:
        arch_hash = int(pl["archetype"])
        arch = archetypes.get(arch_hash)
        if not arch:
            continue
        rooms = arch.get("rooms") or []
        if len(rooms) == 0:
            # Broken/empty shell without even a limbo room: skip.
            continue

        pos = pl.get("position") or [0.0, 0.0, 0.0]
        rot = pl.get("rotation") or [0.0, 0.0, 0.0, 1.0]
        scale_xy = float(pl.get("scale_xy", 1.0))
        scale_z = float(pl.get("scale_z", 1.0))
        bb_min = arch.get("bb_min") or [-5.0, -5.0, -3.0]
        bb_max = arch.get("bb_max") or [5.0, 5.0, 3.0]

        key_name = arch.get("key_name", "")
        tags = arch.get("tags", [])
        room_profiles = []
        for r in rooms:
            r_name = int(r[0]) if isinstance(r, list) else int(r.get("name", 0))
            r_min = r[1] if isinstance(r, list) else r.get("bb_min", [-2.0, -2.0, -2.0])
            r_max = r[2] if isinstance(r, list) else r.get("bb_max", [2.0, 2.0, 2.0])
            r_key = int(r[3] or 0) if isinstance(r, list) else int(r.get("room_key", 0))
            room_profiles.append({
                "name_hash": r_name,
                "room_key_hash": r_key,
                "local_aabb": {
                    "min": {"x": float(r_min[0]), "y": float(r_min[1]), "z": float(r_min[2])},
                    "max": {"x": float(r_max[0]), "y": float(r_max[1]), "z": float(r_max[2])},
                },
                "restricted": False,
            })

        world_aabb = transform_local_aabb(bb_min, bb_max, pos, rot, scale_xy, scale_z)
        elev_prio = "native_moving_cab" if arch.get("has_native_elevator") else "physical_stairs_or_balcony"

        interiors.append({
            "placement_id": next_pid,
            "archetype_hash": arch_hash,
            "transform": {
                "pos": {"x": float(pos[0]), "y": float(pos[1]), "z": float(pos[2])},
                "rot": {"x": float(rot[0]), "y": float(rot[1]), "z": float(rot[2]), "w": float(rot[3])},
                "scale_xy": scale_xy,
                "scale_z": scale_z,
            },
            "world_aabb": world_aabb,
            "elevator_priority": elev_prio,
            "elevator_stops": [],
            "entity_sets": [int(x) for x in arch.get("default_entity_sets", [])],
            "conflicting_entity_sets": [int(x) for x in arch.get("conflicting_entity_sets", [])],
            "rooms": room_profiles,
        })
        entry = interiors[-1]
        correct_placement(entry)
        title = match_location(entry, location_lookup, entry_points_by_hash, titles_by_point)
        apply_venue(entry, key_name, tags, title, bool(arch.get("has_balcony")))
        next_pid += 1

    # Detect multi-floor XY-stacked placements without native cabs/stairs -> wire synthetic_fallback.
    for i, a in enumerate(interiors):
        if a["elevator_priority"] != "physical_stairs_or_balcony":
            continue
        ax, ay, az = a["transform"]["pos"]["x"], a["transform"]["pos"]["y"], a["transform"]["pos"]["z"]
        stops = []
        for j, b in enumerate(interiors):
            if i == j:
                continue
            bx, by, bz = b["transform"]["pos"]["x"], b["transform"]["pos"]["y"], b["transform"]["pos"]["z"]
            xy_dist = math.hypot(ax - bx, ay - by)
            if xy_dist <= 22.0 and abs(az - bz) >= 3.5:
                stops.append({
                    "floor_label": f"Floor (z={bz:.0f}m)" if bz > az else f"Lower (z={bz:.0f}m)",
                    "target_placement_id": b["placement_id"],
                    "arrival_pos": b["transform"]["pos"],
                })
        if stops:
            a["elevator_priority"] = "synthetic_fallback"
            a["elevator_stops"] = sorted(stops, key=lambda s: s["arrival_pos"]["z"])

    return enrich_existing_catalog({
        "schema_version": 1,
        "game_build": "1.0.2.1",
        "interiors": interiors,
    })


def _humanize_interior_key(key: str) -> str:
    """Produces a readable fallback name for listed `InteriorNames` keys with empty `<Name>`."""
    cleaned = key.replace("_GFA_BESPOKE", "").replace("_BESPOKE", "").replace("_GFA", "").replace("_GF", "")
    parts = [p for p in cleaned.split("_") if p]
    return " ".join(p.capitalize() for p in parts) if parts else key


def extract_location_names_from_common_rpf(
    common_rpf_path: Path,
    titles_by_point: dict | None = None,
) -> tuple[dict[int, str], dict[int, str], dict[int, list[list[float]]]]:
    """Extracts `(location_lookup, key_names, entry_points_by_hash)` from `common.rpf`."""
    buf = common_rpf_path.read_bytes()
    if len(buf) < 8 or buf[:4] != b"9FPR":
        raise ValueError(f"{common_rpf_path} is not a valid RPF9 (9FPR) archive")
    data_start = struct.unpack_from("<I", buf, 4)[0]

    chunks: list[bytes] = []
    collecting = False
    pos = data_start
    while pos < len(buf):
        m = ZLIB_HEADER_RE.search(buf, pos)
        if not m:
            break
        start = m.start()
        dec = zlib.decompressobj()
        try:
            end_slice = min(len(buf), start + 8 * 1024 * 1024)
            inflated = dec.decompress(memoryview(buf)[start:end_slice])
            if dec.eof:
                consumed = end_slice - start - len(dec.unused_data)
                pos = start + max(1, consumed)
                if not collecting and b"<GameShape__Data__LocationNameLoopkup" in inflated:
                    collecting = True
                    chunks.append(inflated)
                    if b"</GameShape__Data__LocationNameLoopkup>" in inflated:
                        break
                elif collecting:
                    chunks.append(inflated)
                    if b"</GameShape__Data__LocationNameLoopkup>" in inflated:
                        break
                continue
        except zlib.error:
            pass
        pos = start + 2

    if not chunks:
        raise ValueError(f"GameShape__Data__LocationNameLoopkup XML not found in {common_rpf_path}")

    xml_bytes = b"".join(chunks)
    if xml_bytes.startswith(UTF8_BOM):
        xml_bytes = xml_bytes[len(UTF8_BOM) :]
    end_tag = b"</GameShape__Data__LocationNameLoopkup>"
    end_idx = xml_bytes.find(end_tag)
    if end_idx != -1:
        xml_bytes = xml_bytes[: end_idx + len(end_tag)]
    root = ET.fromstring(xml_bytes)

    location_lookup: dict[int, str] = {}
    key_names: dict[int, str] = {}
    entry_points_by_hash: dict[int, list[list[float]]] = {}
    interior_names = root.find("InteriorNames")
    if interior_names is None:
        return location_lookup, key_names, entry_points_by_hash

    for entry in interior_names.findall("Item"):
        key = entry.attrib.get("key", "").strip()
        if not key:
            continue
        h = joaat_ci(key)
        key_names[h] = key

        display_name = ""
        pts: list[list[float]] = []
        for sub in entry.findall("Item"):
            name_el = sub.find("Name")
            cand = ""
            if name_el is not None:
                cand = (name_el.attrib.get("value") or name_el.text or "").strip()
                if cand and not display_name:
                    display_name = cand
            pos_el = sub.find("Pos")
            if pos_el is not None:
                try:
                    pts.append([
                        float(pos_el.attrib["x"]),
                        float(pos_el.attrib["y"]),
                        float(pos_el.attrib["z"]),
                    ])
                    if titles_by_point is not None:
                        titles_by_point[(h, *pts[-1])] = cand
                except (KeyError, ValueError):
                    pass
        if not display_name:
            display_name = _humanize_interior_key(key)
        location_lookup[h] = display_name
        if pts:
            entry_points_by_hash[h] = pts

    return location_lookup, key_names, entry_points_by_hash


def _extract_entity_set_hashes(b: bytes, structs: dict, blocks: list, base: int, members: dict) -> list[int]:
    """Reads `CMloArchetypeDef.entitySets` (`0x45bcb930`) -> `CMloEntitySet.name` (`0xe6e17f14`)."""
    import world_index as WI  # type: ignore

    es_array_hash = 0x45BCB930
    es_struct_hash = 0xD6A799F9
    es_name_hash = 0xE6E17F14
    mm = members.get(es_array_hash)
    if mm is None or es_struct_hash not in structs or base + mm[0] + 10 > len(b):
        return []
    ref, count = struct.unpack_from("<QH", b, base + mm[0])
    index, start = WI.split_pointer(ref)
    if not count or not (1 <= index <= len(blocks)):
        return []
    bh, bsize, boff = blocks[index - 1]
    if bh != es_struct_hash or boff is None or start >= bsize:
        return []
    ssize, smembers = structs[es_struct_hash]
    nm = smembers.get(es_name_hash)
    if ssize == 0 or nm is None:
        return []
    out: list[int] = []
    first = boff + start
    for off in range(first, first + ssize * count, ssize):
        if off + ssize > len(b):
            break
        val = WI._value(b, off, nm)
        if isinstance(val, int) and val != 0:
            out.append(val)
    return out


def extract_mlos_from_levels_rpf(
    levels_rpf_path: Path,
    mandy_tools_dir: Path,
    key_names: dict[int, str],
    start: int | None,
    limit: int | None,
    jobs: int,
) -> tuple[dict[int, dict], list[dict]]:
    """Scans `levels.rpf` via `world_interior_names.scan()` (plus entitySets) and returns `(archetypes, placements)`."""
    tools_str = str(mandy_tools_dir)
    if tools_str not in sys.path:
        sys.path.insert(0, tools_str)
    import world_archetypes as WA  # type: ignore
    import world_interior_names as WIN  # type: ignore
    import world_index as WI  # type: ignore

    # Scan MLO archetypes & placements using WIN.scan, and also capture entitySets from resources containing MLOs.
    found = WIN.scan(str(levels_rpf_path), start=start, limit=limit, jobs=jobs)
    entity_sets_by_arch: dict[int, list[int]] = {}
    if start is not None or limit is not None:
        for _row, data in WA.iter_resources(str(levels_rpf_path), start, limit):
            if WI.parse_resource(data) is None:
                continue
            structs, blocks = WA.schema(data)
            if WIN.MLO not in structs:
                continue
            ssize, members = structs[WIN.MLO]
            for bh, bsize, boff in blocks:
                if bh != WIN.MLO or boff is None or not ssize or bsize % ssize:
                    continue
                for off in range(boff, boff + bsize, ssize):
                    arch_name = WI._value(data, off, members.get(WIN.NAME))
                    if isinstance(arch_name, int) and arch_name not in entity_sets_by_arch:
                        sets = _extract_entity_set_hashes(data, structs, blocks, off, members)
                        if sets:
                            entity_sets_by_arch[arch_name] = sets

    archetypes: dict[int, dict] = {}
    placements: list[dict] = []
    for parsed_interiors, parsed_placements in found.values():
        for d in parsed_interiors:
            name_val = d.get("name")
            if name_val is None:
                continue
            arch_hash = int(name_val)
            if arch_hash not in archetypes:
                archetypes[arch_hash] = {
                    "name": arch_hash,
                    "key_name": key_names.get(arch_hash, ""),
                    "tags": [],
                    "bb_min": d.get("bb_min"),
                    "bb_max": d.get("bb_max"),
                    "rooms": d.get("rooms") or [],
                    "default_entity_sets": entity_sets_by_arch.get(arch_hash, []),
                }
        for p in parsed_placements:
            if p.get("archetype") is not None and p.get("position") is not None:
                placements.append(p)
    return archetypes, placements


def _int_auto(text: str) -> int:
    return int(text, 0)


def write_json(path: Path, payload: object) -> None:
    """Publish only complete files, including during an in-place refresh."""
    output = tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode="w", encoding="utf-8")
    tmp = Path(output.name)
    try:
        with output as f:
            json.dump(payload, f, indent=2, allow_nan=False)
        tmp.replace(path)
    finally:
        tmp.unlink(missing_ok=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Build Mod 01 interior catalog JSON.")
    src_group = parser.add_mutually_exclusive_group(required=True)
    src_group.add_argument("--summary-json", help="Input summary JSON (archetypes, placements, names).")
    src_group.add_argument("--game-dir", help="Local game directory containing common.rpf and levels.rpf.")
    src_group.add_argument("--enrich-existing", help="Existing interiors_catalog.json to enrich in-place.")
    parser.add_argument(
        "--mandy-tools-dir",
        default=os.environ.get("MANDY_TOOLS_DIR")
        or str(Path(__file__).resolve().parents[2] / "references" / "mandy" / "tools"),
        help="Path to mandy/tools containing world_interior_names.py.",
    )
    parser.add_argument("--start", type=_int_auto, default=None, help="Start byte offset in levels.rpf (dec or 0x hex).")
    parser.add_argument("--limit", type=_int_auto, default=None, help="Byte window length in levels.rpf (dec or 0x hex).")
    parser.add_argument("--jobs", type=int, default=max(1, os.cpu_count() or 1), help="Parallel scan workers.")
    parser.add_argument("--refresh-locations", type=Path, help="With --enrich-existing, rebuild profiles using common.rpf and keep placement IDs.")
    parser.add_argument("--out", required=True, help="Output catalog JSON path.")
    args = parser.parse_args(argv)

    entry_points_by_hash: dict[int, list[list[float]]] | None = None
    if args.refresh_locations and not args.enrich_existing:
        parser.error("--refresh-locations requires --enrich-existing")
    if args.enrich_existing:
        with open(args.enrich_existing, "r", encoding="utf-8") as f:
            existing = json.load(f)
        catalog = refresh_locations(existing, args.refresh_locations) if args.refresh_locations else enrich_existing_catalog(existing)
    elif args.summary_json:
        with open(args.summary_json, "r", encoding="utf-8") as f:
            src = json.load(f)
        archetypes = {int(a["name"]): a for a in src.get("archetypes", [])}
        placements = src.get("placements", [])
        loc_lookup = {int(k): v for k, v in src.get("location_lookup", {}).items()}
        catalog = build_catalog_from_records(archetypes, placements, loc_lookup, entry_points_by_hash)
    else:
        game_dir = Path(args.game_dir)
        common_rpf = game_dir / "common.rpf"
        levels_rpf = game_dir / "levels.rpf"
        if not common_rpf.is_file() or not levels_rpf.is_file():
            raise FileNotFoundError(f"Expected common.rpf and levels.rpf inside {game_dir}")
        titles = {}
        loc_lookup, key_names, entry_points_by_hash = extract_location_names_from_common_rpf(common_rpf, titles)
        archetypes, placements = extract_mlos_from_levels_rpf(
            levels_rpf,
            Path(args.mandy_tools_dir),
            key_names,
            args.start,
            args.limit,
            args.jobs,
        )
        catalog = build_catalog_from_records(archetypes, placements, loc_lookup, entry_points_by_hash, titles)

    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    write_json(out_path, catalog)
    review = [
        {**{k: p[k] for k in ("placement_id", "archetype_hash", "display_name")}, "pos": p["transform"]["pos"]}
        for p in catalog["interiors"] if p["category"] == "unknown_unlisted"
    ]
    review_path = out_path.with_suffix(".review.json")
    write_json(review_path, review)
    print(f"{len(review)} unclassified placements for review in {review_path}")
    print(f"wrote {len(catalog['interiors'])} placed interiors to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
