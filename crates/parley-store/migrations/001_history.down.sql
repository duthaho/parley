-- Isolated developer rollback only; deletes history, never run by the app.
BEGIN IMMEDIATE;
DROP TABLE gaps;
DROP TABLE translations;
DROP TABLE segments;
DROP TABLE session_providers;
DROP TABLE sessions;
DROP TABLE meta;
PRAGMA user_version=0;
COMMIT;
