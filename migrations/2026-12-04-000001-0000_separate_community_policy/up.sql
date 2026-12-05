-- Keep the legacy visibility column until all readers and writers are migrated.
ALTER TABLE community
    ADD COLUMN access_policy text NOT NULL DEFAULT 'public'
        CHECK (access_policy IN ('public', 'unlisted', 'private')),
    ADD COLUMN require_login boolean NOT NULL DEFAULT FALSE,
    ADD COLUMN federated boolean NOT NULL DEFAULT TRUE,
    ADD COLUMN directory_visible boolean NOT NULL DEFAULT TRUE,
    ADD COLUMN hide_from_aggregate_feeds boolean NOT NULL DEFAULT FALSE,
    ADD COLUMN join_policy text NOT NULL DEFAULT 'open'
        CHECK (join_policy IN ('open', 'approval', 'closed'));

UPDATE community
SET
    access_policy = CASE
        WHEN visibility = 'Unlisted' THEN 'unlisted'
        WHEN visibility IN ('Private', 'HomeHiddenFollowers') THEN 'private'
        ELSE 'public'
    END,
    require_login = visibility = 'LocalOnlyPrivate',
    federated = visibility NOT IN ('LocalOnlyPublic', 'LocalOnlyPrivate', 'HomeHiddenPublic', 'HomeHiddenFollowers'),
    hide_from_aggregate_feeds = visibility IN ('HomeHiddenPublic', 'HomeHiddenFollowers'),
    join_policy = CASE
        WHEN visibility IN ('Private', 'HomeHiddenFollowers') THEN 'approval'
        ELSE 'open'
    END;

ALTER TABLE community
    ADD CONSTRAINT community_private_join_policy_check
        CHECK (access_policy <> 'private' OR join_policy <> 'open');

-- Old writers only supply visibility. Keep their changes coherent while the
-- API and federation paths are migrated to the independent policy fields.
CREATE FUNCTION sync_legacy_community_policy() RETURNS trigger AS $$
BEGIN
    IF (TG_OP = 'INSERT' AND ROW(NEW.access_policy, NEW.require_login, NEW.federated,
        NEW.directory_visible, NEW.hide_from_aggregate_feeds, NEW.join_policy)
        = ROW('public'::text, FALSE, TRUE, TRUE, FALSE, 'open'::text))
        OR (TG_OP = 'UPDATE' AND NEW.visibility IS DISTINCT FROM OLD.visibility
        AND ROW(NEW.access_policy, NEW.require_login, NEW.federated, NEW.directory_visible,
                NEW.hide_from_aggregate_feeds, NEW.join_policy)
            IS NOT DISTINCT FROM
            ROW(OLD.access_policy, OLD.require_login, OLD.federated, OLD.directory_visible,
                OLD.hide_from_aggregate_feeds, OLD.join_policy)) THEN
        IF TG_OP = 'UPDATE' AND (
            OLD.access_policy <> CASE WHEN OLD.visibility = 'Unlisted' THEN 'unlisted' WHEN OLD.visibility IN ('Private', 'HomeHiddenFollowers') THEN 'private' ELSE 'public' END
            OR OLD.require_login <> (OLD.visibility = 'LocalOnlyPrivate')
            OR OLD.federated <> (OLD.visibility NOT IN ('LocalOnlyPublic', 'LocalOnlyPrivate', 'HomeHiddenPublic', 'HomeHiddenFollowers'))
            OR NOT OLD.directory_visible
            OR OLD.hide_from_aggregate_feeds <> (OLD.visibility IN ('HomeHiddenPublic', 'HomeHiddenFollowers'))
            OR OLD.join_policy <> CASE WHEN OLD.visibility IN ('Private', 'HomeHiddenFollowers') THEN 'approval' ELSE 'open' END
        ) THEN
            RAISE EXCEPTION 'Cannot replace independent community policies through legacy visibility';
        END IF;
        NEW.access_policy := CASE
            WHEN NEW.visibility = 'Unlisted' THEN 'unlisted'
            WHEN NEW.visibility IN ('Private', 'HomeHiddenFollowers') THEN 'private'
            ELSE 'public'
        END;
        NEW.require_login := NEW.visibility = 'LocalOnlyPrivate';
        NEW.federated := NEW.visibility NOT IN ('LocalOnlyPublic', 'LocalOnlyPrivate', 'HomeHiddenPublic', 'HomeHiddenFollowers');
        NEW.directory_visible := TRUE;
        NEW.hide_from_aggregate_feeds := NEW.visibility IN ('HomeHiddenPublic', 'HomeHiddenFollowers');
        NEW.join_policy := CASE WHEN NEW.visibility IN ('Private', 'HomeHiddenFollowers') THEN 'approval' ELSE 'open' END;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER community_sync_legacy_policy
    BEFORE INSERT OR UPDATE OF visibility ON community
    FOR EACH ROW EXECUTE FUNCTION sync_legacy_community_policy();
