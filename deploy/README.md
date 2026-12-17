# Deployment

How to run Magentos beyond a laptop. Every target runs the same images and
reads the same environment variables; only the infrastructure around them
differs.

| Target | For | Status |
|---|---|---|
| [`aws/`](aws/README.md) | A managed deployment: Terraform, ECS Fargate, ALB, RDS | ready |
| `dev/` | One machine, on premises | planned |
| `docker/` | Production Compose on a host you run | planned |
| `kubernetes/` | A Helm chart | planned |

Local development stays in the repository's root `compose.yaml`
(docs/LOCAL_DEVELOPMENT.md).
