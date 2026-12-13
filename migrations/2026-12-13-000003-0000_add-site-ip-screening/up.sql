ALTER TYPE admin_action_kind
    ADD VALUE 'CreateScreenedIp';

ALTER TYPE admin_action_kind
    ADD VALUE 'UpdateScreenedIp';

ALTER TYPE admin_action_kind
    ADD VALUE 'DeleteScreenedIp';

CREATE TYPE screened_ip_action AS enum (
    'Block',
    'Allow',
    'AllowAdmin'
);

ALTER TABLE local_site
    ADD COLUMN admin_ip_allowlist_enabled boolean NOT NULL DEFAULT FALSE;

CREATE TABLE screened_ip (
    id serial PRIMARY KEY,
    local_site_id int REFERENCES local_site ON UPDATE CASCADE ON DELETE CASCADE NOT NULL,
    ip_address cidr NOT NULL,
    action screened_ip_action NOT NULL DEFAULT 'Block',
    match_count int NOT NULL DEFAULT 0,
    last_match_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz,
    UNIQUE (local_site_id, ip_address)
);

CREATE INDEX idx_screened_ip_site_address ON screened_ip (local_site_id, ip_address);

CREATE INDEX idx_screened_ip_site_match ON screened_ip (local_site_id, match_count DESC, last_match_at DESC);
