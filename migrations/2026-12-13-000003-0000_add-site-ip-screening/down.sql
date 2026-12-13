DROP TABLE screened_ip;

DROP TYPE screened_ip_action;

ALTER TABLE local_site
    DROP COLUMN admin_ip_allowlist_enabled;
