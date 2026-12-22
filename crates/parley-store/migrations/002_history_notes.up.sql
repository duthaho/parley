BEGIN IMMEDIATE;
CREATE TABLE notes (
 session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
 schema_version INTEGER NOT NULL, content TEXT NOT NULL,
 adapter_id TEXT NOT NULL, created_at INTEGER NOT NULL
);
PRAGMA user_version=2;
COMMIT;
