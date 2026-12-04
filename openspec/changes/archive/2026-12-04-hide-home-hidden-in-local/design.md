# Design

## Context

Post and comment queries use `filter_not_home_hidden` for `All` listings without a specified community. The post query also excludes requests for a specified multi-community. `Local` listings do not currently use this filter, and the post test explicitly asserts that posts from a hidden community appear in the Local feed.

## Goals / Non-Goals

**Goals:** Keep home feed filtering consistent between post and comment listings while retaining existing permission checks and query boundaries.

**Non-Goals:** Change follower approval, community directories, federation behavior, or visibility in other listings.

## Decisions

- Extend the existing filter's listing type condition to `All` and `Local`, preserving the existing exceptions for specified communities and multi-communities. Applying the filter in the database preserves pagination; client-side filtering would produce incomplete pages.
- Update both post and comment queries so that content from a community is treated consistently across the two Local feeds. Explicit community or multi-community queries, subscriptions, and other listings retain their existing rules.
- Update the existing visibility descriptions to accurately name both feeds. Follow the project's translation maintenance practices without adding configuration.

## Risks / Trade-offs

- [The expanded query condition could affect direct browsing] → Test queries for specific communities and multi-communities, subscribed listings, and follower permissions.
- [The default Local feed will contain fewer results] → Test that content from ordinary communities remains visible and describe the change in visibility descriptions.

## Migration Plan

Deploy the updated service; no data migration is needed. Rolling back the service restores the previous Local feed behavior.
