# The web shell, built and released on its own (see docs/SHELL.md): browser
# terminals running the command line, one program per session. It shares no
# image or build flag with the API; the API offers it at run time, with
# MAGENTOS_SHELL_ENABLED.
#
#   docker build -f docker/shell/Dockerfile -t magentos-shell .
FROM rust:1.94-bookworm AS builder
WORKDIR /workspace
COPY . .
RUN cargo build --release --locked --package magentos-shell --package magentos-cli

FROM debian:bookworm-slim
LABEL io.magentos.component="shell"
RUN apt-get update \
    && apt-get install --yes --no-install-recommends bash ca-certificates git jq less \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 magentos
COPY --from=builder /workspace/target/release/magentos-shell /usr/local/bin/magentos-shell
COPY --from=builder /workspace/target/release/magentos-cli /usr/local/bin/magentos
USER magentos
EXPOSE 8083
ENTRYPOINT ["magentos-shell"]
CMD ["--listen", "0.0.0.0:8083"]
