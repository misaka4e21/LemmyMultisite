ALTER TABLE local_user
    ADD COLUMN registration_ip inet,
    ADD COLUMN last_ip inet;

ALTER TABLE local_site
    ADD COLUMN ip_history_limit int NOT NULL DEFAULT 10;

CREATE TYPE admin_action_kind AS enum (
    'LogoutUser',
    'DisableTwoFactor'
);

CREATE TABLE user_ip_history (
    id serial PRIMARY KEY,
    user_id int REFERENCES local_user ON UPDATE CASCADE ON DELETE CASCADE NOT NULL,
    ip_address inet NOT NULL,
    first_seen_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (user_id, ip_address)
);

CREATE INDEX idx_user_ip_history_user_last_seen ON user_ip_history (user_id, last_seen_at DESC);

CREATE TABLE admin_action_log (
    id serial PRIMARY KEY,
    local_site_id int REFERENCES local_site ON UPDATE CASCADE ON DELETE CASCADE NOT NULL,
    actor_person_id int REFERENCES person ON UPDATE CASCADE ON DELETE SET NULL,
    actor_name text NOT NULL,
    target_person_id int REFERENCES person ON UPDATE CASCADE ON DELETE SET NULL,
    target_name text,
    action admin_action_kind NOT NULL,
    reason text,
    ip_address inet,
    details jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX idx_admin_action_log_site_created ON admin_action_log (local_site_id, created_at DESC);

CREATE INDEX idx_admin_action_log_site_target ON admin_action_log (local_site_id, target_person_id, created_at DESC);

CREATE INDEX idx_admin_action_log_site_actor ON admin_action_log (local_site_id, actor_person_id, created_at DESC);

UPDATE local_user
SET last_ip = latest.ip_address
FROM (
    SELECT DISTINCT ON (user_id)
        user_id,
        ip_address
    FROM login_token
    WHERE feed_only = FALSE
        AND ip_address IS NOT NULL
    ORDER BY user_id, published_at DESC
) latest
WHERE local_user.id = latest.user_id;

INSERT INTO user_ip_history (user_id, ip_address, first_seen_at, last_seen_at)
SELECT
    user_id,
    ip_address,
    min(published_at),
    max(published_at)
FROM login_token
WHERE feed_only = FALSE
    AND ip_address IS NOT NULL
GROUP BY user_id, ip_address
ON CONFLICT (user_id, ip_address) DO NOTHING;
