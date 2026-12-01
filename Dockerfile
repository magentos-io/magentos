# syntax=docker/dockerfile:1
# The web console. Node only builds it: the API embeds web/dist and serves it.
FROM node:22-bookworm-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1.94-bookworm AS builder
WORKDIR /workspace
COPY . .
COPY --from=web /web/dist web/dist
# The registry and `target/` live in BuildKit cache mounts, so a source change
# recompiles only the workspace crates, not every dependency. A cache mount is
# not part of the image: the binaries are copied out to /out in the same RUN.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,id=magentos-target,target=/workspace/target \
    cargo build --release --package magentos-analytics --package magentos-api --package magentos-cli --package magentos-identity --package magentos-mcp --package magentos-worker --features magentos-api/console \
    && mkdir /out \
    && for bin in magentos-analytics magentos-api magentos-cli magentos-identity magentos-mcp magentos-worker; do \
         cp "target/release/$bin" /out/; \
       done

# Listed before `api` so that a build without --target still produces the API.
FROM debian:bookworm-slim AS worker
LABEL io.magentos.component="worker"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /out/magentos-worker /usr/local/bin/magentos-worker
USER magentos
ENTRYPOINT ["magentos-worker"]

# The identity service: sign-in, credentials, and the access tokens every
# other service verifies. Listed before `api`, like `worker`.
FROM debian:bookworm-slim AS identity
LABEL io.magentos.component="identity"
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 magentos
COPY --from=builder /out/magentos-identity /usr/local/bin/magentos-identity
USER magentos
EXPOSE 8085
ENTRYPOINT ["magentos-identity"]

# The analytics service: metrics and estimates, learned from events. Listed
# before `api`, like `worker`.
FROM debian:bookworm-slim AS analytics
LABEL io.magentos.component="analytics"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /out/magentos-analytics /usr/local/bin/magentos-analytics
USER magentos
EXPOSE 8086
ENTRYPOINT ["magentos-analytics"]

# The agent tools over Streamable HTTP. Listed before `api`, like `worker`, so
# that a build without --target still produces the API.
FROM debian:bookworm-slim AS mcp
LABEL io.magentos.component="mcp"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /out/magentos-mcp /usr/local/bin/magentos-mcp
USER magentos
EXPOSE 8090
ENTRYPOINT ["magentos-mcp"]
CMD ["--transport", "http", "--listen", "0.0.0.0:8090"]

# The command line client. Listed before `api`, like `worker`, so that a build
# without --target still produces the API.
FROM debian:bookworm-slim AS cli
LABEL io.magentos.component="cli"
RUN apt-get update     && apt-get install --yes --no-install-recommends ca-certificates git     && rm -rf /var/lib/apt/lists/*     && useradd --create-home --uid 10001 magentos
COPY --from=builder /out/magentos-cli /usr/local/bin/magentos-cli
USER magentos
ENTRYPOINT ["magentos-cli"]

# The web console on its own, for deployments that do not embed it in the API
# (the API's `console` feature). nginx forwards /v1 to the api service.
# Listed before `api`, like `worker`, so that a build without --target still
# produces the API.
FROM nginxinc/nginx-unprivileged:1.27-alpine AS web-server
LABEL io.magentos.component="web"
COPY web/docker/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=web /web/dist /usr/share/nginx/html
EXPOSE 8081

# Static Linux (musl, through zig) and Windows (mingw) builds of the command
# line client for the downloader: `cli` with the default features, `tui` with
# the terminal console and the runner, as released binaries are.
FROM rust:1.94-bookworm AS dist-builder
ARG ZIG_VERSION=0.13.0
ARG CARGO_ZIGBUILD_VERSION=0.19.8
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,id=magentos-cargo-install,target=/tmp/cargo-install \
    apt-get update \
    && apt-get install --yes --no-install-recommends gcc-mingw-w64-x86-64 xz-utils \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL "https://ziglang.org/download/${ZIG_VERSION}/zig-linux-$(uname -m)-${ZIG_VERSION}.tar.xz" \
       | tar -xJ -C /opt \
    && ln -s "/opt/zig-linux-$(uname -m)-${ZIG_VERSION}/zig" /usr/local/bin/zig \
    && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-gnu \
    && cargo install --locked cargo-zigbuild --version "${CARGO_ZIGBUILD_VERSION}" --target-dir /tmp/cargo-install
ENV CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
WORKDIR /workspace
COPY . .
# `target/` is a cache mount here too (its own id: the targets and features
# differ from the builder's); the artifacts are copied to /dist in the same RUN.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,id=magentos-dist-target,target=/workspace/target \
    set -eu; \
    for flavor in cli tui; do \
      features=""; \
      if [ "$flavor" = tui ]; then features="--features tui,runner"; fi; \
      for pair in x86_64-unknown-linux-musl:linux-x86_64 aarch64-unknown-linux-musl:linux-arm64 x86_64-pc-windows-gnu:windows-x86_64; do \
        target="${pair%%:*}"; platform="${pair#*:}"; ext=""; \
        case "$target" in \
          *windows*) ext=".exe"; cargo build --release --locked --package magentos-cli $features --target "$target" ;; \
          *) cargo zigbuild --release --locked --package magentos-cli $features --target "$target" ;; \
        esac; \
        out="/dist/downloads/$flavor/$platform"; \
        mkdir -p "$out"; \
        cp "target/$target/release/magentos-cli$ext" "$out/magentos$ext"; \
        (cd "$out" && sha256sum "magentos$ext" > "magentos$ext.sha256"); \
      done; \
    done; \
    sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1 > /dist/version

# Serves the command line client, with or without the terminal console, and
# the install scripts on :8082 (see docs/LOCAL_DEVELOPMENT.md). Listed before
# `api`, like `worker`, so that a build without --target still produces the API.
FROM nginxinc/nginx-unprivileged:1.27-alpine AS downloader
LABEL io.magentos.component="downloader"
COPY docker/downloader/nginx.conf /etc/nginx/conf.d/default.conf
COPY docker/downloader/index.html docker/downloader/install.sh docker/downloader/install.ps1 /usr/share/magentos/
COPY --from=dist-builder /dist /usr/share/magentos
EXPOSE 8082

FROM debian:bookworm-slim AS api
LABEL io.magentos.component="api"
# Git serves the Git proxy's mirrors (MAGENTOS_GIT_MIRROR_DIR); the directory
# is created here so a named volume mounted on it belongs to the API's user.
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 magentos \
    && install --directory --owner magentos --group magentos /var/lib/magentos/git
COPY --from=builder /out/magentos-api /usr/local/bin/magentos-api
USER magentos
EXPOSE 8080
ENTRYPOINT ["magentos-api"]
