-- A remote resolve closes the report for this site without marking it as locally reviewed.
-- Existing resolved rows are treated as local resolutions, matching the report table backfill.
ALTER TABLE report_site
    ADD COLUMN resolved_locally bool NOT NULL DEFAULT FALSE;

UPDATE
    report_site
SET
    resolved_locally = resolved;
