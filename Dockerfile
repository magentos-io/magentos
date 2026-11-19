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
RUN cargo build --release --package magentos-api --package magentos-cli --package magentos-mcp --package magentos-worker --features magentos-api/console

# Listed before `api` so that a build without --target still produces the API.
FROM debian:bookworm-slim AS worker
LABEL io.magentos.component="worker"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-worker /usr/local/bin/magentos-worker
USER magentos
ENTRYPOINT ["magentos-worker"]

# The agent tools over Streamable HTTP. Listed before `api`, like `worker`, so
# that a build without --target still produces the API.
FROM debian:bookworm-slim AS mcp
LABEL io.magentos.component="mcp"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-mcp /usr/local/bin/magentos-mcp
USER magentos
EXPOSE 8090
ENTRYPOINT ["magentos-mcp"]
CMD ["--transport", "http", "--listen", "0.0.0.0:8090"]

# The command line client. Listed before `api`, like `worker`, so that a build
# without --target still produces the API.
FROM debian:bookworm-slim AS cli
LABEL io.magentos.component="cli"
RUN apt-get update     && apt-get install --yes --no-install-recommends ca-certificates git     && rm -rf /var/lib/apt/lists/*     && useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-cli /usr/local/bin/magentos-cli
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

FROM debian:bookworm-slim AS api
LABEL io.magentos.component="api"
# Git serves the Git proxy's mirrors (MAGENTOS_GIT_MIRROR_DIR); the directory
# is created here so a named volume mounted on it belongs to the API's user.
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 magentos \
    && install --directory --owner magentos --group magentos /var/lib/magentos/git
COPY --from=builder /workspace/target/release/magentos-api /usr/local/bin/magentos-api
USER magentos
EXPOSE 8080
ENTRYPOINT ["magentos-api"]
