CREATE TABLE installation_audit_log (
    id serial PRIMARY KEY,
    admin_id bigint REFERENCES installation_admin (id) ON UPDATE CASCADE ON DELETE SET NULL,
    admin_username text NOT NULL,
    action text NOT NULL,
    target_kind text NOT NULL,
    target_id text,
    details jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX idx_installation_audit_log_created ON installation_audit_log (created_at DESC, id DESC);
CREATE INDEX idx_installation_audit_log_admin_created ON installation_audit_log (admin_id, created_at DESC);
