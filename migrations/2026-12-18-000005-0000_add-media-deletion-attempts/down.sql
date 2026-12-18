ALTER TABLE media_deletion_queue
    DROP COLUMN last_error,
    DROP COLUMN last_attempt_at,
    DROP COLUMN attempts;
