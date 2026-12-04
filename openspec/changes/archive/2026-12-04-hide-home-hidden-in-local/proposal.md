# Proposal

## Why

Posts from home-hidden communities still appear when the home page uses the Local feed. Extending the filter to Local makes the two home feeds consistent.

## What Changes

- Hide content from both home-hidden community modes in the Local post and comment feeds, while preserving the existing All feed filter.
- Preserve existing access and permission rules for community pages, multi-communities, subscribed feeds, and other listings.
- Update the relevant tests and visibility descriptions to cover the Local feed.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `community-visibility`: Content from both home-hidden community modes is also hidden from the Local feed.

## Impact

Post and comment listing queries, database view tests, and community visibility translations are affected. No database migration or API parameter changes are needed.
