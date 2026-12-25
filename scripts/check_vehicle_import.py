"""Time an offline v1.9 import and verify every output against the launcher inventory."""

import argparse
import hashlib
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import time
import zipfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import pack_vickimod as pack

# Same sorted SHA256SUMS inventories as the reviewed VIcki v1.9 recipe.
# Each includes the original credits added by the installer after generation.
WITH_NAMES = (1170, 3373043719, "c38741987b46486be1ec7198ab14d9bd4b8a8d06fb26f98a97db9796e2861983")
WITHOUT_NAMES = (1169, 3373037876, "bea6954f45d4cd828aa49bbfa1025d43e6bc9f96ae30778f49ccea66eec60ccc")


def inventory(output, release):
    with zipfile.ZipFile(release) as archive:
        info = archive.getinfo("Vrais-Logos-Voitures-1.9/CREDITS.txt")
        if info.file_size > 65536:
            raise ValueError("Oversized credits")
        credits = pack.checked(archive.read(info), pack.CREDITS, "v1.9 credits")
    hashes = {"real-car-logos-credits.txt": pack.digest(credits)}
    size = len(credits)
    assets = output / "vehicle-assets"
    for folder in (output, assets):
        for path in folder.iterdir():
            meta = path.lstat()
            if stat.S_ISLNK(meta.st_mode) or getattr(meta, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                raise ValueError(f"Unexpected link in {path}")
            if path == assets and stat.S_ISDIR(meta.st_mode):
                continue
            name = path.relative_to(output).as_posix()
            if not stat.S_ISREG(meta.st_mode) or name in hashes:
                raise ValueError(f"Unexpected entry in {name}")
            digest = hashlib.sha256()
            with path.open("rb") as stream:
                while chunk := stream.read(1024 * 1024):
                    digest.update(chunk)
            hashes[name] = digest.hexdigest()
            size += meta.st_size
    return hashes, size


def verify(output, release, names):
    hashes, size = inventory(output, release)
    actual = len(hashes), size, pack.digest(pack.manifest(hashes))
    if actual != (WITH_NAMES if names else WITHOUT_NAMES):
        raise ValueError(f"Unexpected vehicle inventory {actual}")
    print(f"Verified {len(hashes) - 1} generated files plus credits, {size:,} bytes, SHA-256 {actual[2]}")
    return hashes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--importer", type=Path, required=True, help="trusted local vickimod-logos executable")
    parser.add_argument("--game-dir", type=Path, required=True)
    parser.add_argument("--logos-zip", type=Path, required=True)
    parser.add_argument("--names", type=Path, help="optional v1.9 VEHICLES.md")
    args = parser.parse_args()
    # A fresh profile on the checkout volume keeps output I/O comparable.
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="vickimod-logos-", dir=target) as temp:
        output = Path(temp) / "profile"
        command = [args.importer.resolve(strict=True), "--offline", args.logos_zip, args.game_dir, output]
        if args.names:
            command.append(args.names)
        start = time.perf_counter()
        subprocess.run(command, check=True)
        print(f"Generation took {time.perf_counter() - start:.3f} s", flush=True)
        verify(output, args.logos_zip, args.names is not None)


if __name__ == "__main__":
    main()
