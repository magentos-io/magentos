FROM rust:1.94-bookworm AS builder
WORKDIR /workspace
COPY . .
RUN cargo build --release --package magentos-api --package magentos-cli

FROM debian:bookworm-slim AS api
RUN useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-api /usr/local/bin/magentos-api
USER magentos
EXPOSE 8080
ENTRYPOINT ["magentos-api"]
