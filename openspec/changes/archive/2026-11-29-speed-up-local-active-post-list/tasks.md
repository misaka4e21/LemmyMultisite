# Tasks

## 1. Capture the baseline

- [x] 1.1 Instrument or otherwise measure pool acquisition and query execution separately for the local active listing; record the plan, row counts, database settings, and timings for a representative dataset.
- [x] 1.2 Extend the post database performance harness to create site presence rows and run the local active listing with a 20-post page; verify it reports a repeatable baseline and the expected ordered post IDs.

## 2. Optimize the measured bottleneck

- [x] 2.1 Use the baseline plan to select and implement the narrowest effective index or query change; verify the new plan reduces the identified work and the benchmark improves.
- [x] 2.2 If schema changes are needed, add paired up/down migrations and verify both migration application and rollback on a disposable database.
- [x] 2.3 Compare results across two sites and across cursor pages, including equal active ranks; verify site visibility, moderation filters, result ordering, pagination, and response fields match the baseline.

## 3. Confirm the result

- [x] 3.1 Re-run the baseline measurement on the optimized query and record before/after timings and plans; verify the 20-post request no longer exhibits the reported server-side delay on the representative dataset.
- [x] 3.2 Run the relevant database view tests and formatting/check commands; verify they pass and review the final query plan for unexpected scans or sorts.
