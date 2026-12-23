import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from assets import assemble, check_sbom, check_version, collect


class ReleaseAssetsTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.source = self.root / "input"
        self.source.mkdir()
        self.output = self.root / "release"

    def write(self, name, content="installer bytes"):
        path = self.source / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
        return path

    def fixture(self):
        for suffix in ("dmg", "msi", "AppImage", "deb"):
            self.write(f"{suffix}/Parley_0.1.0.{suffix}")
        self.write("sbom/parley.cdx.json", json.dumps({
            "bomFormat": "CycloneDX", "components": [
                {"purl": "pkg:cargo/tauri@2.10.0"}, {"purl": "pkg:npm/svelte@5.0.0"}
            ]
        }))

    def test_complete_release_checksums_every_asset(self):
        self.fixture()
        assemble(self.source, self.output)
        lines = (self.output / "SHA256SUMS").read_text().splitlines()
        self.assertEqual(len(lines), 5)
        for line in lines:
            digest, name = line.split("  ")
            self.assertEqual(digest, hashlib.sha256((self.output / name).read_bytes()).hexdigest())

    def test_missing_platform_fails_before_writing(self):
        self.fixture()
        next(self.source.rglob("*.msi")).unlink()
        with self.assertRaises(ValueError):
            assemble(self.source, self.output)
        self.assertFalse(self.output.exists())

    def test_duplicate_platform_fails(self):
        self.fixture()
        self.write("other/Parley_0.1.0.dmg")
        with self.assertRaises(ValueError):
            assemble(self.source, self.output)

    def test_unexpected_asset_fails(self):
        self.fixture()
        self.write("debug.log")
        with self.assertRaises(ValueError):
            assemble(self.source, self.output)

    def test_single_ecosystem_sbom_fails(self):
        path = self.write("parley.cdx.json", json.dumps({
            "bomFormat": "CycloneDX", "components": [{"purl": "pkg:cargo/tauri@2.10.0"}]
        }))
        with self.assertRaises(ValueError):
            check_sbom(path)

    def test_collect_requires_both_linux_formats(self):
        self.write("appimage/Parley.AppImage")
        with self.assertRaises(ValueError):
            collect(self.source, self.output, "appimage,deb")
        self.write("deb/Parley.deb")
        collect(self.source, self.output, "appimage,deb")
        self.assertEqual({p.suffix for p in self.output.iterdir()}, {".AppImage", ".deb"})

    def test_sbom_must_cover_locked_build_dependencies(self):
        self.fixture()
        (self.root / "Cargo.lock").write_text('''[[package]]
name = "tauri"
version = "2.10.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
''')
        (self.root / "package-lock.json").write_text(json.dumps({"packages": {
            "node_modules/svelte": {"version": "5.0.0"},
            "node_modules/@tauri-apps/cli": {"version": "2.10.0", "dev": True}
        }}))
        path = self.source / "sbom/parley.cdx.json"
        with self.assertRaisesRegex(ValueError, "@tauri-apps/cli"):
            check_sbom(path, self.root)
        bom = json.loads(path.read_text())
        bom["components"].append({"purl": "pkg:npm/%40tauri-apps/cli@2.10.0"})
        path.write_text(json.dumps(bom))
        check_sbom(path, self.root)

    def test_empty_installer_fails(self):
        self.write("msi/Parley.msi", "")
        with self.assertRaises(ValueError):
            collect(self.source, self.output, "msi")

    def test_collect_ignores_cached_appimage_build_tools(self):
        self.write("appimage/Parley.AppImage")
        self.write("appimage/tools/linuxdeploy.AppImage")
        self.write("appimage/tools/linuxdeploy-plugin.AppImage")
        collect(self.source, self.output, "appimage")
        self.assertEqual([path.name for path in self.output.iterdir()], ["Parley.AppImage"])

    def test_tag_and_workspace_versions_must_match(self):
        (self.root / "app/src-tauri").mkdir(parents=True)
        (self.root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.1.0"\n')
        for name in ("package.json", "app/src-tauri/tauri.conf.json"):
            (self.root / name).write_text('{"version":"0.1.0"}')
        (self.root / "package-lock.json").write_text('{"packages":{"":{"version":"0.1.0"}}}')
        check_version(self.root, "v0.1.0")
        with self.assertRaises(ValueError):
            check_version(self.root, "v0.2.0")
        (self.root / "package.json").write_text('{"version":"0.2.0"}')
        with self.assertRaises(ValueError):
            check_version(self.root)


if __name__ == "__main__":
    unittest.main()
