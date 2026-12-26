ALTER TABLE project_users ADD COLUMN database_permissions bigint NOT NULL DEFAULT 0;

UPDATE project_users SET
    database_permissions = CASE
        WHEN project_permissions & 32 = 32 THEN 2047
        WHEN project_permissions & 16 = 16 THEN 33
        ELSE 0
    END,
    project_permissions = (project_permissions & 15) | (((project_permissions >> 6) & 1) << 4);

ALTER TABLE project_users ALTER COLUMN database_permissions DROP DEFAULT;

ALTER TABLE api_keys ADD COLUMN database_permissions bigint NOT NULL DEFAULT 0;

UPDATE api_keys SET
    database_permissions = CASE
        WHEN project_permissions & 32 = 32 THEN 2047
        WHEN project_permissions & 16 = 16 THEN 33
        ELSE 0
    END,
    project_permissions = (project_permissions & 15) | (((project_permissions >> 6) & 1) << 4);

ALTER TABLE api_keys ALTER COLUMN database_permissions DROP DEFAULT;
