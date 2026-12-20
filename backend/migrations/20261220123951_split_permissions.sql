ALTER TABLE project_users
    ADD COLUMN project_permissions bigint NOT NULL DEFAULT 0,
    ADD COLUMN server_permissions bigint NOT NULL DEFAULT 0;

UPDATE project_users SET
    project_permissions = (((permissions >> 0) & 1) << 0)
        | (((permissions >> 13) & 1) << 1)
        | (((permissions >> 14) & 1) << 2)
        | (((permissions >> 16) & 1) << 3)
        | (((permissions >> 19) & 1) << 4)
        | (((permissions >> 20) & 1) << 5)
        | (((permissions >> 23) & 1) << 6),
    server_permissions = (((permissions >> 1) & 1) << 0)
        | (((permissions >> 2) & 1) << 1)
        | (((permissions >> 3) & 1) << 2)
        | (((permissions >> 4) & 1) << 3)
        | (((permissions >> 5) & 1) << 4)
        | (((permissions >> 6) & 1) << 5)
        | (((permissions >> 7) & 1) << 6)
        | (((permissions >> 8) & 1) << 7)
        | (((permissions >> 9) & 1) << 8)
        | (((permissions >> 10) & 1) << 9)
        | (((permissions >> 11) & 1) << 10)
        | (((permissions >> 12) & 1) << 11)
        | (((permissions >> 15) & 1) << 12)
        | (((permissions >> 17) & 1) << 13)
        | (((permissions >> 18) & 1) << 14)
        | (((permissions >> 21) & 1) << 15)
        | (((permissions >> 22) & 1) << 16);

ALTER TABLE project_users
    DROP COLUMN permissions,
    ALTER COLUMN project_permissions DROP DEFAULT,
    ALTER COLUMN server_permissions DROP DEFAULT;

ALTER TABLE api_keys
    ADD COLUMN project_permissions bigint NOT NULL DEFAULT 0,
    ADD COLUMN server_permissions bigint NOT NULL DEFAULT 0,
    ADD COLUMN admin_permissions bigint NOT NULL DEFAULT 0;

UPDATE api_keys SET
    project_permissions = (((permissions >> 0) & 1) << 0)
        | (((permissions >> 13) & 1) << 1)
        | (((permissions >> 14) & 1) << 2)
        | (((permissions >> 16) & 1) << 3)
        | (((permissions >> 19) & 1) << 4)
        | (((permissions >> 20) & 1) << 5)
        | (((permissions >> 23) & 1) << 6),
    server_permissions = (((permissions >> 1) & 1) << 0)
        | (((permissions >> 2) & 1) << 1)
        | (((permissions >> 3) & 1) << 2)
        | (((permissions >> 4) & 1) << 3)
        | (((permissions >> 5) & 1) << 4)
        | (((permissions >> 6) & 1) << 5)
        | (((permissions >> 7) & 1) << 6)
        | (((permissions >> 8) & 1) << 7)
        | (((permissions >> 9) & 1) << 8)
        | (((permissions >> 10) & 1) << 9)
        | (((permissions >> 11) & 1) << 10)
        | (((permissions >> 12) & 1) << 11)
        | (((permissions >> 15) & 1) << 12)
        | (((permissions >> 17) & 1) << 13)
        | (((permissions >> 18) & 1) << 14)
        | (((permissions >> 21) & 1) << 15)
        | (((permissions >> 22) & 1) << 16),
    admin_permissions = CASE WHEN project IS NULL THEN (((permissions >> 32) & 1) << 0)
        | (((permissions >> 33) & 1) << 1)
        | (((permissions >> 34) & 1) << 2)
        | (((permissions >> 35) & 1) << 3)
        | (((permissions >> 36) & 1) << 4)
        | (((permissions >> 37) & 1) << 5)
        | (((permissions >> 38) & 1) << 6)
        | (((permissions >> 39) & 1) << 7)
        | (((permissions >> 40) & 1) << 8)
        | (((permissions >> 41) & 1) << 9)
        | (((permissions >> 42) & 1) << 10)
        | (((permissions >> 43) & 1) << 11)
        | (((permissions >> 44) & 1) << 12)
        | (((permissions >> 46) & 1) << 13)
        | (((permissions >> 47) & 1) << 14)
        | (((permissions >> 48) & 1) << 15)
        | (((permissions >> 49) & 1) << 16)
        | (((permissions >> 50) & 1) << 17)
        | (((permissions >> 51) & 1) << 18)
        | (((permissions >> 52) & 1) << 19) ELSE 0 END;

ALTER TABLE api_keys
    DROP COLUMN permissions,
    ALTER COLUMN project_permissions DROP DEFAULT,
    ALTER COLUMN server_permissions DROP DEFAULT,
    ALTER COLUMN admin_permissions DROP DEFAULT;
