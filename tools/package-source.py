"""Create a corresponding-source archive with locked Cargo dependencies.

Run from any directory after fetching the Cargo.lock dependencies. Python 3.11+.
"""
import json
import re
import subprocess
import tomllib
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
target = root / "target"
target.mkdir(exist_ok=True)
vendor = target / "corresponding-vendor"
result = subprocess.run(
    ["cargo", "vendor", "--locked", "--offline", "--versioned-dirs", "target/corresponding-vendor"],
    cwd=root, capture_output=True, text=True, check=True,
)
config = result.stdout.replace('directory = "target/corresponding-vendor"', 'directory = "vendor/rust"')
if 'directory = "vendor/rust"' not in config:
    raise RuntimeError("Cargo did not produce the expected vendor configuration")
package = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))["package"]
prefix = f'{package["name"]}-{package["version"]}'
files = subprocess.check_output(
    ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], cwd=root,
).decode("utf-8").split("\0")
notices = ["Locked Cargo dependencies", "", "License texts are included in vendor/rust.", ""]
for directory in sorted(vendor.iterdir(), key=lambda p: p.name):
    manifest = directory / "Cargo.toml"
    if manifest.is_file():
        p = tomllib.loads(manifest.read_text(encoding="utf-8"))["package"]
        license_name = p.get("license", "see license-file")
        notices.append(f'{p["name"]} {p["version"]} — {license_name}')

destination = target / f"{prefix}-corresponding-source.zip"
with zipfile.ZipFile(destination, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6, strict_timestamps=False) as archive:
    for name in sorted(set(files)):
        if not name or name == ".cargo/config.toml":
            continue
        path = root / name
        if not path.is_file() or path.is_symlink():
            continue
        archive.write(path, f"{prefix}/{name}")
    for path in sorted(vendor.rglob("*")):
        if path.is_file():
            archive.write(path, f"{prefix}/vendor/rust/{path.relative_to(vendor).as_posix()}")
    original = (root / ".cargo/config.toml").read_text(encoding="utf-8")
    archive.writestr(f"{prefix}/.cargo/config.toml", original + "\n" + config)
    archive.writestr(f"{prefix}/DEPENDENCY-NOTICES.txt", "\n".join(notices) + "\n")
    archive.writestr(f"{prefix}/BUILD-SOURCE.txt", "Build with Rust and the platform SDK installed.\nRun cargo build --release --locked --offline from this directory.\nAll locked Cargo sources are included in vendor/rust.\n")
print(destination)
