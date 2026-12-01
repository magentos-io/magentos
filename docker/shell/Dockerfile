# syntax=docker/dockerfile:1
# The web shell, built and released on its own (see docs/SHELL.md): browser
# terminals running the command line, one program per session. It shares no
# image or build flag with the API; the API offers it at run time, with
# MAGENTOS_SHELL_ENABLED.
#
#   docker build -f docker/shell/Dockerfile -t magentos-shell .
# The registry and `target/` live in BuildKit cache mounts, so a source change
# recompiles only the workspace crates. The `magentos-target` cache has the same
# id as the root Dockerfile's builder: the two share compiled dependencies. A
# cache mount is not part of the image, so the binaries are copied to /out in
# the same RUN.
FROM rust:1.94-bookworm AS builder
WORKDIR /workspace
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,id=magentos-target,target=/workspace/target \
    cargo build --release --locked --package magentos-shell --package magentos-cli \
    && mkdir /out \
    && cp target/release/magentos-shell target/release/magentos-cli /out/

FROM debian:bookworm-slim
LABEL io.magentos.component="shell"
RUN apt-get update \
    && apt-get install --yes --no-install-recommends bash ca-certificates git jq less \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 magentos
COPY --from=builder /out/magentos-shell /usr/local/bin/magentos-shell
COPY --from=builder /out/magentos-cli /usr/local/bin/magentos
USER magentos
EXPOSE 8083
ENTRYPOINT ["magentos-shell"]
CMD ["--listen", "0.0.0.0:8083"]
