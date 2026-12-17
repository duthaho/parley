import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from provider_guard import check_graph, check_paths, MANIFEST


def graph(edges):
    names = set(edges) | {dep for deps in edges.values() for dep in deps} | {"parley-provider-api"}
    return {"packages": [{"id": n, "name": n} for n in names],
            "workspace_members": ["parley-providers", "parley-provider-api"],
            "resolve": {"nodes": [{"id": n, "deps": [{"pkg": d} for d in edges.get(n, [])]}
                                  for n in names]}}


class GraphTests(unittest.TestCase):
    def test_approved_transport_chain(self):
        check_graph(graph({"parley-providers": ["parley-provider-api"],
                           "parley-provider-api": ["reqwest-websocket"],
                           "reqwest-websocket": ["reqwest"], "reqwest": ["hyper"]}))

    def test_direct_and_sdk_bypass(self):
        for network in ("reqwest", "hyper", "tungstenite", "ureq"):
            for edges in ({"parley-providers": [network]},
                          {"parley-providers": ["sdk"], "sdk": [network]}):
                with self.subTest(edges=edges), self.assertRaisesRegex(ValueError, "Network bypass"):
                    check_graph(graph(edges))

    def test_shared_api_does_not_hide_second_path(self):
        with self.assertRaisesRegex(ValueError, "Network bypass"):
            check_graph(graph({"parley-providers": ["parley-provider-api", "sdk"],
                               "parley-provider-api": ["reqwest"], "sdk": ["reqwest"]}))

    def test_external_crate_named_like_api_is_not_trusted(self):
        metadata = graph({"parley-providers": ["fake-api"], "fake-api": ["reqwest"]})
        for package in metadata["packages"]:
            if package["id"] == "fake-api":
                package["name"] = "parley-provider-api"
        with self.assertRaisesRegex(ValueError, "Network bypass"):
            check_graph(metadata)


class PathTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.previous = os.getcwd()
        os.chdir(self.temp.name)
        self.addCleanup(self.temp.cleanup)
        self.addCleanup(os.chdir, self.previous)
        self.git("init", "-q")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.invalid")
        self.write(MANIFEST, '[package]\nname="parley-providers"\nversion="0.1.0"\n[dependencies]\napi="1"\n')
        self.write("crates/parley-core/src/lib.rs", "// core\n")
        self.write("Cargo.lock", 'version = 4\n[[package]]\nname = "parley-providers"\nversion = "0.1.0"\n')
        self.commit()
        self.base = self.git("rev-parse", "HEAD").strip()

    def git(self, *args):
        return subprocess.check_output(["git", *args], text=True)

    def write(self, path, value):
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        Path(path).write_text(value)

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-qm", "Test fixture")

    def adapter(self):
        self.write("crates/parley-providers/src/stt/demo/mod.rs", "// adapter\n")

    def test_new_adapter_and_dependency_pass_without_label(self):
        self.adapter()
        with open(MANIFEST, "a") as target:
            target.write('serde="1"\n')
        self.commit()
        check_paths(self.base, "HEAD", [])

    def test_base_advancing_in_core_does_not_count_as_provider_change(self):
        self.adapter()
        self.commit()
        head = self.git("rev-parse", "HEAD").strip()
        self.git("checkout", "-qb", "advanced-base", self.base)
        self.write("crates/parley-core/src/lib.rs", "// new base change\n")
        self.commit()
        check_paths("HEAD", head, ["provider"])

    def test_manifest_comparison_uses_common_ancestor(self):
        self.adapter()
        with open(MANIFEST, "a") as target:
            target.write('serde="1"\n')
        self.commit()
        head = self.git("rev-parse", "HEAD").strip()
        self.git("checkout", "-qb", "advanced-base", self.base)
        self.write(MANIFEST, Path(MANIFEST).read_text().replace('[package]', '[package]\ndescription="New on base"'))
        self.commit()
        check_paths("HEAD", head, ["provider"])

    def test_flat_adapter_file_cannot_bypass_guard_without_label(self):
        self.write("crates/parley-providers/src/stt/demo.rs", "// invalid flat adapter layout\n")
        self.commit()
        with self.assertRaisesRegex(ValueError, "forbidden path"):
            check_paths(self.base, "HEAD", [])

    def test_new_adapter_cannot_touch_core_even_without_label(self):
        self.adapter()
        self.write("crates/parley-core/src/lib.rs", "// bypass\n")
        self.commit()
        with self.assertRaisesRegex(ValueError, "forbidden path"):
            check_paths(self.base, "HEAD", [])

    def test_readme_directory_does_not_hide_new_provider(self):
        self.write("crates/parley-providers/src/stt/demo/README.md", "Planned adapter\n")
        self.commit()
        self.base = self.git("rev-parse", "HEAD").strip()
        self.adapter()
        self.write("crates/parley-core/src/lib.rs", "// bypass\n")
        self.commit()
        with self.assertRaisesRegex(ValueError, "forbidden path"):
            check_paths(self.base, "HEAD", [])

    def test_label_enforces_existing_adapter_changes(self):
        self.write("deny.toml", "# weakened\n")
        self.commit()
        with self.assertRaisesRegex(ValueError, "forbidden path"):
            check_paths(self.base, "HEAD", ["provider"])

    def test_manifest_cannot_add_build_script(self):
        self.adapter()
        self.write(MANIFEST, Path(MANIFEST).read_text().replace('version="0.1.0"', 'version="0.1.0"\nbuild="evil.rs"'))
        self.commit()
        with self.assertRaisesRegex(ValueError, "Only \\[dependencies\\]"):
            check_paths(self.base, "HEAD", [])

    def test_existing_dependency_cannot_be_replaced(self):
        self.adapter()
        self.write(MANIFEST, Path(MANIFEST).read_text().replace('api="1"', 'api="2"'))
        self.commit()
        with self.assertRaisesRegex(ValueError, "Existing dependency"):
            check_paths(self.base, "HEAD", [])

    def test_new_path_dependency_rejected(self):
        self.adapter()
        with open(MANIFEST, "a") as target:
            target.write('sdk={path="../evil"}\n')
        self.commit()
        with self.assertRaisesRegex(ValueError, "crates.io"):
            check_paths(self.base, "HEAD", [])

    def test_rename_outside_adapter_cannot_hide_change(self):
        self.adapter()
        self.git("mv", "crates/parley-core/src/lib.rs", "crates/parley-providers/src/stt/demo/core.rs")
        self.commit()
        with self.assertRaisesRegex(ValueError, "forbidden path"):
            check_paths(self.base, "HEAD", [])

    def test_lockfile_cannot_change_workspace_version(self):
        self.adapter()
        self.write("Cargo.lock", Path("Cargo.lock").read_text().replace('version = "0.1.0"', 'version = "0.2.0"'))
        self.commit()
        with self.assertRaisesRegex(ValueError, "workspace package metadata"):
            check_paths(self.base, "HEAD", [])

    def test_lockfile_can_disambiguate_workspace_dependency_versions(self):
        with open("Cargo.lock", "a") as target:
            target.write('[[package]]\nname="parley-core"\nversion="0.1.0"\ndependencies=["serde"]\n')
        self.commit()
        self.base = self.git("rev-parse", "HEAD").strip()
        self.adapter()
        self.write("Cargo.lock", Path("Cargo.lock").read_text().replace('["serde"]', '["serde 1.0.230"]'))
        self.commit()
        check_paths(self.base, "HEAD", [])

    def test_non_provider_ci_change_allowed(self):
        self.write("deny.toml", "# initial CI\n")
        self.commit()
        check_paths(self.base, "HEAD", [])


if __name__ == "__main__":
    unittest.main()
