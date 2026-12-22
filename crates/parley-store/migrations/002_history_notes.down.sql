-- Isolated developer rollback only; deletes notes, never run by the app.
BEGIN IMMEDIATE;
DROP TABLE notes;
PRAGMA user_version=1;
COMMIT;
