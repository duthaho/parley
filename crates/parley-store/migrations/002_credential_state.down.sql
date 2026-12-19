-- Destructive developer/test rollback only; never automatic.
BEGIN IMMEDIATE;
ALTER TABLE provider_profiles DROP COLUMN credential_error;
PRAGMA user_version = 1;
COMMIT;
