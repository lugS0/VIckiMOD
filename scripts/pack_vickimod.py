"""Repack an existing local distribution or prepare private bundles. Use build_public.py for GitHub."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import tempfile
import zipfile


REPO = Path(__file__).resolve().parents[1]
DIST = REPO.parent / "dist"
VICKIMOD = "vickimod-win64.zip"
VICKI = "vicki-share-amd-nvidia.zip"
DATA = "mods/vickimod/"
ASSETS = DATA + "vehicle-assets/"
SUMS = "SHA256SUMS.txt"
README = "README-FIRST.txt"
PUBLIC = {
    "LICENSE.txt", README, "mods/vickimod_core.dll", "mods/vickimod_interiors.asi",
    "mods/vickimod_vehicles.asi", "tools/vickimod-logos.exe", "tools/vickimod_coop_server.exe",
    DATA + "feature-notices.txt",
    *(f"optional/vickimod_{p}.asi" for p in (
        "activities", "coop", "districts", "gps", "properties", "robberies", "story"
    )),
    *(DATA + f"{p}.example.json" for p in ("districts", "gps", "story", "vehicles")),
    *(DATA + "catalog/" + p for p in (
        "coop/missions_coop.json", "generated/interiors_catalog.json",
        "overrides/flagship_venues.json", "properties/leonida_properties.json",
        "robberies/leonida_scores.json",
    )),
}

# Full --offline import with the v1.7 VEHICLES.md list. Pin the control files
# so a partial import or a player's edited mapping cannot enter a distribution.
V17 = {
    "vehicle-textures.vickimod": "1b78e6c5658856b87a373b6219fe54a7536f2f2e811c4ac2fdd5ca6a88b7a377",
    "vehicle-assets/catalog.json": "eac6886624470c928b28eff4b62eb4d23a65c58d7c11368cf1f52489c1038e76",
    "vehicle-assets/labels.json": "3d18b61148fbb4689ba0e48d7e1ecdb874c125eb56eff0ac50f04db25f79473f",
    "vehicle-assets/models.json": "29f785aaa2595ecabd6e0dd71ff46ea32b93d338bff703b94a92ea702666d46c",
    "vehicle-assets/tables.json": "6e941d8ca486644b86596ed0f342764ac5bc9f1b871a51d50b035a76236dfff1",
}
CREDITS = "01171c9ea7095ea36afde584ab7aa2150afc66b0e6d844a4a9ac9446f3f3198a"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def verify(value, message):
    if not value:
        raise ValueError(message)


def checked(data, expected, name):
    verify(digest(data) == expected, f"Unexpected contents for {name}")
    return data


def manifest(hashes):
    return "".join(f"{h}  {p}\n" for p, h in sorted(hashes.items())).encode()


VALIDATION_MARKER = b"vickimod_core_validation_build_v1\0"


def player_binary(data):
    verify(VALIDATION_MARKER not in data, "Validation build of VIckiMOD Core in player package")
    return data


def public_files(staged):
    # Read the previous release's exact inventory. Never walk a mods folder.
    files = {p: (staged / p).read_bytes() for p in sorted(PUBLIC)}
    for name, data in files.items():
        if name.endswith((".asi", ".dll", ".exe")):
            player_binary(data)
    expected = manifest({p: digest(b) for p, b in files.items()})
    verify(expected == (staged / SUMS).read_bytes(), "Staged VIckiMOD release failed its checksums")
    return files


def vehicle_files(profile, release):
    with zipfile.ZipFile(release) as z:
        credits = z.read("Vrais-Logos-Voitures-1.7/CREDITS.txt")
        yield DATA + "real-car-logos-credits.txt", checked(credits, CREDITS, "v1.7 credits")
    index = {}
    for name, expected in V17.items():
        data = checked((profile / name).read_bytes(), expected, name)
        if name == "vehicle-assets/catalog.json":
            index = json.loads(data)
        yield DATA + name, data

    # Models use the patched body only. Metadata also needs the stock body for
    # the provider's match check. RSC8 stream wrappers are generated at launch.
    root = profile / "vehicle-assets"
    bodies = {a["target"] for a in index["assets"]}
    bodies.update(a["original"] for a in index["assets"] if a["system"] is None)
    resized = index["resized"]
    bodies.add(resized["original"])
    for key in sorted(bodies):
        verify(re.fullmatch("[0-9a-f]{64}", key), "Invalid resource key")
        yield ASSETS + key, checked((root / key).read_bytes(), key, key)
    name = "vehicles_cars_sport.zmt"
    yield ASSETS + name, checked((root / name).read_bytes(), resized["target"], name)


def runtime_files(archive, vickimod_readme):
    # Only use the checksummed portable release. Never read live runtime settings.
    sums = (archive.parent / SUMS).read_text(encoding="utf-8-sig").splitlines()
    with archive.open("rb") as f:
        sha = hashlib.file_digest(f, "sha256").hexdigest()
    verify(f"{sha}  {VICKI}" in sums, "VIcki share checksum mismatch")
    root = "vicki-runtime/"
    with zipfile.ZipFile(archive) as z:
        info = z.read(root + "BUILD.txt").decode().replace("\r", "")
        build = re.search(r"^Build ID: (\S+)$", info, re.M)
        expected = re.search(r"^VIcki \S+ build (\S+)$", vickimod_readme.replace("\r", ""), re.M)
        verify(build and expected and build[1] == expected[1],
               "VIcki and VIckiMOD builds differ")
        verify("Profile: Lean\n" in info and "Mods: excluded\n" in info,
               "Expected a clean Lean VIcki share")
        for exe in ("vicki.exe", "vicki-launcher.exe"):
            verify(f"VODKA-BUILD-ID:{build[1]};".encode() in z.read(root + exe),
                   f"Unexpected build ID in {exe}")
        for path in z.namelist():
            name = path.removeprefix(root)
            verify(name != path and not re.search(
                r"(^|/)(mods|plugins|vickimod|logs|saves|cache|backups)/|\.asi\b|launcher-config", name, re.I
            ), f"Unexpected VIcki entry {path}")
            if name.startswith("data/"):
                verify(name == "data/7952987A/settings.ini" and z.read(path).splitlines()
                       == [b"native_kbm = on", b"prompts = auto"], "Unexpected personal data")
            if name == "BUILD.txt":
                yield path, info.replace("Mods: excluded", "Mods: VIckiMOD Interiors and Vehicles (private)").encode()
            else:
                yield path, z.read(path)


def private_files(files, profile, release, runtime=None):
    readme = files[README].decode().replace("\r", "")
    prefix = ""
    if runtime:
        yield from runtime_files(runtime, readme)
        prefix = "vicki-runtime/"
        steps = """Extract the whole vicki-runtime folder to a new, writable location.
