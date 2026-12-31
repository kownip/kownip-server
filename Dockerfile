# syntax=docker/dockerfile:1

# The kownip image: moss (the server, with vod) and kow (the web app) on Debian,
# with the ffmpeg that transcoding needs. One data folder, /config.
#
#   docker build -t kownip .
#   docker run -p 23976:23976 -p 23976:23976/udp -v kownip-config:/config kownip
#
# moss is cross-compiled on the build host for each target platform, so a
# multi-platform build does not run the compiler under emulation.

# Keep RUST_VERSION equal to the channel in rust-toolchain.toml.
ARG RUST_VERSION=1.100.0
ARG NODE_VERSION=22
ARG DEBIAN=trixie
# 1 builds the bug reports for testers into moss and kow: for the dev images
# only. A release is built without it.
ARG KOWNIP_BUG_REPORTS=0

# --- kow: the web app, plain static files ------------------------------------
FROM --platform=$BUILDPLATFORM node:${NODE_VERSION}-${DEBIAN}-slim AS web
WORKDIR /src/kow
COPY kow/package.json kow/package-lock.json ./
COPY kow/apps/app/package.json apps/app/
COPY kow/packages/shared/package.json packages/shared/
RUN --mount=type=cache,target=/root/.npm npm ci --no-audit --no-fund
COPY kow/ ./
ARG KOWNIP_BUG_REPORTS
RUN KOWNIP_BUG_REPORTS="$KOWNIP_BUG_REPORTS" npm run build -w @kow/app

# --- moss: the server --------------------------------------------------------
# cargo-chef splits the build in two layers: the dependencies (rebuilt only
# when Cargo.lock or a manifest changes) and kownip's own crates. CI keeps the
# layers in the registry (:buildcache-<arch>), so a push rebuilds only the second one.
# No cache mounts here: a runner starts with none, and they would hide the
# cooked dependencies from the layer cache.
FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-slim-${DEBIAN} AS chef
ARG CARGO_CHEF_VERSION=0.1.78
RUN cargo install cargo-chef --locked --version "$CARGO_CHEF_VERSION"
WORKDIR /src

FROM chef AS planner
COPY --exclude=kow --exclude=docs --exclude=docker --exclude=.github --exclude=Dockerfile \
     --exclude=.dockerignore --exclude=*.md . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS moss
ARG BUILDARCH
ARG TARGETARCH
ARG DEBIAN_FRONTEND=noninteractive
# The Rust target; make for jemalloc's build; and a C cross compiler when the
# target differs from the build host (aws-lc-sys, jemalloc and the bundled
# SQLite are C).
RUN set -eu; \
    apt-get update; \
    apt-get install -y --no-install-recommends make; \
    case "$TARGETARCH" in \
      amd64) triple=x86_64-unknown-linux-gnu; gnu=x86_64-linux-gnu ;; \
      arm64) triple=aarch64-unknown-linux-gnu; gnu=aarch64-linux-gnu ;; \
      *) echo "unsupported TARGETARCH $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    echo "$triple" > /rust-target; \
    if [ "$TARGETARCH" != "$BUILDARCH" ]; then \
      apt-get install -y --no-install-recommends \
        "gcc-$(echo "$gnu" | tr _ -)" "libc6-dev-$TARGETARCH-cross"; \
      env_triple=$(echo "$triple" | tr 'a-z-' 'A-Z_'); \
      { echo "export CARGO_TARGET_${env_triple}_LINKER=$gnu-gcc"; \
        echo "export CC_$(echo "$triple" | tr - _)=$gnu-gcc"; \
        echo "export AR_$(echo "$triple" | tr - _)=$gnu-ar"; } > /cross-env; \
    else \
      : > /cross-env; \
    fi; \
    rm -rf /var/lib/apt/lists/*; \
    rustup target add "$triple"
COPY --from=planner /src/recipe.json recipe.json
# The [patch] crates are dependencies too, and the recipe does not carry them.
COPY vendor/ vendor/
RUN set -eu; . /cross-env; \
    cargo chef cook --release --locked --features fuse --bin moss \
      --target "$(cat /rust-target)" --recipe-path recipe.json
# Only what moss is built from: a change to kow, the docs or TODO.md leaves
# this layer cached.
COPY --exclude=kow --exclude=docs --exclude=docker --exclude=.github --exclude=Dockerfile \
     --exclude=.dockerignore --exclude=*.md . .
ARG KOWNIP_BUG_REPORTS
RUN set -eu; . /cross-env; triple=$(cat /rust-target); \
    features=fuse; \
    if [ "$KOWNIP_BUG_REPORTS" = 1 ]; then features=fuse,bug-reports; fi; \
    cargo build --release --locked --features "$features" --bin moss --target "$triple"; \
    install -D "target/$triple/release/moss" /out/moss

# --- runtime -----------------------------------------------------------------
FROM debian:${DEBIAN}-slim
ARG DEBIAN
ARG DEBIAN_FRONTEND=noninteractive
# jellyfin-ffmpeg: an ffmpeg built for media servers, with libzimg (zscale),
# tonemap, libx264, aac and the hardware encoders. The key in docker/ is the
# Jellyfin team's signing key, fingerprint
# 4918 AABC 486C A052 358D 778D 4902 3CD0 1DE2 1A7B.
ARG JELLYFIN_FFMPEG_VERSION=8.1.3-2
COPY docker/jellyfin-archive-key.asc /usr/share/keyrings/jellyfin.asc
RUN set -eu; \
    apt-get update; \
    apt-get install -y --no-install-recommends ca-certificates; \
    printf '%s\n' \
      'Types: deb' \
      'URIs: https://repo.jellyfin.org/debian' \
      "Suites: $DEBIAN" \
      'Components: main' \
      'Signed-By: /usr/share/keyrings/jellyfin.asc' \
      > /etc/apt/sources.list.d/jellyfin.sources; \
    apt-get update; \
    apt-get install -y --no-install-recommends \
      fuse3 tzdata \
      "jellyfin-ffmpeg8=${JELLYFIN_FFMPEG_VERSION}-${DEBIAN}"; \
    rm -rf /var/lib/apt/lists/*

COPY --from=moss /out/moss /usr/local/bin/moss
COPY --from=web /src/kow/dist/app /usr/share/kownip/app
COPY docker/entrypoint.sh /usr/local/bin/kownip-entrypoint

ENV KOWNIP_SERVER_HTTP_ADDR=0.0.0.0:23976 \
    KOWNIP_SERVER_DATA_DIR=/config \
    KOWNIP_SERVER_WEB_DIR=/usr/share/kownip/app \
    KOWNIP_TRANSCODE_FFMPEG_PATH=/usr/lib/jellyfin-ffmpeg/ffmpeg \
    HOME=/config

VOLUME /config
# TCP: the web app, the API and video. UDP: apps that search for this server.
EXPOSE 23976/tcp 23976/udp
ENTRYPOINT ["/usr/local/bin/kownip-entrypoint"]
CMD ["moss"]
