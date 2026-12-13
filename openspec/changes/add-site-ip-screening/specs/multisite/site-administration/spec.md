# Spec Delta

## MODIFIED Requirements

### Requirement: Configuration boundary
Installation configuration SHALL contain database, pict-rs, SMTP transport, bind address, worker counts, logging, and object storage. Site configuration SHALL contain hostname, site name, SMTP sender, registration policy, federation policy, image policy, languages, site administrators, and IP screening policy.

#### Scenario: New site without restart
- **WHEN** the installation administrator creates a site
- **THEN** the site starts serving without editing the installation config file or restarting the process

#### Scenario: Site IP policy without restart
- **WHEN** a site administrator changes the site's IP screening policy
- **THEN** the change applies to the current site without editing the installation config file or restarting the process
