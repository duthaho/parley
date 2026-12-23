"""Fail closed when packaging the unsigned release asset set (stdlib only)."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import tomllib
from urllib.parse import unquote


EXTENSIONS = {"dmg": ".dmg", "msi": ".msi", "appimage": ".AppImage", "deb": ".deb"}


def check_version(root, tag=None):
    cargo = tomllib.loads((root / "Cargo.toml").read_text(encoding="utf-8"))
    versions = {
        cargo["workspace"]["package"]["version"],
        json.loads((root / "package.json").read_text())["version"],
        json.loads((root / "package-lock.json").read_text())["packages"][""]["version"],
        json.loads((root / "app/src-tauri/tauri.conf.json").read_text())["version"],
    }
    if len(versions) != 1 or (tag is not None and tag != f"v{next(iter(versions))}"):
        raise ValueError(f"Application versions {sorted(versions)} do not match tag {tag!r}")


def check_sbom(path, root=None):
    bom = json.loads(path.read_text(encoding="utf-8"))
    purls = [item.get("purl", "") for item in bom.get("components", [])]
    if bom.get("bomFormat") != "CycloneDX" or not all(
        any(purl.startswith(prefix) for purl in purls)
        for prefix in ("pkg:cargo/", "pkg:npm/")
    ):
        raise ValueError("Expected a CycloneDX SBOM containing both Cargo and npm packages")
    if root is not None:
        cargo = tomllib.loads((root / "Cargo.lock").read_text(encoding="utf-8"))
        npm = json.loads((root / "package-lock.json").read_text(encoding="utf-8"))
        expected = {
            f"pkg:cargo/{item['name']}@{item['version']}"
            for item in cargo["package"] if item.get("source", "").startswith("registry+")
        }
        expected.update(
            f"pkg:npm/{name.split('node_modules/')[-1]}@{item['version']}"
            for name, item in npm["packages"].items()
            if "node_modules/" in name and not item.get("link")
        )
        actual = {unquote(purl).split("?")[0] for purl in purls}
        missing = expected - actual
        if missing:
            raise ValueError(f"SBOM is missing lockfile packages: {sorted(missing)}")


def copy_unique(paths, destination):
    paths = list(paths)
    names = [path.name for path in paths]
    if len(set(names)) != len(names):
        raise ValueError("Duplicate asset names")
    if any(path.is_symlink() or not path.is_file() or path.stat().st_size == 0 for path in paths):
        raise ValueError("Assets must be nonempty regular files")
    destination.mkdir(parents=True, exist_ok=False)
    for path in paths:
        shutil.copyfile(path, destination / path.name)


def collect(source, destination, bundles):
    paths = []
    for bundle in bundles.split(","):
        # Tauri caches linuxdeploy/plugin AppImages below appimage/tools.
        # Only the bundle directory's direct children are installers.
        matches = list((source / bundle).glob(f"*{EXTENSIONS[bundle]}"))
        if len(matches) != 1:
            raise ValueError(f"Expected exactly one {bundle} installer, found {len(matches)}")
        paths.extend(matches)
    copy_unique(paths, destination)


def assemble(source, destination):
    paths = [path for path in source.rglob("*") if path.is_file() or path.is_symlink()]
    for suffix in (*EXTENSIONS.values(), ".cdx.json"):
        if sum(path.name.endswith(suffix) for path in paths) != 1:
            raise ValueError(f"Expected exactly one {suffix} asset")
    if len(paths) != 5:
        raise ValueError("Unexpected release assets")
    check_sbom(next(path for path in paths if path.name.endswith(".cdx.json")))
    copy_unique(paths, destination)
    lines = []
    for path in sorted(destination.iterdir()):
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        lines.append(f"{digest}  {path.name}\n")
    (destination / "SHA256SUMS").write_text("".join(lines), encoding="utf-8", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["version", "sbom", "collect", "assemble"])
    parser.add_argument("paths", nargs="*")
    args = parser.parse_args()
    if args.command == "version":
        check_version(Path.cwd(), os.environ["RELEASE_TAG"] if os.getenv("IS_TAG") == "true" else None)
    elif args.command == "sbom":
        check_sbom(Path(args.paths[0]), Path.cwd())
    elif args.command == "collect":
        collect(Path(args.paths[0]), Path(args.paths[1]), args.paths[2])
    else:
        assemble(Path(args.paths[0]), Path(args.paths[1]))
