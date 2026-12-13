ALTER TABLE login_token
    ADD COLUMN ip_address inet;

UPDATE login_token
SET ip_address = ip::inet
WHERE ip IS NOT NULL
    AND ip <> ''
    AND pg_input_is_valid(ip, 'inet');

CREATE INDEX idx_login_token_user_published ON login_token (user_id, published_at DESC);

CREATE INDEX idx_login_token_ip_address ON login_token (ip_address);
