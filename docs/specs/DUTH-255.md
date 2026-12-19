# DUTH-255: Provider profiles and native credentials

Implements the backend of DUTH-240 AC12/13 and the profile preparation seam for
AC14, following `docs/design/DUTH-240.md` §§3.4, 3.6–3.8. AC14 end to end
(live switching, transcript kept on provider error/timeout) moved to DUTH-254.

## IPC contract

Only the local `main` window has these generated application permissions. No
shell, file-system or network plugin is exposed to the webview. Native keychain
operations run on the blocking pool; connection checks release the settings
mutex before network activity. No command returns plaintext keys or adapter
error messages. Failures are `{ code: "STABLE_ERROR_CODE" }`.

| Command | Arguments | Response |
| --- | --- | --- |
| `provider_adapters` | none | Array of `{id, kind, display_name:{en,vi}, config_schema, secret_fields:[{id,label:{en,vi},required}], locality}` |
| `provider_profile_save` | `{input:{id?,adapter_id,name,config,secrets?,session_only?,allow_insecure_network?}}` | `{id,secret_error:null \| code}` |
| `provider_profile_get` | `{id}` | Profile view below |
| `provider_profile_list` | none | Array of profile views |
| `provider_profile_test` | `{id}` | `{ok,latency_ms,error_code:null \| code}`; a preparation failure returns `{code}` |

Profile view: `{id,adapter_id,kind,name,config,allow_insecure_network,has_secret,
secret_error}`. No hint is returned, including for short keys. `kind` is `stt`,
`translate` or `llm`. IDs are generated UUIDs; updates preserve adapter identity.
`has_secret` is computed from the current vault, so lost credentials are detected
instead of relying on a stale DB flag.

`config` must be a JSON object that matches the descriptor schema, with only
declared top-level properties. Nested credential field names, URLs containing
userinfo/credential query parameters, and known keys pasted into config or name
are rejected before writing config. Schema reference resolution over HTTP/files
is disabled. Name is required (120-byte limit); config is limited to 64 KiB and
each secret to 2048 bytes. Secret fields must be declared by the descriptor.

`secrets` is a write-only map of field IDs to string values; omit it to retain
credentials. Saving a map replaces that profile's credential map. An empty map
clears usable credentials; required missing/empty fields prevent preparation.

The config save survives unavailable/locked keychain storage and returns the
profile ID plus `secret_error`. The UI must show this warning and offer an
**explicit** session-only resubmission; it must not silently fall back. Keychain
errors are `KEYCHAIN_UNAVAILABLE`, `KEYCHAIN_LOCKED`, `PROVIDER_SECRET_MISSING`
or `PROVIDER_SECRET_INVALID`. An interrupted credential update is reported as
`PROVIDER_SECRET_PENDING` and requires resubmitting credentials.

`allow_insecure_network` defaults to false. The UI must require explicit warning
acceptance to enable it. `ProviderHttp` remains the only adapter transport: TLS
verification is enforced, plain HTTP/WS normally requires loopback, opting into
other hosts still prohibits secrets, and redirects to another origin fail closed.

## Storage and lifetime

`config.db` in the native app data directory (`app_data_dir()`, shared with the
history store per design §3.7) holds non-secret profile metadata only. Unix
creation uses directory mode `0700` and file mode `0600`; Windows uses the
user's application data directory and inherited OS ACLs. Existing file
permissions are not rewritten. No meeting history DB is created here.

Native keyring uses macOS Keychain, Windows Credential Manager or Linux Secret
Service. Service is `app.parley.desktop`, account is `profile:<uuid>`. A profile's
secret fields are encoded as one credential. Persistent writes are read back
before reporting success. No plaintext file, environment or kernel-keyutils
fallback is configured. Session-only maps and retrieved buffers are zeroized on
drop. Native APIs and IPC necessarily make transient copies while handling input.

