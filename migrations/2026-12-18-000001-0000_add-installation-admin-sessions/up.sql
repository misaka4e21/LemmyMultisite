CREATE TABLE installation_admin_session (
    id bigserial PRIMARY KEY,
    admin_id bigint NOT NULL REFERENCES installation_admin (id) ON UPDATE CASCADE ON DELETE CASCADE,
    jti text NOT NULL UNIQUE,
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz,
    ip text,
    user_agent text
);

CREATE INDEX idx_installation_admin_session_admin ON installation_admin_session (admin_id, expires_at DESC);
CREATE INDEX idx_installation_admin_session_expires ON installation_admin_session (expires_at);
