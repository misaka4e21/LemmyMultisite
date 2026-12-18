DROP TABLE screened_ip;

DROP TYPE screened_ip_action;

ALTER TABLE local_site
    DROP COLUMN admin_ip_allowlist_enabled;

ALTER TYPE admin_action_kind RENAME TO admin_action_kind_old;

CREATE TYPE admin_action_kind AS ENUM (
    'LogoutUser',
    'DisableTwoFactor'
);

ALTER TABLE admin_action_log
    ALTER COLUMN action TYPE admin_action_kind USING action::text::admin_action_kind;

DROP TYPE admin_action_kind_old;
