# Spec Delta

## MODIFIED Requirements

### Requirement: Per-site federation policy
Federation enabled state, allow lists, block lists, signed fetch, image proxy policy, and registration policy SHALL be site-scoped. A policy change on site A MUST NOT change site B. The installation-wide instance denylist SHALL apply to every site and SHALL take precedence over site allowlists and site blocklists.

#### Scenario: Block one instance
- **WHEN** site A blocks `evil.example`
- **THEN** site A rejects content from that instance
- **AND** site B's policy remains unchanged

#### Scenario: Global denylist applies to every site
- **WHEN** the installation administrator denies `evil.example`
- **THEN** site A and site B reject `evil.example`
- **AND** site-level policy rows are unchanged

#### Scenario: Site allowlist cannot override global denylist
- **WHEN** site A has an allowlist containing `evil.example` and an installation denylist entry exists
- **THEN** site A still rejects `evil.example`

### Requirement: Per-site outbound queue
Every outgoing activity SHALL record `local_site_id`. Queue state SHALL be keyed by `(local_site_id, instance_id)`. A worker SHALL send only activities for its site and SHALL sign them with that site's or actor's key. Worker membership SHALL follow site creation, enable, disable, removal, and hostname changes without a process restart. A disabled or removed site MUST NOT start new sends or retries.

#### Scenario: Administrator action on a remote object
- **WHEN** site A's administrator removes a remote post
- **THEN** the outgoing activity records site A as `local_site_id`
- **AND** the worker signs it with site A's actor key

#### Scenario: Two queues
- **WHEN** site A and site B both send to `lemmy.world`
- **THEN** each site has its own queue state and retry state
- **AND** a failure on site A does not block site B

#### Scenario: Activity rejected by remote instance
- **WHEN** site A's delivery fails
- **THEN** site A retries under its own policy
- **AND** site B's delivery state is unchanged

#### Scenario: New site starts sending without restart
- **WHEN** the installation administrator creates or enables site B while the process is running
- **THEN** an outbound worker for site B becomes available without a restart
- **AND** site B's activities are signed with site B's key

#### Scenario: Disabled site stops sending
- **WHEN** the installation administrator disables or removes site A
- **THEN** site A's outbound worker stops
- **AND** queued site A activities are not sent or retried after the worker stops

## ADDED Requirements

### Requirement: Installation-wide denylist enforcement
An installation denylist entry SHALL block inbound and outbound federation and retry work for that domain across every site. Adding or removing an entry SHALL invalidate federation policy caches for all sites. An expired entry SHALL stop blocking after its expiry time. Global denials MUST NOT delete local site content or alter site policy rows.

#### Scenario: Inbound activity from denied instance
- **WHEN** an activity from a globally denied instance arrives for site A
- **THEN** site A rejects it before content, notification, or queue side effects

#### Scenario: Outbound delivery to denied instance
- **WHEN** site A has an outgoing activity for a globally denied instance
- **THEN** no delivery is attempted and the worker stops
- **AND** the queue state reflects that the instance is disallowed

#### Scenario: Policy change takes effect immediately
- **WHEN** the installation administrator adds a global denial and a site immediately receives an activity from that domain
- **THEN** the site rejects the activity without waiting for a process restart

#### Scenario: Expired denial
- **WHEN** a global denial entry passes its expiry time
- **THEN** federation policy stops applying the entry
