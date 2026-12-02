# Design

## Context

See proposal.md for the motivation and affected files. The index marks these five files as unmerged (`UU`); each contains conflict markers. The surrounding staged changes add parallel features, including tenant-aware site reads, local actor-name validation, verification-email and import-user-settings rate limits, and community serialization coverage. The rate-limit backend tests still construct the old two-field input even though the merged `LemmyInput` includes a local site ID.

## Goals / Non-Goals

**Goals:**
- Keep compatible behavior from both sides of each conflict.
- Keep imports, cleanup, and test fixtures consistent with the resolved code.
- Update backend test inputs to use the site ID already represented by the test configuration.
- Verify the affected code after resolution.

**Non-Goals:**
- Rework the surrounding features or alter unrelated staged changes.
- Change public behavior beyond what is necessary to reconcile the two merge sides.

## Decisions

- Resolve each conflict by inspecting its callers, data fields, and adjacent tests, retaining both sides when they represent independent changes. For overlapping edits, choose the combined behavior that matches the surrounding staged feature work.
- Preserve the tenant-aware claims/context imports in site reads alongside the other side's existing context and plugin imports.
- Keep the merged API contract: feed-only tokens are returned through `MyUserInfo`, not `GetSiteResponse`.
- Keep the non-federated local actor-name validator and the minimum permitted display-character helper; ensure the helper uses a non-negative counter type suitable for counting Unicode scalar values.
- Include both import-user-settings and resend-verification-email fields in the rate-limit update form's emptiness check.
- Pass `LocalSiteId(1)` to each rate-limit backend test input, matching the test backend's configured site.
- In tests, keep coverage for community discoverable/indexable serialization and required modlog setup imports, while avoiding duplicate cleanup calls.
- Validate in stages: ensure no conflict markers remain, format touched Rust files, then run focused crate checks/tests that are feasible in the repository environment.

## Risks / Trade-offs

- [Choosing one side can silently drop a feature] → Review each conflict against adjacent staged changes and retain independent additions from both sides.
- [Broad workspace checks may be slow or fail for unrelated reasons] → Start with focused formatting and crate-level checks; report unrelated failures clearly.
- [Integration tests need a database, and the available stable rustfmt cannot apply nightly-only repository settings] → Compile the focused test targets, attempt runtime tests where possible, and report these environment limitations separately.
