# Tasks

## 1. Data model and compatibility

- [x] 1.1 Add independent community policy fields including login requirement and backfill every legacy visibility mode; verify upgrade and rollback preserve access, including LocalOnlyPrivate for logged-in nonmembers, feeds, directories, approval and federation.
- [x] 1.2 Add user consent preferences and invitation records with constraints and defaults; verify migration and persistence tests cover existing users and invitation state.
- [x] 1.3 Add new API representations and safe legacy mappings, conflict handling and documentation; verify representable and unrepresentable combinations with client compatibility tests.

## 2. Visibility and federation

- [x] 2.1 Update access, post and comment feed predicates for independent settings including login requirements; verify follower, logged-in non-follower, anonymous and administrator scenarios across All, Local, subscribed and direct listings.
- [x] 2.2 Apply directory settings to community and multi-community results and ActivityPub discovery metadata; verify hidden and visible cases without changing direct access.
- [x] 2.3 Separate federation scope from feed hiding and implement transitions; verify remote actor, post, comment and follow denial for local communities and removal/restoration activities.
- [x] 2.4 Preserve federated private delivery and remote actor interpretation; publish `manuallyApprovesFollowers: true` for public or unlisted communities requiring approval and verify public addressing when login is not required, accepted-follower-only addressing and delivery when login is required, and the documented legacy Lemmy misclassification in federation tests.

## 3. Membership and privacy

- [x] 3.1 Apply open, approval and closed membership policies to local and remote follow paths; reject private plus open joining on create and update, and verify policies, bans, role checks and unchanged existing memberships.
- [x] 3.2 Implement authorized local invitations, direct additions, acceptance and rejection with transactional consent and eligibility checks; verify preferences, stale invitations, duplicate actions and cross-site authorization.
- [x] 3.3 Implement remote invitations only where authenticated acceptance is supported, and reject unsupported or direct-add paths; verify both successful consent and fail-closed cases with federation tests.
- [x] 3.4 Expose and document user privacy controls, invitation notifications and membership APIs; verify default preference, user changes and administrator enforcement through API tests.

## 4. User interface and integration

- [x] 4.1 Add community policy controls and translations including the login requirement and prevention of private plus open joining; warn administrators when federation and required login are enabled that only accepted followers receive content and remote non-followers may be unable to browse; verify creation and editing across supported combinations.
- [x] 4.2 Add user privacy, invitation and administrator membership flows with translations; verify accept, reject, direct addition and preference denial in UI tests.
- [x] 4.3 Exercise migration and end-to-end local and federated flows together; document the remote browsing limitation when federation and required login are enabled, record compatibility limitations and verify the full relevant test suites pass.
