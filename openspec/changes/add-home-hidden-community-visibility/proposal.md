# Proposal

## Why

Community moderators need to keep posts out of the default home feed without hiding the community from directory listings. They also need to choose whether browsing that community requires an accepted follow.

## What Changes

- Add a visibility option that hides posts from home feeds and limits browsing to accepted followers.
- Add a visibility option that hides posts from home feeds while allowing anyone to browse.
- Keep both communities visible in community and multi-community directories.
- Keep both modes local to the current instance for federation, so remote instances cannot fetch or receive their posts.
- Preserve the existing behavior of Public, Unlisted, Private, and local-only visibility options.

## Capabilities

### New Capabilities

- `community-visibility`: Configure who can browse communities and where their posts appear.

### Modified Capabilities

## Impact

This affects the community visibility enum and database migration, community create/update API types, post and comment feed filtering, ActivityPub visibility mapping, frontend visibility controls, and translations.
