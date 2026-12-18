# Building Lemmy Images

Lemmy's images are meant to be **built** on `linux/amd64`,
but they can be **executed** on both `linux/amd64` and `linux/arm64`.

To do so we need to use a _cross toolchain_ whose goal is to build
**from** amd64 **to** arm64.

Namely, we need to link the _lemmy_server_ with `pq` and `openssl`
shared libraries and a few others, and they need to be in `arm64`,
indeed.

The toolchain we use to cross-compile is specifically tailored for
Lemmy's needs, see [the image repository][image-repo].

#### References

- [The Linux Documentation Project on Shared Libraries][tldp-lib]

[tldp-lib]: https://tldp.org/HOWTO/Program-Library-HOWTO/shared-libraries.html
[image-repo]: https://github.com/raskyld/lemmy-cross-toolchains

## Container images

GitHub Actions builds the Lemmy backend image and publishes it to GHCR on
branch and release updates. Pull requests build the backend image without
publishing it.

The Compose deployment pulls the backend and frontend images. Set
`LEMMY_IMAGE_TAG` to a published branch, release, or full commit SHA; its
default is the `multisite` branch. Compose checks GHCR for the selected tag
whenever services start. The frontend image is published separately by its
own build pipeline.

GHCR packages may be private by default. Make the required packages public in
GitHub package settings for unauthenticated pulls, or authenticate the
deployment host to `ghcr.io` with a GitHub account and a token that can read
packages.

### Local and Discourse import test stack

The test Compose file and its local config are ignored because they can contain
machine-specific paths, credentials, and archive settings. Copy the examples
before use:

```bash
cd docker
cp docker-compose.test.example.yml docker-compose.test.yml
cp lemmy.test.example.hjson lemmy.test.hjson
cp discourse-pre-restore.example.sql discourse-pre-restore.sql
cp .env.discourse.example .env
```

Put test TLS certificate and key files under `docker/test-certs/` with names
matching the `server_name` and certificate paths in `nginx.conf`. Put the
Discourse backup archive under `docker/imports/` (or set
`DISCOURSE_IMPORT_DIR` and `DISCOURSE_ARCHIVE`). Start the isolated stack with
`docker compose -f docker-compose.test.yml up -d`; run the importer with
`docker compose -f docker-compose.test.yml --profile discourse-import run --rm discourse-import`.

To develop the backend with a locally built image, add the local override. It
uses the debug profile and the Dockerfile's BuildKit cache; the frontend and
other service images are unchanged. Compose 2.24.4 or newer is required for
the override's `!override` volume tag.

```bash
docker compose -f docker-compose.test.yml -f docker-compose.test.local.yml build lemmy
docker compose -f docker-compose.test.yml -f docker-compose.test.local.yml up -d
```

After changing Rust code, rerun both commands to build the image and recreate
the service. The first build can take a long time; subsequent builds reuse the
local builder's cache. The override also makes `discourse-import` use the
importer in that same image instead of a host `target/release` binary. To run
it, use the same two `-f` options with `--profile discourse-import run --rm
discourse-import`. Omit the override to return to the GHCR images.

The same-origin public Nginx proxy serves the frontend and forwards API, media,
discovery, and ActivityPub requests to Lemmy.

Keep the frontend and API behind the same external HTTPS hostname so
authentication cookies and browser origin checks work correctly.

### Embedding posts on external sites

The proxy keeps `X-Frame-Options: SAMEORIGIN` for normal pages, but omits it
for `/embed/post/...` so those embed pages can be framed by another origin. If
an outer deployment proxy adds this header globally, make the exception there
as well. For Nginx, use a URI-based header value and hide any upstream header
for the embed route:

```nginx
http {
  map $uri $frame_options {
    default SAMEORIGIN;
    ~^/embed/post(?:/|$) '';
  }

  server {
    add_header X-Frame-Options $frame_options;

    location ^~ /embed/post/ {
      proxy_hide_header X-Frame-Options;
      proxy_pass http://lemmyms_frontend;
    }
  }
}
```

Replace `lemmyms_frontend` with the frontend upstream used by the deployment.
Do not add a restrictive `frame-ancestors` policy to embed responses; if a
Content Security Policy is configured globally, its `frame-ancestors` directive
must also permit the intended embedding origins.

### Federation test stack

The five-instance federation stack uses the published multisite backend and
frontend images. Start it from any directory with:

```bash
./docker/federation/start-local-instances.bash
```

The instances are available through Nginx at `http://localhost:8540` through
`http://localhost:8580`. Override `LEMMY_IMAGE_TAG` to select another published
image tag, or set `FEDERATION_ALPHA_HTTP_PORT` through
`FEDERATION_EPSILON_HTTP_PORT` to change host ports that are already in use.
For browser access and federation callbacks, map `lemmy-alpha` through
`lemmy-epsilon` to `127.0.0.1` in the host's hosts file; the proxy uses those
Host names to select the matching isolated instance.
Run `docker compose -f docker/federation/docker-compose.yml down` from the
repository root to stop the stack.

The single-process multisite variant is in
`docker/federation/docker-compose.multisite.yml`. It bootstraps `lemmy-alpha`
and serves all five hostnames through one backend and database. Start it with
`docker compose -f docker/federation/docker-compose.multisite.yml up -d`, then
run `./docker/federation/create-multisite-sites.sh` to create the remaining
sites through the installation administration API. Installation administration
requests do not need a site Host header, so the script also works before the
first site exists or while every site is disabled. The script is safe to rerun.
Set `MULTISITE_INSTALLATION_ADMIN_USERNAME` and
`MULTISITE_INSTALLATION_ADMIN_PASSWORD` consistently for both Compose and the
script to override the local test credentials.

