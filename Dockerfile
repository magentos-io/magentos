FROM rust:1.94-bookworm AS builder
WORKDIR /workspace
COPY . .
RUN cargo build --release --package magentos-api --package magentos-cli --package magentos-mcp --package magentos-worker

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

FROM debian:bookworm-slim AS api
LABEL io.magentos.component="api"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-api /usr/local/bin/magentos-api
USER magentos
EXPOSE 8080
ENTRYPOINT ["magentos-api"]