Migrations `001_profiles.up.sql` and `002_credential_state.up.sql` are
transactional and gated by `user_version`. Explicit `.down.sql` files are for isolated
developer/test rollback only; the application never runs it. Future unknown
schema versions fail without modifying the DB. No shared database was migrated.
Config DB writes and OS keychain writes cannot be atomic across the two systems:
metadata may be saved while credentials fail, which is surfaced in `secret_error`.
The DB commits a pending marker before touching the vault and only clears it
after a successful credential write/read-back. Failures and interrupted DB
acknowledgements therefore block provider preparation, including after restart;
an old key cannot be reused against changed config. Session-only writes leave a
persisted session marker, so expiry/restart cannot reactivate a previous stored
key either. Users must explicitly re-enter credentials to make that profile usable.

## Session integration (DUTH-254)

`Settings::prepare(id)` validates the profile and required credentials, builds
its scoped `ProviderHttp`, invokes the descriptor factory, and verifies the
instance kind. Call this before swapping a session provider; errors must leave
the current session and transcript intact. `PreparedProvider::test()` invokes
the adapter's health check with a ten-second outer timeout and returns only
stable error codes. There is no implicit retry.

The session supervisor owns stream shutdown, gaps, bounded retries, generation
fencing for late events, and transcript preservation. Drop all provider instances
and transports before `Settings::end_session()` to clear the session-only vault.
There is deliberately no fake session lifecycle or switching IPC in this PR:
the current base contains no session engine. AC14 end-to-end acceptance is
scoped to DUTH-254.

## Verification and remaining delivery

Contract tests cover fake keychain save/update/delete, locked/unavailable stores,
explicit RAM fallback/expiry, profile persistence through restart, missing keys,
schema validation, secret-free DB/response data, failed/timed-out health checks,
and migration up/down/up. Linux additionally probes the actual native backend
with a nonexistent session bus, without writing credentials. Existing transport
tests cover TLS, LAN policy, redirects and redaction.

The same fake-backend contract tests run on all CI platforms. They do **not**
claim real macOS/Windows keychain verification. In the final hardware stage,
verify native save/read/update/delete across restart, unlock denial, permission
denial and credential loss on macOS, Windows and a Linux Secret Service desktop.
Also check native config ACLs. These deferred checks do not block implementing
the settings UI on Linux under the DUTH-276 ordering decision.

## Settings UI

`ui/src/settings/` renders the provider screen with no per-adapter code. The
form is built from `config_schema` properties: `enum` becomes a select,
`string` (`format: uri` → URL input), `number`/`integer`, `boolean`, and any
other type a JSON text area. Labels and help text come from optional
`x-label`/`x-description` `{en,vi}` objects on each property, then `title`/
`description`, then the property key. Secret fields are password inputs that
are never prefilled; leaving them blank on edit keeps stored keys, and typing
any key requires every required key because the saved map replaces the set.
Inputs are cleared after every save. A `secret_error` shows the keychain
warning (with Linux Secret Service help) and offers **Use for this session
only** or **Discard key**; nothing is resubmitted without that click. The
insecure-network option only turns on after accepting its warning. Each profile
shows key status from `has_secret`/`secret_error` and a connection test with
latency or a localized error. Loading, load failure (retry), no adapters and no
profiles states are covered; UI language follows the system locale (vi/en).

Live provider switching inside a session (AC14 end to end) needs the session
supervisor and `session_switch_provider` from DUTH-254; the settings UI does not
fake it.

New dependencies: `keyring` for native credentials; `rusqlite` with bundled
patched SQLite for non-secret config; `jsonschema` without external resolvers
for descriptor validation; `uuid` for profile identity; `url` for rejecting
embedded URL credentials; `serde`, `serde_json`, `tokio` and `zeroize` for IPC,
timeouts and secret lifetime. No new network client is introduced. UI:
`@tauri-apps/api` (official IPC client, same 2.x line as the Tauri crate),
`vitest` + `happy-dom` for component tests and `typescript-eslint` so ESLint can
parse TypeScript in Svelte files (development only).
