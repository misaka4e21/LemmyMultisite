# Proposal

## Why

The local active post list can take about 40 seconds to return while the browser spends almost no time downloading the response. The server-side query path needs evidence-based investigation and an optimization so a normal 20-post request does not stall.

## What Changes

- Measure the database work and other server-side stages for the local active post list using representative production-like data.
- Optimize the confirmed bottleneck while preserving site visibility, moderation filters, active ranking, cursor pagination, and response behavior.
- Add a repeatable performance check for this query shape and record the plan or timing used to verify the change.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `multisite/activitypub-objects`: Site presence continues to control which canonical posts are visible while the local post list is optimized.

## Impact

Likely areas include `PostQuery::list`, pagination and sorting support, post and post-site indexes/migrations, and the existing post database performance harness. The `/api/v4/post/list` response and its filtering semantics remain unchanged.
