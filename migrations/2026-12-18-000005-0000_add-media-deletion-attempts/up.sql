ALTER TABLE media_deletion_queue
    ADD COLUMN attempts int NOT NULL DEFAULT 0,
    ADD COLUMN last_attempt_at timestamptz,
    ADD COLUMN last_error text;
