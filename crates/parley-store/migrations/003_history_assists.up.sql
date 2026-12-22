BEGIN IMMEDIATE;
CREATE TABLE assists (
 id TEXT PRIMARY KEY,
 session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('catchup','reply')),
 input TEXT,
 output TEXT NOT NULL,
 created_at INTEGER NOT NULL
);
PRAGMA user_version=3;
COMMIT;
