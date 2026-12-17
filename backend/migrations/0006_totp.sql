-- Two-factor (TOTP). Secrets are AES-GCM encrypted (AAD "totp:<user id>").
ALTER TABLE users ADD COLUMN totp_secret BLOB;
ALTER TABLE users ADD COLUMN totp_pending BLOB;
ALTER TABLE users ADD COLUMN totp_last_step INTEGER;
