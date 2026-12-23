# Unsigned installer releases (DUTH-261)

`.github/workflows/release.yml` builds release-mode Tauri bundles on macOS 15,
Windows 2022 and Ubuntu 24.04 hosted runners. Each uses the runner's native CPU
architecture (recorded in Tauri's installer filename). The output is one `.dmg`,
one `.msi`, one `.AppImage`, one `.deb`, `parley.cdx.json` and `SHA256SUMS`.
The final manifest covers all four installers and the SBOM.

The workflow explicitly enables bundling with a CLI config override and uses
`tauri build --ci --no-sign --bundles … --config … -- --locked` (the existing development
`app:build` command deliberately uses `--no-bundle`). No updater assets, signing
keys, certificates, notarization credentials or provider keys are used.

## Trial and release

1. Changes to the release workflow, its helper or Tauri config run artifact-only
   builds on PRs. After this workflow is on the default branch, **Actions →
   Unsigned release → Run workflow** also builds the selected ref without a
   release. Download `unsigned-release-<commit>`; artifacts expire after 14 days.
2. For a release, set the same version in workspace `Cargo.toml`, root
   `package.json`, `package-lock.json` and `app/src-tauri/tauri.conf.json` in a
   reviewed PR. After merging, a maintainer pushes the matching `v<version>` tag.
   Version mismatches fail before bundling. Do not use test tags on `main`.
3. A `v*` tag push creates a **draft** GitHub Release only after the dependency
   gates and every bundle succeed. Manual runs, including on a tag, never create
   releases. The workflow refuses to overwrite an existing release. A human
   checks installers and decides whether to publish; this workflow never publishes.

## Dependency inventory and permissions

DUTH-246 has audit/license tools but no existing SBOM generator or format to reuse.
This workflow keeps its exact cargo-deny, cargo-audit and npm-audit gates, then
adds Syft `v1.58.0` via SHA-pinned `anchore/sbom-action v0.20.10`, producing
CycloneDX JSON from both committed lockfiles. Coverage is the all-platform Rust
and npm dependency inventory, including build/dev dependencies; it is not a
precise list of linked libraries or a catalog of OS/WebView runtime libraries.
Development dependencies are explicitly enabled (Syft omits npm dev packages by
default). The helper verifies every registry Cargo package and installed npm
package identity/version against the lockfiles, as well as requiring both ecosystems. Tool docs:
[Syft formats](https://oss.anchore.com/docs/guides/sbom/formats/) and
[SBOM action](https://github.com/anchore/sbom-action/tree/v0.20.10).

All Actions use full commit SHAs; Rust/Node/Python versions match CI. OS images
and apt packages receive runner updates, so builds are repeatable from lockfiles
but not byte-for-byte reproducible. Release jobs neither restore nor save Actions
npm/Cargo caches, including the supply-chain job; CI caches cannot supply release
build objects. Release uses SHA-pinned setup-node v6 with
`package-manager-cache: false` to explicitly disable automatic caching (the
previous v4 pin did not support that input). Both npm installs use
`npm ci --ignore-scripts` to disable dependency
lifecycle scripts. Tauri's CLI binary comes from its locked optional dependency;
no install-script exception is required. The explicit repository frontend build
still runs through Tauri's `beforeBuildCommand`.
Checkout never persists credentials. All build, scan and assembly jobs have
`contents: read`; only the tag-only draft job has `contents: write`, downloads
the assembled artifact from this same run and never checks out or executes app
code. No new secrets are required: only the built-in `GITHUB_TOKEN`, passed as
`GH_TOKEN` to the draft step. `RELEASE_TAG`, `IS_TAG`, `BUNDLES`, and
`APPIMAGE_EXTRACT_AND_RUN` and `SYFT_JAVASCRIPT_INCLUDE_DEV_DEPENDENCIES` are
workflow-local nonsecret inputs.
The build step also sets `OPENSSL_SRC_PERL`: Windows uses
`C:\Strawberry\perl\bin\perl.exe` explicitly so Git Bash's incomplete Perl
installation cannot break vendored OpenSSL; other runners use `perl` from PATH.

## Verification and rollback

Run `python3 -m unittest discover -s tools/release -p 'test_*.py' -v`,
`python3 tools/release/assets.py version`, and `actionlint` locally. The helper
tests missing/duplicate/unexpected assets, empty installers, mismatched versions,
single-ecosystem BOM rejection and the assembled checksums. A full local Linux
build uses the same Tauri command as the Linux matrix entry. Native installation
and launch acceptance on real machines remains DUTH-262; a CI package build
does not prove Gatekeeper/SmartScreen or audio capture behavior.

Rollback the pipeline through a reviewed revert PR. A maintainer can remove an
incorrect draft using the GitHub UI; never move an existing release tag or
overwrite published assets. To roll back application behavior, rebuild prior
code with a higher version while retaining every shipped storage migration.
Signing, notarization, update hosting, signed feeds and downgrade controls await
D2/D3 and are outside this issue.
Build provenance attestations are deferred to that same release-signing work.
Before the first real `v*` tag, the repository owner should restrict tag creation
and deletion with an admin-only bypass ruleset; this workflow does not change
repository administration settings.
