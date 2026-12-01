UPDATE community
SET visibility = 'Public'
WHERE visibility = 'HomeHiddenPublic';

UPDATE community
SET visibility = 'Private'
WHERE visibility = 'HomeHiddenFollowers';

DROP INDEX idx_community_random_number;

ALTER TYPE community_visibility RENAME TO community_visibility__;

CREATE TYPE community_visibility AS enum (
    'Public',
    'LocalOnlyPublic',
    'LocalOnlyPrivate',
    'Private',
    'Unlisted'
);

ALTER TABLE community
    ALTER COLUMN visibility DROP DEFAULT,
    ALTER COLUMN visibility TYPE community_visibility
    USING visibility::text::community_visibility;

ALTER TABLE community
    ALTER COLUMN visibility SET DEFAULT 'Public';

DROP TYPE community_visibility__;

CREATE INDEX idx_community_random_number ON community (random_number) INCLUDE (local, nsfw)
WHERE
    NOT (deleted OR removed OR visibility = 'Private' OR visibility = 'Unlisted');
