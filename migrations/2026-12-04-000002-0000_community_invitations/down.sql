DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM community_invitation)
        OR EXISTS (SELECT 1 FROM local_user WHERE community_invitation_preference <> 'invitation_only') THEN
        RAISE EXCEPTION 'Cannot roll back community invitations without losing user data';
    END IF;
END $$;

DROP TABLE community_invitation;
ALTER TABLE local_user DROP COLUMN community_invitation_preference;