## S3-compatible media storage

The compose stack stores pict-rs blobs and generic documents in separate
S3-compatible buckets. RustFS is
the default local backend, but the settings are provider-neutral.

1. Copy `docker/.env.example` to `docker/.env` and replace the credentials.
2. Start the stack with `docker compose up -d`.
3. `rustfs-init` creates the `S3_BUCKET` and `S3_FILE_BUCKET` buckets before
   pict-rs starts. Both buckets are private; Lemmy serves content through its
   own API endpoints.

The relevant settings are:

| Variable | Purpose | RustFS default |
| --- | --- | --- |
| `S3_ENDPOINT` | S3 API endpoint | `http://rustfs:9000` |
| `S3_BUCKET` | pict-rs blob bucket | `lemmy-media` |
| `S3_FILE_BUCKET` | Generic document bucket | `lemmy-files` |
| `S3_REGION` | SigV4 region | `us-east-1` |
| `S3_ACCESS_KEY` | S3 access key | development value |
| `S3_SECRET_KEY` | S3 secret key | development value |
| `S3_USE_PATH_STYLE` | Path-style bucket addressing | `true` |

The Compose file passes the document-store values to Lemmy as
`LEMMY_S3_ENDPOINT`, `LEMMY_S3_BUCKET`, `LEMMY_S3_REGION`,
`LEMMY_S3_ACCESS_KEY`, `LEMMY_S3_SECRET_KEY`, and
`LEMMY_S3_USE_PATH_STYLE`. Outside Compose, set those `LEMMY_S3_*` variables
or configure the matching `s3` block in `config.hjson`. If any required value
is missing, generic file uploads stay disabled while Lemmy and pict-rs continue
to start.

For the native disposable server, run `LEMMY_TEST_START_MEDIA=1 ./start-for-dev.sh`
from the repository root. The script starts RustFS and pict-rs in a separate
Compose project with temporary data directories and dynamically selected local
ports, then stops the services and removes their temporary data on exit. Set
`LEMMY_TEST_S3_ACCESS_KEY`, `LEMMY_TEST_S3_SECRET_KEY`,
`LEMMY_TEST_S3_BUCKET`, or `LEMMY_TEST_S3_REGION` to override the local defaults.
With that server running, use a second terminal to run
`python3 scripts/test_file_storage_integration.py`. To verify a missing S3
configuration, restart with `LEMMY_TEST_START_MEDIA=1 LEMMY_TEST_DISABLE_S3=1`
and run `python3 scripts/test_file_storage_failure.py`. To simulate an
unavailable S3 endpoint, start with
`LEMMY_TEST_START_MEDIA=1 LEMMY_S3_ENDPOINT=http://127.0.0.1:1`, then run
`LEMMY_TEST_FAILURE_MODE=unavailable python3 scripts/test_file_storage_failure.py`.

For another S3-compatible provider, change these values and set
`S3_USE_PATH_STYLE` to match the provider. AWS S3 normally uses virtual-host
addressing, while RustFS and many local providers use path-style. The bucket
must exist or be creatable by the credentials used by `rustfs-init`.

### Generic file API

The authenticated API accepts one multipart field named `file` at
`POST /api/v4/file`. It returns `public_id`, a tenant-hosted download `url`,
the sanitized filename, detected content type, and size. Files can be listed
with `GET /api/v4/file/list`, downloaded through
`GET /api/v4/file/{public_id}/{filename}`, and removed through
`DELETE /api/v4/file/{public_id}`. The owner or a site administrator can remove
a file reference.

Site administrators configure `file_upload_disabled`,
`file_max_upload_size_bytes`, and `file_allowed_mime_types` through site
settings. The default upload limit is 25 MiB; oversized bodies return 413.
The MIME list matches types detected from file bytes. An empty list allows any
non-image and non-video type; image and video uploads always use the existing
pict-rs endpoints. Downloads are always attachments with `nosniff`. Private-site
authentication and site-scoped references apply to downloads, so a site's file
URL does not resolve through another site's hostname.
This change provides API support; frontend upload controls are separate work.

Back up the Lemmy database and the complete `S3_FILE_BUCKET` object set
together. Restoring only one side can leave references without bytes or stored
objects without references.

### Migrating an existing filesystem store

Stop Lemmy and pict-rs before migrating. Keep the backup until an old alias,
a new upload, and a deletion have all been verified.

```bash
cd docker
docker compose stop lemmy pictrs
cp -a volumes/pictrs "volumes/pictrs.backup-$(date +%Y%m%d%H%M%S)"
docker compose up -d rustfs rustfs-init

docker compose run --rm --entrypoint /usr/local/bin/pict-rs pictrs \
  --old-repo-path /mnt/sled-repo \
  migrate-store --concurrency 32 \
  filesystem -p /mnt/files \
  object-storage -e "$S3_ENDPOINT" -b "$S3_BUCKET" -r "$S3_REGION" \
    -a "$S3_ACCESS_KEY" -s "$S3_SECRET_KEY" -u

docker compose up -d
```

The `-u` flag selects path-style addressing; remove it for a provider that
requires virtual-host addressing. The sled repository stays on
`./volumes/pictrs`; only the blob files move to S3. Back up both the sled
volume and the bucket.

To roll back, stop pict-rs, restore the backup directory as `volumes/pictrs`,
and start pict-rs with the filesystem store configuration (remove the
`PICTRS__STORE__*` object-storage variables). Keep the bucket for a later
retry; do not delete it until the rollback is confirmed.
