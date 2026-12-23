# CI and supply-chain gates (DUTH-246)

The CI workflow builds and tests the workspace on `ubuntu-24.04`, `macos-15`
and `windows-2022`. Separate native smoke jobs build the static frontend and
debug app with `npm run app:build -- --debug --ci -- --locked`, open the app, require its
startup-ready event and visible app-owned window, capture an image, and reject
TCP listeners or UDP bindings belonging to the app process tree. Windows uses
a debug binary because the release Windows GUI subsystem discards stderr.
No Vite dev server is started.

On Windows, a UDP row with a concrete remote IP and nonzero port represents a
connected datagram socket, not a listener. The gate retains that row in raw
evidence but rejects unconnected UDP bindings (`*:*`, unspecified peers, zero
ports or unrecognised formats). TCP `LISTENING` rows still fail for any owned
PID; there is no process/port exemption. See Microsoft's
[Winsock connect semantics](https://learn.microsoft.com/en-us/windows/win32/api/winsock2/nf-winsock2-connect).
This check validates listeners, not absence of outbound network traffic.
macOS likewise treats an lsof UDP row containing `->` as connected, while
unconnected UDP bindings still fail. Native Windows/macOS artifacts separate
`connections-<sample>.txt` from listener evidence and include
`processes-<sample>.json` with PID, parent PID and executable name, so security
review can attribute WebView2/WebKit connections without collecting command
lines or credentials.

Artifacts named `native-smoke-<runner>-<sha>` contain startup logs, screenshot,
window/process evidence, listener output and OS/architecture/commit metadata.
They upload even when the smoke fails and expire after 14 days. Ubuntu uses a
native Linux build under Xvfb with a private D-Bus session. This establishes
blank-window startup, not X11/Wayland compositor behavior. macOS uses on-screen
CoreGraphics window enumeration and `screencapture`; Windows uses visible HWND
ownership and a desktop capture. Human desktop checks and reference-machine
acceptance remain DUTH-262. A screenshot or GUI permission failure is a failed
smoke, never silently skipped.

## Dependency policy

Rust `1.99.1`, Node `22.22.2`, Python `3.12.8`, cargo-deny `0.22.3` and
cargo-audit `0.23.0` are pinned; Cargo/npm use committed lockfiles. All Actions
use full commit SHAs. Runner images and OS packages receive upstream security
updates. Update tool pins deliberately in a PR and rerun all OS jobs.

`cargo deny --locked check advisories licenses bans sources` enforces an
explicit permissive commercial-license allowlist and rejects unknown licenses,
registries and Git sources. It fails all vulnerability advisories, including
High/Critical. `cargo audit` independently checks RustSec; `npm audit
--audit-level=high` checks both development and runtime npm dependencies. No
advisory suppressions are configured. Informational/unmaintained advisories
remain visible in scanner output and require review rather than being hidden.
New licenses require review before changing the allowlist; passing the scanner
does not remove attribution/distribution obligations.
The five existing MPL-2.0 dependencies in Tauri's HTML/CSS stack have exact
name/version exceptions, with covered-file source/notice obligations recorded
in `deny.toml`. New copyleft dependencies are not globally allowed; security
review must review these exceptions before merging.

`deny.toml` bans HTTP/WebSocket clients with explicit wrappers.
**Important cargo-deny semantics:** wrappers check immediate parents, not an
entire approved subtree. The skeleton already uses
`parley-provider-api -> reqwest-websocket -> reqwest`, and reqwest itself uses
hyper. The all-target graph also includes Tauri's own platform transport.
Consequently reqwest needs `parley-provider-api`, `reqwest-websocket` and
`tauri` as wrappers; using only the first would fail the approved skeleton.
The reqwest-websocket wrapper is itself restricted to
`wrappers = ["parley-provider-api"]`. Exact transport internals are listed for
hyper/tungstenite as well. This behavior is documented in the
[cargo-deny wrapper reference](https://embarkstudios.github.io/cargo-deny/checks/bans/cfg.html#wrappers).

`tools/ci/provider_guard.py` additionally walks Cargo's full dependency graph
from `parley-providers`, stops only at `parley-provider-api`, and rejects banned
clients reached by any other path, including via SDK crates, aliases, build
dependencies, dev dependencies and platform-specific dependencies. Metadata
includes all features and targets. Raw sockets or a novel unlisted networking
crate still require code review.

## Provider PR boundary

Add the `provider` label to provider PRs. The guard also detects any new file
under a provider kind without that label, including invalid flat layouts such
as `stt/demo.rs` (which are rejected). Such PRs may change only
`crates/parley-providers/src/{stt,translate,llm}/<id>/**`, add crates.io normal
dependencies in `crates/parley-providers/Cargo.toml`, and update `Cargo.lock`.
Existing manifest dependency declarations, package/build metadata, features
and workspace package identities cannot change. Cargo may update lockfile
dependency edges to disambiguate versions; locked metadata validates those
edges against the unchanged manifests. Rename destinations and sources are
checked separately. All comparisons use the common ancestor (`git merge-base`)
of the base and head; new commits on the base are not attributed to the PR.
Adapter files must be regular files. Label changes rerun
the check. Existing-adapter-only changes need the label to enable path checks;
the network graph check always runs. Infrastructure and API changes belong in
a separate PR from a provider addition.

PR path checks use the base branch's guard implementation, so a provider PR
cannot relax the guard in its own head. The initial CI PR bootstraps with its
new guard when the base has none. GitHub code review protects changes to the
workflow and policies themselves.

## Credentials, review and rollback

No new secrets or application environment variables are needed. The workflow
uses only the built-in `GITHUB_TOKEN` with `contents: read`. It uses
`pull_request` (never `pull_request_target`), does not reference repository or
environment secrets, disables checkout credential persistence, and writes
caches only on trusted pushes to `main`. Fork PRs run on hosted ephemeral
runners and receive no signing/provider credentials. DUTH-261 adds the separate
[unsigned release workflow](release.md); release signing awaits D2/D3.
`BASE_SHA` and `HEAD_SHA` are transient policy-step inputs from the
GitHub event, not secrets.

After deployment, a repository administrator can require Provider boundaries,
Supply chain, all three Build and test jobs and all three Native smoke jobs in
the protected-branch rules. This PR does not change repository administration.

Rollback: revert the DUTH-246 CI commit through a reviewed PR and restore the
previous required-check set if an administrator enabled it. No deployed app,
database or credential changes need rollback. Do not bypass a failing security
gate; fix its finding or obtain the required review for a policy change.

This PR is stacked on PR #3's `agent/quoc-be/DUTH-245-app-skeleton`; retarget it
to `main` after #3 merges. Once all three Native smoke checks pass for the same
head, post the run/artifact links on DUTH-245 and hand the missing AC review to
Diễm-QA. Do not claim cross-platform success from a local Linux result.
