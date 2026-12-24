CREATE TABLE file_deletion_queue (
    storage_key text PRIMARY KEY,
    queued_at timestamptz NOT NULL DEFAULT now(),
    attempts integer NOT NULL DEFAULT 0,
    last_attempt_at timestamptz,
    last_error text
);

CREATE INDEX idx_file_deletion_queue_queued_at ON file_deletion_queue (queued_at);
