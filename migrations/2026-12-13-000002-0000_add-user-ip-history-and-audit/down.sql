DROP TABLE admin_action_log;

DROP TABLE user_ip_history;

DROP TYPE admin_action_kind;

ALTER TABLE local_site
    DROP COLUMN ip_history_limit;

ALTER TABLE local_user
    DROP COLUMN last_ip,
    DROP COLUMN registration_ip;
