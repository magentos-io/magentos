FROM rust:1.94-bookworm AS builder
WORKDIR /workspace
COPY . .
RUN cargo build --release --package magentos-api --package magentos-cli --package magentos-worker

# Listed before `api` so that a build without --target still produces the API.
FROM debian:bookworm-slim AS worker
LABEL io.magentos.component="worker"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-worker /usr/local/bin/magentos-worker
USER magentos
ENTRYPOINT ["magentos-worker"]

FROM debian:bookworm-slim AS api
LABEL io.magentos.component="api"
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-api /usr/local/bin/magentos-api
USER magentos
EXPOSE 8080
ENTRYPOINT ["magentos-api"]
