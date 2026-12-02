# Proposal

## Why

The current merge is left in an unresolved state across five Rust files, so the project cannot be reliably built or committed. Resolving each conflict while retaining compatible changes from both sides will restore a coherent working tree.

## What Changes

- Reconcile the competing edits in the five conflicted files, preserving both sides' intended behavior where they are compatible.
- Update the rate-limit backend test inputs to include the site identifier required by the merged input type.
- Remove all merge-conflict markers and ensure each affected file has valid, consistent imports and logic.
- Verify the affected code with focused formatting, compilation, and tests where practical.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

None. This change resolves implementation-level merge conflicts without introducing a new externally observable requirement.

## Impact

- `crates/apub/objects/src/objects/community.rs`
- `crates/utils/src/utils/validation.rs`
- `crates/api/api_crud/src/site/read.rs`
- `crates/db_schema/src/impls/local_site_rate_limit.rs`
- `crates/db_views/modlog/src/impls.rs`
- `crates/utils/src/rate_limit/backend.rs` (test call sites)
- Build and test commands for the affected Rust crates.
