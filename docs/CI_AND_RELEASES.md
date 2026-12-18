# CI and Releases

Everything runs in [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) with the built-in `GITHUB_TOKEN`; no extra secrets are required.

## What runs when

| Job | Pull request | Push to `main` | Purpose |
|---|---|---|---|
| Commit messages | yes | no | `commitlint` over the PR's commits |
| Format and clippy | yes | yes | `cargo fmt --check`, `cargo clippy -D warnings` for the workspace with every opt-in feature on |
| Default features | yes | yes | `cargo check` of `magentos-cli` and `magentos-api` without their opt-in features, which the other jobs turn on |
| Test (PostgreSQL) | yes | yes | `cargo test --workspace` with every opt-in feature on, against a PostgreSQL 17 service |
| Build | yes | yes | `cargo build --workspace --release --locked`, `docker compose config` |
| Docker image | yes | yes | Builds the `api` and `worker` images without pushing them |
| Release preview | same-repo PRs | no | `semantic-release --dry-run`; informational and non-blocking |
| Release | no | yes, after the jobs above pass | Runs `semantic-release` |
| Publish api image, Publish worker image | no | when a release was created | Push `ghcr.io/<owner>/<repo>/api` and `ghcr.io/<owner>/<repo>/worker`, each tagged `X.Y.Z`, `X.Y`, `latest` |
| Publish CLI | no | when a release was created | Attaches `magentos` binaries for Linux, macOS (arm64), and Windows, built with the `tui` console and the `runner`, to the GitHub release |

Rust is pinned to `1.94`, matching `rust-version` in `Cargo.toml` and the `Dockerfile`, so CI also verifies the minimum supported version.

The Compose validation step supplies a newly generated, process-local
`MAGENTOS_SECRET_KEY` and `MAGENTOS_OPERATOR_TOKEN`. It validates interpolation without committing or
requiring a deployment credential; no container is started with that key.

## Coverage

[`.github/workflows/coverage.yml`](../.github/workflows/coverage.yml) runs on every pull request and push to `main`, independently of the CI workflow:

- runs the whole workspace test suite (with PostgreSQL) under `cargo-llvm-cov`;
- prints the per-file summary in the job summary and uploads `lcov.info` plus an HTML report as the `coverage-report` artifact;
- fails when line coverage drops below `MIN_LINE_COVERAGE` (set in the workflow's `env`); raise it as coverage grows, never lower it to make a change pass;
- uploads to Codecov only if a `CODECOV_TOKEN` secret exists.

`main.rs` entry points and the in-crate `tests.rs` modules are excluded. Add `Line coverage` to the required checks if the threshold should gate merges.

Reproduce it locally (needs `rustup component add llvm-tools-preview` and `cargo install cargo-llvm-cov --locked`):

```bash
export DATABASE_URL='postgres://magentos:magentos@127.0.0.1:5432/magentos'
cargo llvm-cov --workspace --ignore-filename-regex '(/main\.rs|/tests\.rs)$' --html --open
```

On Windows, use `[/\\]` instead of `/` in the regex, because paths use backslashes.

## Versioning

Versions come from [Conventional Commits](https://www.conventionalcommits.org/), the same format required by `AGENTS.md`:

| Commit | Release |
|---|---|
| `fix(scope): ...`, `perf(scope): ...` | patch |
| `feat(scope): ...` | minor |
| `BREAKING CHANGE:` footer or `!` after the type | major |
| `docs`, `refactor`, `test`, `chore`, `ci`, `build` | no release |

`commitlint` (see `commitlint.config.cjs`) additionally requires a lower-case scope, a lower-case subject, and a header of at most 72 characters. Check your commits locally with:

```bash
npm ci
npx commitlint --from origin/main --to HEAD
```

When a release is created, `semantic-release`:

1. computes the next version and writes `CHANGELOG.md`;
2. runs `scripts/set-version.sh`, which updates `[workspace.package] version` in `Cargo.toml` and refreshes the workspace entries in `Cargo.lock`, so every crate shares the release version;
3. commits `Cargo.toml`, `Cargo.lock`, and `CHANGELOG.md` as `chore(release): X.Y.Z [skip ci]`, tags `vX.Y.Z`, and creates the GitHub release.

## One-time repository setup

- **Baseline tag.** With no tags, `semantic-release` publishes `1.0.0` first. To continue from the current `0.1.0` instead, tag the commit that has that version before the first release: `git tag v0.1.0 <commit> && git push origin v0.1.0`.
- **Workflow permissions.** Settings → Actions → General → Workflow permissions must allow read and write access.
- **Branch protection on `main`.** The release job pushes the release commit and tag to `main`. If `main` requires pull requests or status checks, allow GitHub Actions to bypass the rule, or the release will fail at the push step.
- **Required checks.** Mark `Format and clippy`, `Test (PostgreSQL)`, `Build`, `Docker image`, and `Commit messages` as required checks for pull requests.
- **Container registry.** The first push creates the package in GitHub Container Registry as private; change its visibility or link it to the repository in the package settings if needed.

## Running the checks locally

See [LOCAL_DEVELOPMENT.md](LOCAL_DEVELOPMENT.md#quality-checks). The tests need `DATABASE_URL` pointing at a PostgreSQL role that may create databases.
