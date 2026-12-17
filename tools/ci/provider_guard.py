#!/usr/bin/env python3
"""Enforce design §3.4 using PR labels + new adapter discovery, and Cargo graph."""
import argparse
import json
import re
import subprocess
import tomllib

ADAPTER = re.compile(r"^crates/parley-providers/src/(stt|translate|llm)/([^/]+)/.+$")
PROVIDER_SOURCE = re.compile(r"^crates/parley-providers/src/(stt|translate|llm)/")
MANIFEST = "crates/parley-providers/Cargo.toml"
NETWORK = {
    "reqwest", "reqwest-websocket", "hyper", "hyper-util", "hyper-rustls",
    "tokio-tungstenite", "async-tungstenite", "tungstenite", "ureq", "isahc", "surf", "curl",
}


def git(*args):
    return subprocess.check_output(["git", *args])


def read_at(ref, path):
    return tomllib.loads(git("show", f"{ref}:{path}").decode())


def manifest_without_dependencies(value):
    # Only normal dependency declarations may change, not build hooks, features,
    # package metadata, lint settings, workspace membership or dev dependencies.
    return {key: val for key, val in value.items() if key != "dependencies"}


def check_paths(base, head, labels):
    # PR changes start at the common ancestor, not the moving base branch tip.
    # Use this revision consistently for both the diff and TOML comparisons.
    base = git("merge-base", base, head).decode().strip()
    changes = git("diff", "--name-status", "--no-renames", "-z", base, head).decode().split("\0")
    entries = list(zip(changes[0::2], changes[1::2]))
    # Also catch flat files/invalid layouts; they must not bypass restrictions
    # merely because discovery will not compile them yet.
    new_provider_files = any(status == "A" and PROVIDER_SOURCE.match(path)
                             for status, path in entries)
    if "provider" not in labels and not new_provider_files:
        print("No provider label or new provider file; path restriction not applicable.")
        return
    for status, path in entries:
        if ADAPTER.fullmatch(path):
            mode = git("ls-tree", head, "--", path).decode().split()
            if mode and mode[0] != "100644":
                raise ValueError(f"Provider file must be a regular non-executable file: {path}")
        elif path == MANIFEST:
            if status != "M":
                raise ValueError("Provider manifest cannot be added/deleted")
            before, after = read_at(base, path), read_at(head, path)
            if manifest_without_dependencies(before) != manifest_without_dependencies(after):
                raise ValueError("Only [dependencies] may change in provider manifest")
            for name, dep in before.get("dependencies", {}).items():
                if after.get("dependencies", {}).get(name) != dep:
                    raise ValueError(f"Existing dependency changed: {name}")
            for name, dep in after.get("dependencies", {}).items():
                if name not in before.get("dependencies", {}) and isinstance(dep, dict):
                    if any(key in dep for key in ("path", "git", "workspace")):
                        raise ValueError(f"New dependencies must come from crates.io: {name}")
        elif path == "Cargo.lock":
            before, after = read_at(base, path), read_at(head, path)
            if before.get("version") != after.get("version"):
                raise ValueError("Lockfile format changed")
            # Cargo can disambiguate versioned dependency edges on any workspace
            # record. Package identities must stay fixed; --locked metadata
            # below verifies all edges against the unchanged manifests.
            for doc in (before, after):
                if set(doc) - {"version", "package"}:
                    raise ValueError("Unexpected lockfile metadata")
            def local_packages(doc):
                return {p["name"]: {key: val for key, val in p.items() if key != "dependencies"}
                        for p in doc["package"] if "source" not in p}
            old_local, new_local = local_packages(before), local_packages(after)
            if old_local != new_local:
                raise ValueError("Lockfile changes non-provider workspace package metadata")
        else:
            raise ValueError(f"Provider PR touches forbidden path: {path}")
    print("PASS: provider changes stay inside adapters and dependency declarations.")


def check_graph(metadata):
    packages = {p["id"]: p["name"] for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    members = set(metadata["workspace_members"])
    roots = [ident for ident in members if packages[ident] == "parley-providers"]
    transport = [ident for ident in members if packages[ident] == "parley-provider-api"]
    if len(roots) != 1:
        raise ValueError("Expected exactly one parley-providers package")
    if len(transport) != 1:
        raise ValueError("Expected exactly one workspace parley-provider-api package")
    pending = [(roots[0], ["parley-providers"])]
    visited = set()
    while pending:
        ident, path = pending.pop()
        if ident in visited:
            continue
        visited.add(ident)
        name = packages[ident]
        if ident == transport[0]:
            continue
        if name in NETWORK:
            raise ValueError("Network bypass: " + " -> ".join(path))
        for dep in nodes[ident]["deps"]:
            pending.append((dep["pkg"], path + [packages[dep["pkg"]]]))
    print("PASS: every adapter network dependency passes through parley-provider-api.")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base")
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--event")
    args = parser.parse_args()
    if args.base:
        if args.event:
            with open(args.event, encoding="utf-8") as event_file:
                event = json.load(event_file)
        else:
            event = {}
        labels = [label["name"] for label in event.get("pull_request", {}).get("labels", [])]
        check_paths(args.base, args.head, labels)
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--all-features", "--format-version", "1"]))
    check_graph(metadata)


if __name__ == "__main__":
    main()