Open vicki-launcher.exe there and select your game folder. Follow the
runtime's README-FIRST.txt for the normal first launch and shader setup.
Keep the optional plugins and tools outside the active mods folder."""
    else:
        steps = """Close the game and launcher. Back up your current mods and saves.
If upgrading, move the old vehicle-assets folder and vehicle-textures.vickimod
out of mods/vickimod first, including the old stream cache. Copy the mods
folder beside vicki.exe in the matching runtime. Preserve your saves."""
    header = readme.split("Installation\n", 1)[0]
    # The checksummed staging directory may predate the project rename.
    optional = readme.split("Optional plugins\n", 1)[1].split("Vehicle assets\n", 1)[0]
    instructions = f"""PRIVATE FRIENDS BUILD - REAL CAR LOGOS v1.7 INCLUDED
{header}Installation
{steps}

Use your own game version 1.0.2.1. Keep native mods enabled. Use a short
path with ASCII characters and allow at least 7 GiB for the extracted
files and generated model cache, plus space for normal shader preparation.
Interiors and Vehicles are active. The converted vehicle files are ready.
No separate logo installer, import, or driving around to collect cars is
needed. Avoid another vehicle replacement mod in the same installation.

Optional plugins
{optional}Copy only the optional ASIs you want into mods before launch.
Example JSON files stay inactive until copied without .example in the name.
Credits are under mods/vickimod in feature-notices.txt and
real-car-logos-credits.txt. Keep this package out of public releases.
"""
    yield README, instructions.replace("\n", "\r\n").encode()
    for name, data in files.items():
        if name != README:
            yield (prefix if name.startswith("mods/") else "") + name, data
    for name, data in vehicle_files(profile, release):
        yield prefix + name, data


def write_archive(out, entries, level, *, inventory=SUMS, reproducible=False):
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        path = Path(temp) / out.name
        hashes = {}
        seen = {inventory.casefold()}
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED, compresslevel=level) as z:
            def write(name, data):
                if not reproducible:
                    z.writestr(name, data)
                    return
                # Release ZIP hashes also pin the manifest and package index.
                info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=level)

            for name, data in entries:
                verify(name.casefold() not in seen and not re.search(r"[:\\]|(^|/)\.{0,2}(/|$)", name),
                       f"Duplicate or unsafe entry {name}")
                seen.add(name.casefold())
                if name.casefold().endswith((".asi", ".dll", ".exe")):
                    player_binary(data)
                hashes[name] = digest(data)
                write(name, data)
            write(inventory, manifest(hashes))
        print(f"Checking {len(hashes)} files in {out.name}", flush=True)
        with zipfile.ZipFile(path) as z:
            verify(z.read(inventory) == manifest(hashes), "Invalid package inventory")
            for name, expected in hashes.items():
                checked(z.read(name), expected, name)
        with path.open("rb") as f:
            sha = hashlib.file_digest(f, "sha256").hexdigest()
        path.replace(out)
    print(f"{sha}  {out}", flush=True)
    return sha


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--friends", action="store_true", help="Build private packages with ready vehicle assets")
    parser.add_argument("--mods-only", action="store_true", help="Skip the combined friends bundle")
    parser.add_argument("--profile", type=Path, default=REPO.parent / "vicki-runtime/mods/vickimod")
    parser.add_argument("--release", type=Path, default=REPO / "target/Vrais-Logos-Voitures-1.7.zip")
    args = parser.parse_args()
    files = public_files(REPO / "dist")
    if not args.friends:
        if args.mods_only:
            parser.error("--mods-only needs --friends")
        out = REPO / "dist" / VICKIMOD
        write_archive(out, files.items(), 9)
        return

    folder = DIST / "friends"
    bundles = {VICKIMOD: None}
    if not args.mods_only:
        bundles["vicki-vickimod-win64.zip"] = DIST / VICKI
    for name, runtime in bundles.items():
        print(f"Building {name}", flush=True)
        entries = private_files(files, args.profile, args.release, runtime)
        sha = write_archive(folder / name, entries, 1)
        (folder / (name + ".sha256")).write_bytes(manifest({name: sha}))


if __name__ == "__main__":
    main()
