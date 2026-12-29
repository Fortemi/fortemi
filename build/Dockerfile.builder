# Fortémi Builder Image
#
# Self-contained build environment for CI/CD. Contains all tools needed to
# build, test, lint, and package Fortémi.
#
# Usage:
#   docker build -f build/Dockerfile.builder -t fortemi-builder .
#   docker run -v $(pwd):/build -w /build fortemi-builder cargo test
#
# Registry:
#   ghcr.io/fortemi/fortemi-builder:latest

FROM node:24-bookworm-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202 AS node-runtime

FROM rust:1.92-bookworm@sha256:e90e846de4124376164ddfbaab4b0774c7bdeef5e738866295e5a90a34a307a2

# Build arguments
ARG RUST_VERSION=1.92.0
ARG SQLX_VERSION=0.8

# Labels
LABEL org.opencontainers.image.title="fortemi-builder"
LABEL org.opencontainers.image.description="Build environment for Fortémi CI/CD"
LABEL org.opencontainers.image.source="https://github.com/fortemi/fortemi"
LABEL org.opencontainers.image.vendor="fortemi"
LABEL matric.builder.rust-version="${RUST_VERSION}"
LABEL matric.builder.sqlx-version="${SQLX_VERSION}"

# Environment variables
ENV CARGO_TERM_COLOR=always
ENV CARGO_INCREMENTAL=0
ENV RUST_BACKTRACE=1
ENV RUSTFLAGS="-D warnings"

# Install system dependencies (excluding Docker CLI — installed separately below
# from locked Bookworm packages for a current client. Debian bookworm's
# docker.io ships CLI 20.10 / API 1.41 which is too old to talk to host daemons
# running Docker 25.0+ / API 1.44+. See issue #632.)
# HTTPS also avoids transparent HTTP proxies returning truncated InRelease files.
RUN sed -i 's|http://deb.debian.org|https://deb.debian.org|g; s|http://security.debian.org|https://security.debian.org|g' \
        /etc/apt/sources.list.d/debian.sources \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
    # Build essentials
    build-essential \
    pkg-config \
    libssl-dev \
    # Database
    libpq-dev \
    libatomic1 \
    postgresql-client \
    # Media processing (required by audio/video pipeline)
    ffmpeg \
    # Node.js for MCP server
    curl \
    gnupg \
    # Utilities
    git \
    jq \
    openssh-client \
    python3-jsonschema \
    rsync \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# Install Node.js LTS from the reviewed official image without adding another
# external apt repository to the trusted builder.
COPY --from=node-runtime /usr/local/bin/node /usr/local/bin/node
COPY --from=node-runtime /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && node --version \
    && node -e 'process.exit(Number(process.versions.node.split(".")[0]) >= 24 ? 0 : 1)'

# Pin Rust version and add components
RUN rustup default ${RUST_VERSION} \
    && rustup component add rustfmt clippy rust-src

# Install cargo tools (use --locked to pin dependency versions)
RUN cargo install sqlx-cli --version "~${SQLX_VERSION}" --no-default-features --features postgres,rustls --locked \
    && cargo install cargo-watch --locked \
    && cargo install cargo-llvm-cov --locked \
    && rm -rf /root/.cargo/registry /root/.cargo/git

# Bind the reviewed lock only for this layer. The runner supplies the daemon.
ARG TARGETARCH
ARG DOCKER_CLI_VERSION=5:29.9.3-1~debian.12~bookworm
ARG DOCKER_BUILDX_VERSION=0.38.1-1~debian.12~bookworm
RUN --mount=type=bind,source=docker/builder-packages.json,target=/builder-packages.json \
    set -eu; \
    echo "9c20b174145467eb85b782ba57bbe6e6c3f5d0b0b80ba41fadafec9851c69e82  /builder-packages.json" | sha256sum -c -; \
    case "$TARGETARCH" in amd64|arm64) ;; *) echo "Unsupported TARGETARCH: $TARGETARCH" >&2; exit 1 ;; esac; \
    test "$TARGETARCH" = "$(dpkg --print-architecture)"; \
    workdir="$(mktemp -d)"; \
    cd "$workdir"; \
    for package in docker-ce-cli docker-buildx-plugin; do \
        artifact="$(jq -ce --arg arch "$TARGETARCH" --arg pkg "$package" \
            '.artifacts | map(select(.architecture == $arch and .package == $pkg)) | select(length == 1) | .[0]' \
            /builder-packages.json)"; \
        url="$(echo "$artifact" | jq -er .url)"; \
        sha256="$(echo "$artifact" | jq -er .sha256)"; \
        version="$(echo "$artifact" | jq -er .version)"; \
        case "$package" in \
            docker-ce-cli) test "$version" = "$DOCKER_CLI_VERSION" ;; \
            docker-buildx-plugin) test "$version" = "$DOCKER_BUILDX_VERSION" ;; \
        esac; \
        curl -fsSL --proto '=https' --retry 3 "$url" -o "$package.deb"; \
        echo "$sha256  $package.deb" | sha256sum -c -; \
        test "$(dpkg-deb -f "$package.deb" Package)" = "$package"; \
        test "$(dpkg-deb -f "$package.deb" Version)" = "$version"; \
        test "$(dpkg-deb -f "$package.deb" Architecture)" = "$TARGETARCH"; \
    done; \
    dpkg -i docker-ce-cli.deb docker-buildx-plugin.deb; \
    install -d /usr/share/fortemi; \
    dpkg-query -W -f='${Package}\t${Version}\n' docker-ce-cli docker-buildx-plugin \
        > /usr/share/fortemi/builder-third-party-packages.tsv; \
    cd /; \
    rm -rf "$workdir"

# Create workspace directory
WORKDIR /build

# Copy entrypoint script
COPY build/scripts/entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

# Default command - shell for interactive use
ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
CMD ["bash"]
