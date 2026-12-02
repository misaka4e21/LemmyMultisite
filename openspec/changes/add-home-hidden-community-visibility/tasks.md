# Tasks

## 1. Visibility model and access rules

- [x] 1.1 Add the two visibility enum values and database migration, and verify a fresh migration plus rollback behavior in the migration checks.
- [x] 1.2 Update create/update API serialization and TypeScript exports for both values, and verify generated API types include them.
- [x] 1.3 Apply Private access and follow-approval rules to the followers-only mode across community, post, comment, and ActivityPub reads, and verify accepted, pending, and non-following user cases.
- [x] 1.4 Keep the public hidden mode browseable by anonymous and logged-in users, and verify community and post reads for both.
- [x] 1.5 Exclude both new modes from the top-level All post and comment feeds while preserving Local and explicit community, post, and multi-community queries, and verify each listing case.
- [x] 1.6 Preserve community and multi-community directory visibility for both modes and existing visibility behavior, and verify directory results plus regression coverage for Unlisted and Private.
- [x] 1.7 Make both new modes non-federated, deny remote ActivityPub reads/follows, and verify switching from federated visibility sends removal and switching back restores the community remotely.

## 2. User interface and translations

- [x] 2.1 Add labels and descriptions for both modes to community creation and editing controls, and verify each option can be selected and saved.
- [x] 2.2 Add English and Chinese translations and update the translation source/catalog as needed, and verify both JSON catalogs parse with the new keys.

## 3. Integration verification

- [ ] 3.1 Run the relevant Rust formatting, type checks, and community/post/comment/API test suites, and resolve any failures caused by the new enum variants.
- [x] 3.2 Review all exhaustive `CommunityVisibility` matches and verify existing Public, Unlisted, Private, and local-only behavior remains unchanged.
