-- Destructive developer/test rollback only; never automatic.
BEGIN IMMEDIATE;
DROP TABLE settings;
PRAGMA user_version = 2;
COMMIT;
