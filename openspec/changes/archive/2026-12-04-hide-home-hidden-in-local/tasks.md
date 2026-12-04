# Tasks

## 1. Feed filtering

- [x] 1.1 Extend the post query's home-hidden filter to the Local feed and update database view tests to verify that both visibility modes are hidden from All and Local while posts from ordinary communities remain visible.
- [x] 1.2 Extend the same filter in the comment query and add database view tests verifying that both visibility modes are hidden from All and Local.
- [x] 1.3 Use query tests to verify behavior for accepted followers, administrators, and anonymous users, and that direct community access, multi-communities, subscribed feeds, and follower approval rules remain unchanged.

## 2. Descriptions and verification

- [x] 2.1 Update home-hidden descriptions according to the project's translation maintenance practices and check that maintained text accurately names both the All and Local feeds.
- [x] 2.2 Run the relevant post and comment database view tests and formatting checks, and record the results; if the test environment is unavailable, record the specific blocker.

Verification record: `cargo fmt --all -- --check`, `git diff --check`, and JSON parsing of `crates/email/translations/frontend/en.json` passed. The post and comment view tests were attempted with `--features full`, as required by these crates. The shared Cargo target remained blocked by `Blocking waiting for file lock on build directory`; isolated-target retries stalled compiling `diesel v2.3.14` without producing output or artifacts, so neither database test reached execution.
