# Local active post-list baseline

## Dataset and database

Measured with the `db_perf` harness against an isolated PostgreSQL 18.7 container. The fixture creates 99,999 posts, 99,999 presence rows for one local site, three local communities, and three people. All posts are eligible for the local feed, which makes this a high-selectivity stress case. The user reports approximately 3 seconds for the corresponding request in the current test environment; that database was not queried for this measurement.

Settings: `shared_buffers=163848kB`, `effective_cache_size=5242888kB`, `work_mem=4096kB`, `random_page_cost=4`, `default_statistics_target=100`, `max_parallel_workers_per_gather=2`, `effective_io_concurrency=16`.

## Before query change

- Initial pool acquisition: 104.5 ms (measured before fixture setup).
- Per-request pool wait: 1.3 ms.
- Full `PostQuery::list` call: 2,339.8 ms; repeated call: 2,374.9 ms; 20 rows with identical ordered IDs.
- Main SQL duration: 1,765.5 ms; 99,999 rows entered a top-N heapsort (`post_site.featured`, active rank, publish time, ID); 902,034 shared buffer hits.
- Plan used a sequential scan of all 99,999 posts, repeated `post_site` index probes for presence/moderation/featured state, and a top-N sort.
- Follow-up site-state query scanned all 99,999 `post_site` rows and took 71.6 ms.

## After query change

- Per-request pool wait: 1.5 ms.
- Full `PostQuery::list` call: 1,353.7 ms; repeated call: 1,341.7 ms; 20 rows with identical ordered IDs.
- Main SQL duration: 1,292.9 ms; top-N heapsort remains over 99,999 eligible rows; 302,040 shared buffer hits.
- The query joins the site's presence row once and uses its featured value directly, replacing the repeated presence and featured lookups. Non-admin moderation checks read the joined row.
- Follow-up site-state query now fetches only the returned 20 IDs via `post_site_pkey`; duration 0.069 ms and 12 shared buffer hits.

The end-to-end harness time fell about 42% (2.34 s to 1.35 s) on this synthetic dataset. The remaining full candidate scan and top-N sort are visible in the plan and may leave further room for a larger query rewrite. The result is not a measurement of the user's live/test database or a deployment verification.

## Semantic checks

- `local_removal_stays_local` now checks local-active listings from two local sites, including that a remote post without that site's presence is absent and the featured-local state differs by site.
- `active_rank_cursor_pagination_keeps_equal_ranks` traverses equal-rank posts over multiple cursor pages without omissions or duplicates.
- The existing `featured_listings`, moderation, and pagination tests also passed in the post-view suite.
