CREATE TABLE installation_setting (
    key text PRIMARY KEY,
    value text NOT NULL,
    updated_by bigint REFERENCES installation_admin (id) ON UPDATE CASCADE ON DELETE SET NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX idx_installation_setting_updated_by ON installation_setting (updated_by);
