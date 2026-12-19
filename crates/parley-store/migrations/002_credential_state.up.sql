BEGIN IMMEDIATE;
ALTER TABLE provider_profiles ADD COLUMN credential_error TEXT;
PRAGMA user_version = 2;
COMMIT;
