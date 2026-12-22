BEGIN IMMEDIATE;
CREATE TABLE glossary_terms (
 id TEXT PRIMARY KEY, term TEXT NOT NULL, term_lang TEXT NOT NULL,
 aliases TEXT NOT NULL DEFAULT '[]', translations TEXT NOT NULL DEFAULT '{}',
 note TEXT, updated_at INTEGER NOT NULL,
 UNIQUE(term,term_lang)
);
PRAGMA user_version = 3;
COMMIT;
