# Federation Specification

## Purpose

Give each site an independent Fediverse identity, apply its own federation policy, and deliver activities between sites in the same installation through database records instead of HTTP.

## Requirements

### Requirement: Per-site ActivityPub identity
Each LocalSite SHALL have its own Site actor, keypair, WebFinger subject, actor URL, inbox URL, and outbox URL. Actor and activity identifiers SHALL use the site hostname.

#### Scenario: Actor URLs
- **WHEN** a client fetches `/u/alice` from site A and site B
- **THEN** the responses describe different Person rows
- **AND** their `ap_id` values use `a.example` and `b.example`

#### Scenario: Activity ID
- **WHEN** site B creates an activity for `alice@b.example`
- **THEN** the activity ID uses `https://b.example/activities/...`

### Requirement: Inbound tenant routing
An inbound ActivityPub request SHALL be processed for the LocalSite selected by Host. The activity MUST address at least one local actor of that site. An activity that addresses only another local site's actor SHALL be rejected or treated as an external object.

#### Scenario: Wrong local inbox
- **WHEN** an activity addressed to `https://b.example/c/general` arrives at site A's inbox
- **THEN** site A does not process it as a local delivery to site B

#### Scenario: External activity
- **WHEN** an external instance delivers an activity to site A
- **THEN** site A processes it under site A's policy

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

### Requirement: Internal delivery between installation sites
Activities between sites in the same installation SHALL be delivered through an internal database path. The internal path SHALL use the same activity handlers, federation policy checks, presence updates, and notification logic as external delivery. It SHALL NOT require an HTTP request or HTTP signature.

#### Scenario: A follows a community on B
- **WHEN** a user on site A follows a community on site B
- **THEN** site B processes the Follow through its activity handler
- **AND** site A receives the Accept through the internal path
- **AND** no HTTP request is made between the two sites

#### Scenario: Internal delivery is idempotent
- **WHEN** the internal path delivers the same activity twice
- **THEN** the destination site processes it once
- **AND** both sites keep consistent presence and queue state

### Requirement: External federation remains HTTP
Activities between an installation site and an external instance SHALL use standard HTTP ActivityPub with HTTP signatures.

#### Scenario: Site A to external instance
- **WHEN** site A sends an activity to `lemmy.world`
- **THEN** the request uses site A's actor key and HTTP signature

### Requirement: Internal delivery failure isolation
A failure in internal delivery for one site pair SHALL NOT block external delivery or another site pair. The system SHALL record retry state per destination site.

#### Scenario: Internal failure
- **WHEN** internal delivery from site A to site B fails
- **THEN** site A's external queue continues
- **AND** the A to B delivery retries independently

### Requirement: Local names must be actor-compatible before federation is enabled
Before enabling federation for a site, the system SHALL verify that every local username and local community name satisfies the ActivityPub actor-name rules. If any name does not satisfy those rules, the system MUST reject the configuration change and identify the offending names so an administrator can resolve them. Existing federated sites SHALL retain the current actor-name validation for newly created or renamed local actors.

#### Scenario: Enable federation when all local names are compatible
- **WHEN** an administrator enables federation and all local usernames and community names satisfy the ActivityPub actor-name rules
- **THEN** the federation setting is enabled

#### Scenario: Reject enabling federation with an incompatible username
- **WHEN** an administrator enables federation while a local username violates the ActivityPub actor-name rules
- **THEN** the federation setting remains disabled
- **AND** the response identifies the incompatible username

#### Scenario: Reject enabling federation with an incompatible community name
- **WHEN** an administrator enables federation while a local community name violates the ActivityPub actor-name rules
- **THEN** the federation setting remains disabled
- **AND** the response identifies the incompatible community name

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
