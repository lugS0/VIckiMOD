"""Smoke test only the Linux tools from the verified public release ZIP."""

import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile
import zipfile


def check(package, expected):
    with package.open("rb") as stream:
        digest = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
        if digest.hexdigest() != expected:
            raise ValueError("Unexpected release ZIP checksum")
        stream.seek(0)
        with zipfile.ZipFile(stream) as archive, tempfile.TemporaryDirectory() as temp:
            for name, arg, code, usage in (
                ("six-catalog", "--help", 0, b"six-catalog generate"),
                ("six-logos", "--offline", 1, b"usage: six-logos --offline"),
            ):
                tool = Path(temp) / name
                tool.write_bytes(archive.read(f"tools/{name}"))
                tool.chmod(0o700)
                result = subprocess.run([tool, arg], cwd=temp, capture_output=True, timeout=15)
                if result.returncode != code or usage not in result.stdout + result.stderr:
                    raise ValueError(f"Unexpected response from {name}")
                print(f"Verified Linux entry point for {name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("sha256")
    args = parser.parse_args()
    check(args.package, args.sha256)
