"""Prepare a fresh mods folder from an extracted VIckiMOD release."""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]
GAME = "1.0.2.1"
# Original Vrais-Logos-Voitures-1.7.zip from the upstream v1.7 release.
LOGOS_SHA256 = "d86df184e6d18bbd22597e15004a0dc45fa37bb9a78a99ba6da1ff7c11080402"
CATALOG = "catalog/generated/interiors_catalog.json"
DATA = "mods/vickimod/"
BASE_FILES = (
    "mods/vickimod_core.dll",
    DATA + "feature-notices.txt",
    *(DATA + f"{name}.example.json" for name in ("districts", "gps", "story", "vehicles")),
    *(DATA + "catalog/" + path for path in (
        "coop/missions_coop.json", "overrides/flagship_venues.json",
        "properties/leonida_properties.json", "robberies/leonida_scores.json",
    )),
)


def require_file(path):
    if not path.is_file() or not path.stat().st_size:
        raise ValueError(f"Missing or empty file: {path}")
    return path


def native_tool(name):
    if sys.platform not in ("win32", "linux") or platform.machine().lower() not in ("amd64", "x86_64"):
        raise ValueError("Setup tools require Windows x64 or Linux x64")
    return ROOT / "tools" / (name + ".exe" if sys.platform == "win32" else name)


def check_inputs(args):
    if args.out.exists() or args.out.is_symlink():
        raise ValueError("Choose a new output directory. Existing installations are never replaced.")
    if not 1 <= args.jobs <= 64:
        raise ValueError("--jobs must be between 1 and 64")
    if args.vehicle_list and not args.logos_zip:
        raise ValueError("--vehicle-list requires --logos-zip")
    if args.game_dir and args.out.resolve().is_relative_to(args.game_dir.resolve()):
        raise ValueError("Choose an output directory outside the game directory")
    if args.generate_catalog or args.logos_zip:
        if not args.game_dir:
            raise ValueError("Pass --game-dir with the directory containing the game archives")
        require_file(args.game_dir / "levels.rpf")
    if args.generate_catalog:
        require_file(args.game_dir / "common.rpf")
        require_file(native_tool("vickimod-catalog"))
    if args.catalog:
        require_file(args.catalog)
    if args.logos_zip:
        require_file(args.logos_zip)
        if args.logos_zip.suffix.lower() != ".zip":
            raise ValueError("Supply the original v1.7 ZIP")
        with args.logos_zip.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != LOGOS_SHA256:
                raise ValueError("Unexpected ZIP checksum. Use the original Real Car Logos v1.7 release ZIP.")
        require_file(native_tool("vickimod-logos"))
        if args.vehicle_list:
            require_file(args.vehicle_list)
        for name in ("data.rpf", "packs.rpf"):
            require_file(args.game_dir / name)
        for name in ("vehicles", "vehicles_loose_0_1", "vehicles_loose_1_1"):
            require_file(args.game_dir / "data/ttdb/vehicles" / f"ttdb_{name}.ttpf")


def interiors(args, data, staging):
    dest = data / CATALOG
    dest.parent.mkdir(parents=True)
    if args.catalog:
        shutil.copyfile(args.catalog, dest)
    else:
        # The generator also emits a private review list beside the JSON.
        # Only the catalog belongs in the prepared mod installation.
        generated = staging / "interiors_catalog.json"
        subprocess.run([
            native_tool("vickimod-catalog"), "generate", "--game-dir", args.game_dir,
            "--jobs", str(args.jobs), "--out", generated,
        ], check=True)
        generated.rename(dest)
    catalog = json.loads(dest.read_bytes())
    if (not isinstance(catalog, dict) or catalog.get("schema_version") != 1
            or catalog.get("game_build") != GAME or not isinstance(catalog.get("interiors"), list)
            or not catalog["interiors"]):
        raise ValueError(f"Expected a nonempty schema 1 interior catalog for {GAME}")


def vehicles(args, data):
    # The importer creates its own directory and writes catalog.json last.
    command = [native_tool("vickimod-logos"), "--offline", args.logos_zip, args.game_dir, data]
    if args.vehicle_list:
        command.append(args.vehicle_list)
    subprocess.run(command, check=True)
    for name in ("vehicle-textures.vickimod", "vehicle-assets/catalog.json",
                 "vehicle-assets/labels.json", "vehicle-assets/tables.json"):
        require_file(data / name)
    if args.vehicle_list:
        require_file(data / "vehicle-assets/models.json")
    with zipfile.ZipFile(args.logos_zip) as archive:
        credits = archive.getinfo("Vrais-Logos-Voitures-1.7/CREDITS.txt")
        if not 0 < credits.file_size <= 1024 * 1024:
            raise ValueError("Unexpected v1.7 credits size")
        (data / "real-car-logos-credits.txt").write_bytes(archive.read(credits))


def prepare(args):
    check_inputs(args)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.out.parent) as temp:
        work = Path(temp) / "prepared"
        mods = work / "mods"
        mods.mkdir(parents=True)
        data = work / DATA
        if args.logos_zip:
            vehicles(args, data)
            shutil.copyfile(ROOT / "optional/vickimod_vehicles.asi", mods / "vickimod_vehicles.asi")
        if args.catalog or args.generate_catalog:
            interiors(args, data, Path(temp))
            shutil.copyfile(ROOT / "optional/vickimod_interiors.asi", mods / "vickimod_interiors.asi")
        for name in BASE_FILES:
            target = work / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(require_file(ROOT / name), target)
        if args.out.exists():
            raise ValueError("Output appeared during setup. Use a new directory.")
        work.rename(args.out)
    print(f"Ready: {args.out / 'mods'}")
    print("Back up saves and existing mods before copying. Keep generated files private.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="new output folder outside the game")
    parser.add_argument("--game-dir", type=Path, help="local game folder containing levels.rpf")
    parser.add_argument("--jobs", type=int, default=4, help="catalog scan workers (default 4)")
    sources = parser.add_mutually_exclusive_group()
    sources.add_argument("--catalog", type=Path, help="reuse a compatible interiors_catalog.json")
    sources.add_argument("--generate-catalog", action="store_true", help="scan local game files with VIckiMOD Catalog")
    parser.add_argument("--logos-zip", type=Path, help="import Vehicles from your original v1.7 ZIP")
    parser.add_argument("--vehicle-list", type=Path, help="optional matching VEHICLES.md")
    try:
        prepare(parser.parse_args())
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
