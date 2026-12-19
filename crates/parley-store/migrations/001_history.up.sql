BEGIN IMMEDIATE;
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO meta VALUES ('min_reader_version','1');
CREATE TABLE sessions (
 id TEXT PRIMARY KEY, title TEXT, started_at INTEGER NOT NULL, ended_at INTEGER,
 status TEXT NOT NULL CHECK(status IN ('active','ended','interrupted')),
 meeting_langs TEXT NOT NULL, output_lang TEXT NOT NULL, app_version TEXT NOT NULL
);
CREATE TABLE session_providers (
 session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('stt','translate','llm')),
 adapter_id TEXT NOT NULL, profile_id TEXT, from_ms INTEGER NOT NULL,
 PRIMARY KEY(session_id,kind,from_ms)
);
CREATE TABLE segments (
 id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
 source TEXT NOT NULL CHECK(source IN ('remote','mic')), seq INTEGER NOT NULL,
 start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, lang TEXT, lang_confidence REAL,
 lang_origin TEXT CHECK(lang_origin IN ('provider','fallback')), text TEXT NOT NULL,
 UNIQUE(session_id,seq)
);
CREATE INDEX segments_session_time ON segments(session_id,start_ms);
CREATE TABLE translations (
 segment_id TEXT NOT NULL REFERENCES segments(id) ON DELETE CASCADE,
 target_lang TEXT NOT NULL, text TEXT,
 status TEXT NOT NULL CHECK(status IN ('ok','same_language','failed')),
 adapter_id TEXT NOT NULL, created_at INTEGER NOT NULL,
 PRIMARY KEY(segment_id,target_lang)
);
CREATE TABLE gaps (
 session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
 source TEXT NOT NULL, from_ms INTEGER NOT NULL, to_ms INTEGER NOT NULL, reason TEXT NOT NULL
);
PRAGMA user_version=1;
COMMIT;
