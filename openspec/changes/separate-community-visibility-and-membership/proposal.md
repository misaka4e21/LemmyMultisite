# Proposal

## Why

Community visibility currently combines access, federation and feed behavior in one enum. Administrators cannot independently control directory discovery or close membership while allowing invitations and respecting user consent.

## What Changes

- Separate visibility, login requirements, federation, directory discovery and global feed hiding into configurable settings.
- Add membership policies for open joining, approval and closed self-service, with administrator invitations and direct additions subject to user privacy preferences.
- Preserve federated private communities and existing behavior when migrating each visibility mode.
- **BREAKING** Replace the single visibility representation with independent settings in storage and APIs; provide an explicit compatibility strategy for existing clients.
- Define safe behavior for remote invitations and privacy settings when the remote server cannot enforce consent.

## Capabilities

### New Capabilities

- `community-membership`: Joining policies, administrator invitations, direct addition and recipient privacy controls.

### Modified Capabilities

- `community-visibility`: Independent access, login, federation, directory and aggregate feed settings, including migration of existing modes.

## Impact

Community schema and queries, community and user APIs, moderation interfaces, notifications, ActivityPub handling, frontend controls, translations and migration tests are affected. API compatibility and remote-server interoperability need explicit handling.
