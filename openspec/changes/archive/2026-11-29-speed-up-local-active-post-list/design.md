# Design

## Context

See proposal.md for the observed latency. `PostQuery::list` scopes the query through `post_site`, joins the post view data, applies local and moderation filters, then orders by active rank and paginates. The repository has a post database performance harness and PostgreSQL `auto_explain` configuration, but the actual slow request plan and runtime database state have not yet been captured.

## Goals / Non-Goals

**Goals:**
- Identify whether time is spent waiting for a connection, executing the listing query, or in later server-side work.
- Change only the confirmed bottleneck and compare the resulting query plan and latency with a representative baseline.
- Preserve site presence and moderation semantics, result ordering, cursor pagination, and response shape.

**Non-Goals:**
- Change `/api/v4/post/list` parameters or response behavior.
- Tune unrelated endpoints or perform broad PostgreSQL configuration changes without evidence.

## Decisions

- Capture an execution plan for the exact `type=local&sort=active&limit=20` query with realistic data before choosing an index or query rewrite. The current suspicion is that site filtering and active-rank ordering interact poorly, but the existing `auto_explain` setup or a targeted `EXPLAIN (ANALYZE, BUFFERS)` should confirm the plan first.
- Separate pool acquisition time from database execution time in the measurement. A slow query plan does not explain time spent waiting for a pool connection.
- Keep the query's site presence condition and all existing filters intact. Compare returned post IDs and ordering against the baseline while evaluating the optimization.
- Prefer a narrowly scoped index or query change if the plan identifies one; update migration up/down SQL as a pair. Consider broader query restructuring only if the plan shows the joins or filtering dominate after sorting is addressed.
- Add the query shape to the existing post database performance harness, or extend that harness to exercise it with site presence rows, so future changes can be compared on repeatable data.

## Risks / Trade-offs

- [An index may speed reads while increasing storage and write cost] → Add only an index supported by the measured plan and include a rollback migration.
- [Synthetic data may not reproduce the production distribution] → Capture and compare plans on representative deployment data where available, and record dataset size and relevant settings with the result.
- [Query rewrites may alter tie ordering or leak posts across sites] → Verify ordered IDs across multiple sites and pagination boundaries, including cases with equal active ranks.

## Migration Plan

If measurement supports a schema index, add it through a reversible migration and deploy using the project's migration process. Roll back by applying the paired down migration; if a query-only change is selected, revert the code change. Re-run the same plan and latency measurement after deployment.
