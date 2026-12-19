BEGIN IMMEDIATE;
CREATE TABLE provider_profiles (
    id TEXT PRIMARY KEY,
    adapter_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('stt','translate','llm')),
    name TEXT NOT NULL,
    config TEXT NOT NULL,
    allow_insecure_network INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
PRAGMA user_version = 1;
COMMIT;
