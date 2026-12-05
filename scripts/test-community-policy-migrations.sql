\set ON_ERROR_STOP on
BEGIN;
CREATE SCHEMA community_policy_migration_test;
SET LOCAL search_path = community_policy_migration_test, public;

CREATE TYPE community_visibility AS ENUM (
  'Public', 'Unlisted', 'Private', 'LocalOnlyPublic', 'LocalOnlyPrivate',
  'HomeHiddenPublic', 'HomeHiddenFollowers'
);
CREATE TABLE community (id serial PRIMARY KEY, visibility community_visibility NOT NULL);
CREATE TABLE person (id serial PRIMARY KEY);
CREATE TABLE local_user (id serial PRIMARY KEY);
INSERT INTO community (visibility) SELECT unnest(enum_range(NULL::community_visibility));
INSERT INTO person DEFAULT VALUES;
INSERT INTO local_user DEFAULT VALUES;

\ir ../migrations/2026-12-04-000001-0000_separate_community_policy/up.sql
\ir ../migrations/2026-12-04-000002-0000_community_invitations/up.sql

DO $$
DECLARE invite_id integer;
BEGIN
  IF EXISTS (
    (VALUES
      ('Public', 'public', false, true, true, false, 'open'),
      ('Unlisted', 'unlisted', false, true, true, false, 'open'),
      ('Private', 'private', false, true, true, false, 'approval'),
      ('LocalOnlyPublic', 'public', false, false, true, false, 'open'),
      ('LocalOnlyPrivate', 'public', true, false, true, false, 'open'),
      ('HomeHiddenPublic', 'public', false, false, true, true, 'open'),
      ('HomeHiddenFollowers', 'private', false, false, true, true, 'approval'))
    EXCEPT SELECT visibility::text, access_policy, require_login, federated,
      directory_visible, hide_from_aggregate_feeds, join_policy FROM community
  ) THEN
    RAISE EXCEPTION 'A legacy visibility mode mapped to incorrect policy fields';
  END IF;
  IF NOT EXISTS (SELECT 1 FROM local_user WHERE community_invitation_preference = 'invitation_only') THEN
    RAISE EXCEPTION 'Existing user did not receive the invitation-only default';
  END IF;
  IF NOT EXISTS (SELECT 1 FROM community WHERE visibility = 'LocalOnlyPrivate'
    AND access_policy = 'public' AND require_login AND NOT federated AND join_policy = 'open') THEN
    RAISE EXCEPTION 'LocalOnlyPrivate mapping is incorrect';
  END IF;
  IF NOT EXISTS (SELECT 1 FROM community WHERE visibility = 'HomeHiddenFollowers'
    AND access_policy = 'private' AND NOT federated AND hide_from_aggregate_feeds AND join_policy = 'approval') THEN
    RAISE EXCEPTION 'HomeHiddenFollowers mapping is incorrect';
  END IF;

  INSERT INTO community (visibility) VALUES ('Private');
  IF NOT EXISTS (SELECT 1 FROM community WHERE visibility = 'Private' AND access_policy = 'private' AND join_policy = 'approval') THEN
    RAISE EXCEPTION 'Legacy insert did not initialize independent policy';
  END IF;
  UPDATE community SET visibility = 'LocalOnlyPrivate' WHERE visibility = 'Unlisted';
  IF NOT EXISTS (SELECT 1 FROM community WHERE visibility = 'LocalOnlyPrivate' AND require_login AND NOT federated) THEN
    RAISE EXCEPTION 'Legacy visibility update did not synchronize policy';
  END IF;
  UPDATE community SET directory_visible = false WHERE visibility = 'Public';
  BEGIN
    UPDATE community SET visibility = 'Private' WHERE visibility = 'Public';
    RAISE EXCEPTION 'Legacy update overwrote an independent policy';
  EXCEPTION WHEN raise_exception THEN
    IF SQLERRM <> 'Cannot replace independent community policies through legacy visibility' THEN
      RAISE;
    END IF;
  END;
  UPDATE community SET directory_visible = true WHERE visibility = 'Public';

  INSERT INTO community_invitation (community_id, recipient_id, issuer_id)
    VALUES (1, 1, 1) RETURNING id INTO invite_id;
  IF NOT EXISTS (SELECT 1 FROM community_invitation WHERE id = invite_id AND status = 'pending') THEN
    RAISE EXCEPTION 'Invitation did not start pending';
  END IF;
  BEGIN
    INSERT INTO community_invitation (community_id, recipient_id, issuer_id) VALUES (1, 1, 1);
    RAISE EXCEPTION 'Duplicate pending invitation was allowed';
  EXCEPTION WHEN unique_violation THEN NULL;
  END;
  UPDATE community_invitation SET status = 'accepted' WHERE id = invite_id;
  INSERT INTO community_invitation (community_id, recipient_id, issuer_id) VALUES (1, 1, 1);
  INSERT INTO person DEFAULT VALUES;
  INSERT INTO community_invitation (community_id, recipient_id, issuer_id, activity_id)
    VALUES (1, 2, NULL, 'https://remote.example/activities/invite/1');
END $$;

DELETE FROM community_invitation;
\ir ../migrations/2026-12-04-000002-0000_community_invitations/down.sql
\ir ../migrations/2026-12-04-000001-0000_separate_community_policy/down.sql
ROLLBACK;
