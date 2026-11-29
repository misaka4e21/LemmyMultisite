-- Discourse creates these temporary readonly trigger functions before restoring
-- a backup, based on the current migration set. Keep the same behavior here so
-- triggers in older dumps can resolve functions added after that backup.
CREATE SCHEMA IF NOT EXISTS discourse_functions;

CREATE OR REPLACE FUNCTION discourse_functions.raise_category_settings_require_reply_approval_readonly() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Discourse: require_reply_approval in category_settings is readonly';
END
$$;

CREATE OR REPLACE FUNCTION discourse_functions.raise_category_settings_require_topic_approval_readonly() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Discourse: require_topic_approval in category_settings is readonly';
END
$$;

CREATE OR REPLACE FUNCTION discourse_functions.raise_discourse_rss_polling_rss_feeds_author_readonly() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Discourse: author in discourse_rss_polling_rss_feeds is readonly';
END
$$;

CREATE OR REPLACE FUNCTION discourse_functions.raise_discourse_voting_category_settings_readonly() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Discourse: discourse_voting_category_settings is read only';
END
$$;

CREATE OR REPLACE FUNCTION discourse_functions.raise_discourse_voting_topic_vote_count_readonly() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Discourse: discourse_voting_topic_vote_count is read only';
END
$$;

CREATE OR REPLACE FUNCTION discourse_functions.raise_discourse_voting_votes_readonly() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Discourse: discourse_voting_votes is read only';
END
$$;

CREATE OR REPLACE FUNCTION discourse_functions.raise_topic_timers_topic_id_readonly() RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Discourse: topic_id in topic_timers is readonly';
END
$$;
