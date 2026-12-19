-- Destructive developer/test rollback only; never run automatically in the app.
BEGIN IMMEDIATE;
DROP TABLE provider_profiles;
PRAGMA user_version = 0;
COMMIT;
