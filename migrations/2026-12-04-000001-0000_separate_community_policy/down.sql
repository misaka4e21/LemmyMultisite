-- Do not discard independent policy changes on rollback.
DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM community
        WHERE access_policy <> CASE
            WHEN visibility = 'Unlisted' THEN 'unlisted'
            WHEN visibility IN ('Private', 'HomeHiddenFollowers') THEN 'private'
            ELSE 'public'
        END
        OR require_login <> (visibility = 'LocalOnlyPrivate')
        OR federated <> (visibility NOT IN ('LocalOnlyPublic', 'LocalOnlyPrivate', 'HomeHiddenPublic', 'HomeHiddenFollowers'))
        OR NOT directory_visible
        OR hide_from_aggregate_feeds <> (visibility IN ('HomeHiddenPublic', 'HomeHiddenFollowers'))
        OR join_policy <> CASE WHEN visibility IN ('Private', 'HomeHiddenFollowers') THEN 'approval' ELSE 'open' END
    ) THEN
        RAISE EXCEPTION 'Cannot roll back independent community policies without losing policy changes';
    END IF;
END $$;

DROP TRIGGER community_sync_legacy_policy ON community;
DROP FUNCTION sync_legacy_community_policy();

ALTER TABLE community
    DROP CONSTRAINT community_private_join_policy_check,
    DROP COLUMN access_policy,
    DROP COLUMN require_login,
    DROP COLUMN federated,
    DROP COLUMN directory_visible,
    DROP COLUMN hide_from_aggregate_feeds,
    DROP COLUMN join_policy;
