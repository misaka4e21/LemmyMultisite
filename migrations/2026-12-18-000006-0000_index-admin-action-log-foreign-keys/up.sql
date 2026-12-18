CREATE INDEX idx_admin_action_log_actor_person ON admin_action_log (actor_person_id);
CREATE INDEX idx_admin_action_log_target_person ON admin_action_log (target_person_id);
