# syntax=docker/dockerfile:1.20
ARG RUST_VERSION=1.98
ARG CARGO_BUILD_FEATURES=default
ARG RUST_RELEASE_MODE=debug

ARG BUILDER_IMAGE=lukemathwalker/cargo-chef:latest-rust-${RUST_VERSION}
ARG RUNNER_IMAGE=debian:sid-slim

ARG UNAME=lemmy
ARG UID=1000
ARG GID=1000

# Chef
FROM ${BUILDER_IMAGE} AS chef
WORKDIR /lemmy

# Planner
FROM chef AS planner
COPY . . 
RUN cargo chef prepare --recipe-path recipe.json

# Builder
FROM chef AS builder

ARG CARGO_BUILD_FEATURES
ARG RUST_RELEASE_MODE
ARG RUSTFLAGS
ARG CI_PIPELINE_EVENT
ARG TARGETPLATFORM

COPY --from=planner /lemmy/recipe.json recipe.json
# Cargo patch entries point at local crates under vendor/, so they must be
# present in the builder stage before cargo-chef resolves the recipe.
COPY vendor ./vendor
# Build dependencies - this is the caching Docker layer!
RUN if [ "${RUST_RELEASE_MODE}" = "release" ]; \
  then \
  cargo chef cook --recipe-path recipe.json --features "${CARGO_BUILD_FEATURES}" --release --all-features; \
  else \
  cargo chef cook --recipe-path recipe.json --features "${CARGO_BUILD_FEATURES}"; \
  fi && \
  mv target /lemmy/cooked-target

COPY . .

# Release build

RUN --mount=type=cache,id=lemmy-cargo-target-${TARGETPLATFORM},target=/lemmy/target,sharing=locked \
  cp -an /lemmy/cooked-target/. /lemmy/target/ && \
  if [ "${RUST_RELEASE_MODE}" = "release" ]; \
  then \
  cargo build --features "${CARGO_BUILD_FEATURES}" --release --all-features && \
  cp target/release/lemmy_server target/release/lemmy-discourse-import .; \
  else \
  cargo build --features "${CARGO_BUILD_FEATURES}" && \
  cp target/debug/lemmy_server target/debug/lemmy-discourse-import .; \
  fi

# Runner
FROM ${RUNNER_IMAGE} AS runner

# Add system packages that are needed: federation needs CA certificates, curl can be used for healthchecks
RUN apt update && apt install -y libssl-dev libpq-dev postgresql-client pigz ca-certificates curl git

COPY --from=builder --chmod=0755 /lemmy/lemmy_server /usr/local/bin
COPY --from=builder --chmod=0755 /lemmy/lemmy-discourse-import /usr/local/bin

LABEL org.opencontainers.image.authors="The LemmyMultisite Authors"
LABEL org.opencontainers.image.source="https://github.com/misaka4e21/LemmyMultisite"
LABEL org.opencontainers.image.licenses="AGPL-3.0-or-later"
LABEL org.opencontainers.image.description="A link aggregator and forum for the fediverse"

ARG UNAME
ARG GID
ARG UID

RUN groupadd -g ${GID} -o ${UNAME} && \
  useradd -m -u ${UID} -g ${GID} -o -s /bin/bash ${UNAME}
USER $UNAME

ENTRYPOINT ["lemmy_server"]
EXPOSE 8536
STOPSIGNAL SIGTERM
