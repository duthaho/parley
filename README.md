# Parley

Desktop real-time meeting interpreter. Bilingual captions and reply assist that run beside any meeting app, with no bot in the room.

Status: app skeleton. See [development instructions](docs/development.md) for the Rust workspace, provider API, local checks and native desktop prerequisites. Product behavior follows the DUTH-240 spec and design; capture and provider adapters are implemented in subsequent issues.

## Install an unsigned test build

Download the installer for your OS and CPU architecture, `SHA256SUMS`, and
`parley.cdx.json` from the same draft GitHub Release (repository access required).
PR/manual builds are available as the `unsigned-release-<commit>` Actions artifact;
extract its ZIP first. These builds are unsigned and not notarized. Only proceed
past OS warnings for a build you trust. Automatic updates are not configured.

Before installing, compare the installer hash with its line in `SHA256SUMS`.
The checksum detects corrupted downloads; it is not a publisher signature.

- **macOS 13+:** run `shasum -a 256 Parley_*.dmg` and compare the result.
  Open the `.dmg`, drag Parley to Applications, then Control-click Parley → Open.
  If Gatekeeper still blocks it, use System Settings → Privacy & Security →
  Open Anyway after the first attempt. For a trusted build only, the targeted
  alternative is `xattr -d com.apple.quarantine /Applications/Parley.app`.
  Do not disable Gatekeeper globally.
- **Windows 10/11:** in PowerShell, run `Get-FileHash .\Parley_*.msi -Algorithm SHA256`
  and compare `Hash` (case does not matter). Open the `.msi`; if SmartScreen
  appears, choose **More info → Run anyway**. An administrator policy may block
  unsigned installers; ask your administrator rather than changing that policy.
- **Ubuntu 24.04 x86_64:** put the Linux installer(s) you downloaded next to
  `SHA256SUMS` and run `sha256sum --check --ignore-missing SHA256SUMS`.
  Each downloaded installer must say `OK`; files you did not download are skipped. Install with
  `sudo apt install ./Parley_*.deb`, or run `chmod +x Parley_*.AppImage` followed by
  `./Parley_*.AppImage`. AppImage may need `sudo apt install libfuse2t64`;
  `./Parley_*.AppImage --appimage-extract-and-run` is an alternative without FUSE.
  Builds use Ubuntu 24.04's system libraries; compatibility with older Ubuntu
  versions has not been established.

For a reinstall of an older build, uninstall the current app first and retain a
backup of your data. Older code may not read a newer history schema; release
rollback must preserve shipped migrations. See [release operations](docs/release.md).
