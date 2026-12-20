pub mod admin_allow_instance;
pub mod admin_ban_community;
pub mod admin_block_instance;
pub mod admin_change_username;
pub mod admin_disable_user_totp;
pub mod admin_get_user;
pub mod admin_get_user_security;
pub mod admin_list_communities;
pub mod admin_list_security_logs;
pub mod admin_list_users;
pub mod admin_logout_user;
pub mod admin_same_ip;
pub mod federated_instances;
pub mod list_all_media;
pub mod mod_log;
pub mod purge;
pub mod registration_applications;
pub mod screened_ips;

#[cfg(test)]
mod admin_community_tests;
#[cfg(test)]
mod admin_user_tests;
#[cfg(test)]
mod configuration_tenant_tests;
#[cfg(test)]
mod local_name_tests;
#[cfg(test)]
mod oauth_tenant_tests;
#[cfg(test)]
mod security_tenant_tests;
