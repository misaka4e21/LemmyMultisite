# Spec Delta

## Purpose

Let a site administrator block or allow client addresses for one site and restrict administrator logins to approved networks. Rules and enforcement stay inside the site that owns them.

## ADDED Requirements

### Requirement: Site administrator can manage screened IP rules
A site administrator SHALL be able to list, create, update, and delete screened IP rules for the current site. A rule SHALL contain an address or CIDR range and one action, `block`, `allow`, or `allow_admin`. The system SHALL canonicalize the stored range and SHALL reject a duplicate range with the same action on one site.

#### Scenario: Create a block rule
- **WHEN** a site administrator creates a block rule for `203.0.113.0/24`
- **THEN** the rule is stored for the current site with the block action

#### Scenario: List rules
- **WHEN** a site administrator lists screened IP rules
- **THEN** the response contains rules for the current site and supports an address or range filter

#### Scenario: Update a rule
- **WHEN** a site administrator changes a current-site rule's action
- **THEN** the stored action changes and later enforcement uses the new action

#### Scenario: Delete a rule
- **WHEN** a site administrator deletes a current-site rule
- **THEN** the rule is removed and later enforcement no longer uses it

#### Scenario: Duplicate rule
- **WHEN** a site administrator creates a rule with the same range and action as an existing current-site rule
- **THEN** the request is rejected and the existing rule remains

### Requirement: Screened IP rules are site-scoped
Every screened IP rule SHALL belong to exactly one site. List, create, update, and delete operations SHALL use the current site. A rule ID from another site SHALL resolve as not found.

#### Scenario: Cross-site rule update
- **WHEN** a site administrator updates a rule owned by another site
- **THEN** the request resolves as not found and the rule remains unchanged

#### Scenario: Cross-site rule delete
- **WHEN** a site administrator deletes a rule owned by another site
- **THEN** the request resolves as not found and the rule remains

#### Scenario: Cross-site list isolation
- **WHEN** a site administrator lists rules while another site has rules
- **THEN** the other site's rules are absent

### Requirement: Block rules prevent account creation and login
The system SHALL reject a password registration, password login, or OAuth login when the client address matches a block rule for the current site. A rejected registration SHALL create no account. A rejected login SHALL issue no token.

#### Scenario: Blocked registration
- **WHEN** a client on a blocked address submits a password registration
- **THEN** the request is rejected and no local account is created

#### Scenario: Blocked password login
- **WHEN** a client on a blocked address submits a password login
- **THEN** the request is rejected and no login token is issued

#### Scenario: Blocked OAuth login
- **WHEN** a client on a blocked address completes an OAuth login
- **THEN** the request is rejected before a token is issued

### Requirement: More specific rules override broader rules
When several rules match one address, the system SHALL apply the rule with the longest prefix. An `allow` rule SHALL override a broader `block` rule. A more specific `block` rule SHALL override a broader `allow` rule.

#### Scenario: Specific allow overrides block
- **WHEN** a `203.0.113.0/24` block rule and a `203.0.113.7/32` allow rule exist
- **THEN** a login from `203.0.113.7` is allowed

#### Scenario: Specific block overrides allow
- **WHEN** a `203.0.113.0/24` allow rule and a `203.0.113.7/32` block rule exist
- **THEN** a login from `203.0.113.7` is rejected

### Requirement: Administrator IP allowlist
The site configuration SHALL include an administrator IP allowlist flag. When the flag is enabled, a site administrator SHALL log in from an address covered by an `allow_admin` rule for that site. The flag SHALL NOT affect non-administrator logins. The system SHALL reject enabling the flag when the site has no `allow_admin` rule, and SHALL reject removing the last `allow_admin` rule while the flag is enabled.

#### Scenario: Allowed administrator address
- **WHEN** the flag is enabled and a site administrator logs in from a covered address
- **THEN** login proceeds under the normal account checks

#### Scenario: Unlisted administrator address
- **WHEN** the flag is enabled and a site administrator logs in from an address outside every `allow_admin` rule
- **THEN** login is rejected

#### Scenario: Non-administrator is unaffected
- **WHEN** the flag is enabled and a non-administrator logs in
- **THEN** the administrator allowlist does not reject the login

#### Scenario: Enable without a rule
- **WHEN** a site administrator enables the flag while the site has no `allow_admin` rule
- **THEN** the request is rejected and the flag stays disabled

#### Scenario: Remove the last rule
- **WHEN** the flag is enabled and a site administrator deletes the last `allow_admin` rule
- **THEN** the request is rejected and the rule remains

### Requirement: Screened IP matches are counted
The system SHALL increment a rule's match count and set its last match time when enforcement matches that rule. Match accounting SHALL NOT block the login or registration decision.

#### Scenario: Blocked match is counted
- **WHEN** a login is rejected by a block rule
- **THEN** the rule's match count increases and its last match time is set

#### Scenario: Allowed match is counted
- **WHEN** a login is allowed by an `allow` rule
- **THEN** the rule's match count increases and its last match time is set

### Requirement: Screened IP changes are audited
The system SHALL append an administrator action log entry when a screened IP rule is created, updated, or deleted. The entry SHALL include the site, actor, rule identity, action change, and time. A rejected change SHALL NOT append an entry.

#### Scenario: Create rule audit
- **WHEN** a site administrator creates a screened IP rule
- **THEN** an audit entry records the actor, rule range, action, and time

#### Scenario: Update rule audit
- **WHEN** a site administrator changes a screened IP rule
- **THEN** an audit entry records the previous and new range or action

#### Scenario: Delete rule audit
- **WHEN** a site administrator deletes a screened IP rule
- **THEN** an audit entry records the removed rule

#### Scenario: Rejected change has no audit
- **WHEN** a screened IP create, update, or delete request is rejected
- **THEN** no audit entry is appended
