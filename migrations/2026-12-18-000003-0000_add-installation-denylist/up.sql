CREATE TABLE installation_instance_denylist (
    id serial PRIMARY KEY,
    domain text NOT NULL UNIQUE,
    reason text NOT NULL,
    expires_at timestamptz,
    created_by bigint REFERENCES installation_admin (id) ON UPDATE CASCADE ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz
);

CREATE INDEX idx_installation_instance_denylist_expires ON installation_instance_denylist (expires_at);
CREATE INDEX idx_installation_instance_denylist_created_by ON installation_instance_denylist (created_by);
