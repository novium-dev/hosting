ALTER TABLE servers ADD COLUMN pids integer CHECK (pids IS NULL OR pids > 0);
UPDATE servers SET pids = 4096;

ALTER TABLE deploy_configs ADD COLUMN pids integer NOT NULL DEFAULT 4096 CHECK (pids > 0);

ALTER TABLE node_groups ADD COLUMN pids integer CHECK (pids IS NULL OR pids > 0);
