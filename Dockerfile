# Build stage
# Version should match rust-toolchain.toml
FROM rust:1.100.1 AS builder

# Install build dependencies
RUN apt-get update && apt-get install -y \
    pkg-config \
    build-essential \
    nodejs \
    npm \
    && rm -rf /var/lib/apt/lists/*

# Create app directory
WORKDIR /app

# Compile the dependency tree against a stub crate.
#
# "Copy manifests first for better caching" only pays off if something builds
# between the manifest copy and the source copy. Nothing did, so every source
# edit invalidated the single `cargo build --release` layer and recompiled
# every dependency from scratch: 614s on amd64 and 555s on arm64 for the
# v0.6.3 merge, and a fresh multi-hundred-MB layer written to the build cache
# each time.
#
# The stubs keep this layer keyed on workspace manifests and Cargo.lock. The
# root build.rs is stubbed and the web crate's is left out: the web crate's
# shells out to npm, and its lib.rs is empty here so nothing yet references
# static/dist.
COPY Cargo.toml Cargo.lock ./
COPY crates/frame-query/Cargo.toml ./crates/frame-query/Cargo.toml
COPY crates/director/core/Cargo.toml ./crates/director/core/Cargo.toml
COPY crates/director/ffi/Cargo.toml ./crates/director/ffi/Cargo.toml
COPY crates/director/runtime/Cargo.toml ./crates/director/runtime/Cargo.toml
COPY crates/director/ledger/Cargo.toml ./crates/director/ledger/Cargo.toml
COPY crates/director/meta/Cargo.toml ./crates/director/meta/Cargo.toml
COPY crates/director/interop/Cargo.toml ./crates/director/interop/Cargo.toml
COPY crates/director/ts-planner/Cargo.toml ./crates/director/ts-planner/Cargo.toml
COPY crates/guard/api/Cargo.toml ./crates/guard/api/Cargo.toml
COPY crates/guard/auth/Cargo.toml ./crates/guard/auth/Cargo.toml
COPY crates/guard/core/Cargo.toml ./crates/guard/core/Cargo.toml
COPY crates/guard/quality/Cargo.toml ./crates/guard/quality/Cargo.toml
COPY crates/guard/workers/Cargo.toml ./crates/guard/workers/Cargo.toml
COPY crates/guard/backup/Cargo.toml ./crates/guard/backup/Cargo.toml
COPY crates/guard/studio-pictures/Cargo.toml ./crates/guard/studio-pictures/Cargo.toml
COPY crates/guard/frames/Cargo.toml ./crates/guard/frames/Cargo.toml
COPY crates/guard/sync/Cargo.toml ./crates/guard/sync/Cargo.toml
COPY crates/guard/import/Cargo.toml ./crates/guard/import/Cargo.toml
COPY crates/guard/installs/Cargo.toml ./crates/guard/installs/Cargo.toml
COPY crates/guard/mcp/Cargo.toml ./crates/guard/mcp/Cargo.toml
COPY crates/guard/fusion/Cargo.toml ./crates/guard/fusion/Cargo.toml
COPY crates/guard/finished-pictures/Cargo.toml ./crates/guard/finished-pictures/Cargo.toml
COPY crates/guard/mosaic/Cargo.toml ./crates/guard/mosaic/Cargo.toml
COPY crates/guard/server/Cargo.toml ./crates/guard/server/Cargo.toml
COPY crates/guard/settings/Cargo.toml ./crates/guard/settings/Cargo.toml
COPY crates/guard/web/Cargo.toml ./crates/guard/web/Cargo.toml
COPY crates/director/planner/Cargo.toml ./crates/director/planner/Cargo.toml
COPY crates/guard/stack-preview/Cargo.toml ./crates/guard/stack-preview/Cargo.toml
COPY crates/guard/calibration/Cargo.toml ./crates/guard/calibration/Cargo.toml
COPY crates/guard/catalog/Cargo.toml ./crates/guard/catalog/Cargo.toml
COPY crates/shared/psf-studio-core/Cargo.toml ./crates/shared/psf-studio-core/Cargo.toml
COPY crates/shared/psf-studio-scene/Cargo.toml ./crates/shared/psf-studio-scene/Cargo.toml
COPY crates/shared/psf-stacking/Cargo.toml ./crates/shared/psf-stacking/Cargo.toml
# A workspace member, so cargo reads its manifest; PSF Guard does not build it.
COPY crates/shared/psf-video-encoder/Cargo.toml ./crates/shared/psf-video-encoder/Cargo.toml
RUN mkdir -p src/bin crates/frame-query/src crates/director/core/src crates/director/ffi/src crates/director/runtime/src crates/director/ledger/src crates/director/meta/src crates/director/interop/src crates/director/ts-planner/src crates/guard/api/src crates/guard/auth/src crates/guard/core/src crates/guard/quality/src crates/guard/workers/src crates/guard/backup/src crates/guard/studio-pictures/src crates/guard/frames/src crates/guard/sync/src crates/guard/import/src crates/guard/installs/src crates/guard/mcp/src crates/guard/fusion/src crates/guard/finished-pictures/src crates/guard/mosaic/src crates/guard/server/src crates/guard/settings/src crates/guard/web/src crates/director/planner/src crates/guard/stack-preview/src crates/guard/calibration/src crates/guard/catalog/src crates/shared/psf-studio-core/src crates/shared/psf-studio-scene/src crates/shared/psf-stacking/src crates/shared/psf-video-encoder/src && \
    echo 'fn main() {}' > src/main.rs && \
    : > src/lib.rs && \
    : > crates/frame-query/src/lib.rs && \
    : > crates/director/core/src/lib.rs && \
    : > crates/director/ffi/src/lib.rs && \
    : > crates/director/runtime/src/lib.rs && \
    : > crates/director/ledger/src/lib.rs && \
    : > crates/director/meta/src/lib.rs && \
    : > crates/director/interop/src/lib.rs && \
    : > crates/director/ts-planner/src/lib.rs && \
    : > crates/guard/api/src/lib.rs && \
    : > crates/guard/auth/src/lib.rs && \
    : > crates/guard/core/src/lib.rs && \
    : > crates/guard/quality/src/lib.rs && \
    : > crates/guard/workers/src/lib.rs && \
    : > crates/guard/backup/src/lib.rs && \
    : > crates/guard/studio-pictures/src/lib.rs && \
    : > crates/guard/frames/src/lib.rs && \
    : > crates/guard/sync/src/lib.rs && \
    : > crates/guard/import/src/lib.rs && \
    : > crates/guard/installs/src/lib.rs && \
    : > crates/guard/mcp/src/lib.rs && \
    : > crates/guard/fusion/src/lib.rs && \
    : > crates/guard/finished-pictures/src/lib.rs && \
    : > crates/guard/mosaic/src/lib.rs && \
    : > crates/guard/server/src/lib.rs && \
    : > crates/guard/settings/src/lib.rs && \
    : > crates/guard/web/src/lib.rs && \
    : > crates/director/planner/src/lib.rs && \
    : > crates/guard/stack-preview/src/lib.rs && \
    : > crates/guard/calibration/src/lib.rs && \
    : > crates/guard/catalog/src/lib.rs && \
    : > crates/shared/psf-studio-core/src/lib.rs && \
    : > crates/shared/psf-studio-scene/src/lib.rs && \
    : > crates/shared/psf-stacking/src/lib.rs && \
    : > crates/shared/psf-video-encoder/src/lib.rs && \
    echo 'fn main() {}' > crates/director/runtime/src/main.rs && \
    echo 'fn main() {}' > src/bin/psf-guard-cli.rs && \
    echo 'fn main() {}' > build.rs && \
    cargo build --release --locked && \
    rm -rf src build.rs crates

# Copy source code. Only these layers move on an ordinary commit; the compiled
# dependencies above are reused.
COPY build.rs ./
COPY src ./src
COPY crates ./crates
COPY static ./static

# Mark the real sources as newer than the stub build before building for real.
#
# COPY preserves the host's mtimes, and cargo decides freshness by mtime. The
# stubs above were written inside the container, so their build is *newer*
# than the real sources that land on top of it: cargo concludes every
# workspace crate is already built, skips build.rs, never runs the frontend
# build, and the compile fails on the first item an empty stub lacks. Touching
# the copied sources makes cargo rebuild the workspace crates and run the
# build script again; every compiled dependency in target/ is left alone,
# which is the point of the layer above.
#
# This step used to delete the crates' fingerprints under
# target/release/.fingerprint. Cargo 1.100 stores them elsewhere, and touching
# the sources does not depend on where.
RUN find build.rs src crates -type f -exec touch {} + && \
    cargo build --release --locked

# Runtime stage - use trixie to match the build stage
FROM debian:trixie-slim

# Install runtime dependencies. curl serves the compose healthcheck.
# Xvfb and the Qt libraries support a host-mounted PixInsight installation.
# PixInsight.sh requests en_US.UTF-8 even on a headless server.
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl locales xvfb xauth \
    libxcb-cursor0 libxcb-icccm4 libxcb-image0 libxcb-keysyms1 \
    libxcb-randr0 libxcb-render0 libxcb-render-util0 libxcb-shape0 \
    libxcb-xfixes0 libxcb-xkb1 libxkbcommon0 libxkbcommon-x11-0 \
    libnspr4 libnss3 libdbus-1-3 libxcomposite1 libxdamage1 libxfixes3 \
    libxtst6 libfontconfig1 libegl1 libglib2.0-0t64 libopengl0 \
    && echo 'en_US.UTF-8 UTF-8' > /etc/locale.gen \
    && locale-gen \
    && rm -rf /var/lib/apt/lists/*

# Create non-root user
RUN useradd -m -u 1000 psfguard

# Copy binary from builder
COPY --from=builder /app/target/release/psf-guard /usr/local/bin/psf-guard

# Create directories for mounting
RUN mkdir -p /data /images && \
    chown -R psfguard:psfguard /data /images

# Keep everything the server writes on the /data volume, so a redeploy or an
# image update keeps it:
# - the database registry, browser users and Director store
#   (/data/config/psf-guard);
# - the cache of previews, plate solves, quality scans, stacks and masters
#   (/data/cache: the default ./cache, relative to this working directory);
# - Seiza catalogs the in-app installer downloads (/data/seiza).
ENV XDG_CONFIG_HOME=/data/config \
    XDG_DATA_HOME=/data/share \
    SEIZA_CATALOG_DIR=/data/seiza
WORKDIR /data

USER psfguard

# Expose the web server port
EXPOSE 3000

# Default volumes for database and images
VOLUME ["/data", "/images"]

# Default command to run the server
# Users can override with their own database and image paths
ENTRYPOINT ["/usr/local/bin/psf-guard"]
CMD ["server", "/data/database.sqlite", "/images"]
