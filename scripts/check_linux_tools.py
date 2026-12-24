"""Smoke test only the Linux tools from the verified public release ZIP."""

import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile
import zipfile


def split_tools(folder, expected):
    inventory = (folder / "SHA256SUMS.txt").read_bytes()
    if hashlib.sha256(inventory).hexdigest() != expected:
        raise ValueError("Unexpected checksum inventory")
    tools = {}
    for key, tool in (("vehicles", "vickimod-logos"), ("interiors", "vickimod-catalog")):
        path = folder / f"vickimod-{key}-win64.zip"
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        if f"{digest}  {path.name}".encode() not in inventory.splitlines():
            raise ValueError(f"Unexpected {key} ZIP checksum")
        with zipfile.ZipFile(path) as archive:
            tools[tool] = archive.read("tools/" + tool)
    return tools


def check(package, expected, sums_sha256=None):
    with package.open("rb") as stream:
        digest = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
        if digest.hexdigest() != expected:
            raise ValueError("Unexpected release ZIP checksum")
        components = split_tools(package.parent, sums_sha256) if sums_sha256 else None
        stream.seek(0)
        with zipfile.ZipFile(stream) as archive, tempfile.TemporaryDirectory() as temp:
            for name, arg, code, usage in (
                ("vickimod-catalog", "--help", 0, b"vickimod-catalog generate"),
                ("vickimod-logos", "--offline", 1, b"usage: vickimod-logos --offline"),
            ):
                tool = Path(temp) / name
                data = archive.read(f"tools/{name}")
                if components is not None and components[name] != data:
                    raise ValueError(f"Mismatched component executable: {name}")
                tool.write_bytes(data)
                tool.chmod(0o700)
                result = subprocess.run([tool, arg], cwd=temp, capture_output=True, timeout=15)
                if result.returncode != code or usage not in result.stdout + result.stderr:
                    raise ValueError(f"Unexpected response from {name}")
                print(f"Verified Linux entry point for {name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("sha256")
    parser.add_argument("--sums-sha256", help="also verify the two individual plugin ZIPs")
    args = parser.parse_args()
    check(args.package, args.sha256, args.sums_sha256)
