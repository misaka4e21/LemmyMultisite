# Community policy API

Community create and edit requests accept a `policy` object with all six fields:

```json
{
  "access_policy": "unlisted",
  "require_login": false,
  "federated": true,
  "directory_visible": true,
  "hide_from_aggregate_feeds": false,
  "join_policy": "approval"
}
```

`access_policy` is `public`, `unlisted`, or `private`. `join_policy` is `open`, `approval`, or `closed`; private communities cannot use `open`. `unlisted` excludes non-followers from aggregate feeds. The aggregate feed hiding flag also excludes followers from All and Local, while leaving the subscribed feed and direct community views available to authorized readers. Directory visibility controls discovery by non-followers; it does not restrict direct access.

Send either `policy` or the legacy `visibility` field, not both. A legacy visibility write applies the historic preset. If the stored policy cannot be expressed as a legacy preset, a legacy visibility update is rejected. Responses include the individual policy fields. The legacy `visibility` field represents the exact preset when possible and otherwise uses `private` as a conservative compatibility value; policy-aware clients must use the independent fields.

For federated public and unlisted communities requiring approval, ActivityPub publishes `manuallyApprovesFollowers: true`. Older Lemmy instances may interpret the group as private. Content uses public addressing only when login is not required. When federation and required login are both enabled, content is addressed and delivered only to accepted followers, so remote non-followers may be unable to browse it. A remote server controls how it presents content it receives and may not enforce this restriction. Community settings should warn administrators about this limitation when both options are enabled.

User settings accept `community_invitation_preference`: `allow_additions`, `invitation_only`, or `reject_all`. Existing and new users default to `invitation_only`.

`POST /api/v4/community/invitation` accepts `community_id`, `person_id`, and `add_directly`. An authorized moderator or site administrator can invite a local or remote account; direct addition is available only for local recipients who opted in. Remote invitations use the ActivityStreams `Invite` activity and require a signed `Accept` from the invited actor before membership is granted. A `Reject` declines the invitation. Unsupported remote responses do not create membership. `GET /api/v4/community/invitation/list` returns the authenticated recipient's pending invitations, and `POST /api/v4/community/invitation/respond` accepts an `invitation_id` and an `accept` boolean. The unread-count response includes `community_invitation_count`. An invitation is not a membership until it is accepted. A recipient can decline it even after changing their privacy preference.

Compatibility limits: remote peers that do not implement the `Invite`/`Accept` workflow leave the invitation pending and never grant membership. Peer software may present or cache delivered content under its own access rules. Public communities requiring approval advertise approval with `manuallyApprovesFollowers`; older Lemmy and peers without a separate access-type extension may interpret them as private.
