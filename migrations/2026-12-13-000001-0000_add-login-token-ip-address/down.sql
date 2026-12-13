DROP INDEX idx_login_token_ip_address;

DROP INDEX idx_login_token_user_published;

ALTER TABLE login_token
    DROP COLUMN ip_address;
