CREATE INDEX idx_report_site_resolver ON report_site (resolver_id);

CREATE INDEX idx_report_activity_report_combined ON report_activity (report_combined_id);

CREATE INDEX idx_site_configuration_migration_map_local_site ON site_configuration_migration_map (local_site_id);

CREATE INDEX idx_file_reference_owner_person ON file_reference (owner_person_id);
