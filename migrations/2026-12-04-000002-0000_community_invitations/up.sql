ALTER TABLE local_user
    ADD COLUMN community_invitation_preference text NOT NULL DEFAULT 'invitation_only'
    CHECK (community_invitation_preference IN ('allow_additions', 'invitation_only', 'reject_all'));

CREATE TABLE community_invitation (
    id serial PRIMARY KEY,
    community_id integer NOT NULL REFERENCES community (id) ON UPDATE CASCADE ON DELETE CASCADE,
    recipient_id integer NOT NULL REFERENCES person (id) ON UPDATE CASCADE ON DELETE CASCADE,
    issuer_id integer REFERENCES person (id) ON UPDATE CASCADE ON DELETE CASCADE,
    activity_id text UNIQUE,
    status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'accepted', 'rejected', 'revoked')),
    published_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz
);

CREATE UNIQUE INDEX community_invitation_pending_recipient
    ON community_invitation (community_id, recipient_id) WHERE status = 'pending';
CREATE INDEX community_invitation_recipient ON community_invitation (recipient_id);
CREATE INDEX community_invitation_issuer ON community_invitation (issuer_id);
