# Magentos on AWS (Terraform)

ECS Fargate behind an Application Load Balancer, in a VPC with three subnet
tiers. Everything is Terraform; the services are the same images as every other
deployment target.

```
internet ──443──▶ ALB ───────────────▶ tasks ───────────▶ PostgreSQL (RDS)
 (public subnets)   │  /shell/ws → shell   (private app      EFS (NATS, Git mirror)
                    │  mcp.<domain> → mcp   subnets)         (private data subnets,
                    └  everything else → api                  no internet route)
                                  │
                                  └─ NAT ─▶ GitHub, GHCR, AWS APIs
```

| Tier | Holds | Internet |
|---|---|---|
| public | ALB, NAT | in and out |
| app (private) | api, identity, analytics, worker, NATS, shell, mcp | out through the NAT only |
| data (private) | PostgreSQL, EFS | none |

Security groups chain: the internet reaches the ALB on 80/443; the ALB reaches
the task ports; tasks reach the database (5432) and EFS (2049); nothing else.
The API serves the web console and forwards `/identity` and `/analytics`, so
only it (plus the optional shell and MCP) sits behind the load balancer.

## Profiles

One variable, `profile`, picks how much to spend:

| | `minimal` | `standard` (default) | `ha` |
|---|---|---|---|
| NAT | one `t4g.nano` instance | one managed gateway | a gateway per zone |
| PostgreSQL | `db.t4g.micro` | `db.t4g.micro` | `db.t4g.small`, Multi-AZ |
| api / identity tasks | 1 / 1 | 1 / 1 | 2 / 2 |
| worker | Fargate Spot | Fargate Spot | Fargate |
| Deletion protection, final snapshot | no | no | yes |

The NAT is the largest fixed cost after the load balancer. A NAT instance
costs a few dollars a month but is a single point of failure that you patch;
the managed gateway costs roughly ten times more. Prices change: check the
[AWS pricing pages](https://aws.amazon.com/pricing/) for your region before
choosing. The free tier does not cover the ALB, the NAT, or (as far as we could
confirm) Fargate, so expect a bill from the first day.

## Deploy

You need Terraform 1.6 or newer, AWS credentials, a domain, and images
published to a registry (`image_tag` is a released version).

```bash
cd deploy/aws/envs/dev
cp terraform.tfvars.example terraform.tfvars   # edit it
cp backend.hcl.example backend.hcl             # your state bucket
terraform init -backend-config=backend.hcl
terraform plan
terraform apply
```

With `route53_zone_id` set, Terraform requests and validates the certificate and
creates the DNS records. Without it, pass `certificate_arn` (an ACM certificate
in the same region) and point the domain at the `alb_dns_name` output yourself.

Then sign in. Until an identity provider is configured (docs/IDENTITY.md), the
operator token is the credential:

```bash
aws ssm get-parameter --with-decryption --name "$(terraform output -raw operator_token_parameter)" \
  --query Parameter.Value --output text
```

## What it creates, and keeps

- **Secrets** (`/<name>/…` in SSM Parameter Store, SecureString): the root key,
  the identity service's root key, the operator token, and the three database
  URLs. They are generated once. **`MAGENTOS_SECRET_KEY` must never change**
  once data exists: it encrypts stored connection credentials. Do not taint or
  replace `random_id.secret_key`.
- **State holds these secrets** (and the database password). Keep it in an
  encrypted, versioned S3 bucket, as `backend.hcl.example` shows, with access
  limited to operators.
- **Migrations** run when each service starts; concurrent runs are serialized.
  The database user may create databases: identity and analytics create theirs.
- **Logs**: one CloudWatch log group per service (`log_groups` output).

## Limits to know

- **Images.** The services need images at `<image_prefix>/<service>:<image_tag>`
  for `api`, `worker`, `identity`, `analytics`, and optionally `shell` and
  `mcp`. For a private registry set `registry_credentials_secret_arn` (a Secrets
  Manager secret with `username` and `password`). Images are `X86_64`; set
  `cpu_architecture = "ARM64"` (cheaper) only once they are published for it.
- **NATS** is one task on EFS: JetStream's store has a single writer, so a
  deploy stops the old task before starting the new one, and events queue in
  the outbox meanwhile.
- **Sign-in providers.** The identity service reads its providers from a file
  (`MAGENTOS_IDENTITY_PROVIDERS_FILE`), which this stack does not mount yet:
  sign in with the operator token until it does. Other settings, such as the
  GitHub OAuth client, go through `extra_environment` and `extra_secret_arns`.
- **No autoscaling.** Task counts are set by the profile; raise them with
  `desired_count` in the services module if you need more.
- **One region, two zones.** The `ha` profile survives a zone failure, not a
  region failure.
- The S3 artifact bucket is created, but nothing in Magentos reads artifacts
  from S3 yet.

## Layout

```
modules/network   VPC, subnets, NAT, route tables, security groups
modules/data      RDS PostgreSQL, EFS, S3
modules/edge      ALB, listeners, certificate, DNS
modules/services  ECS cluster, tasks, Cloud Map, secrets, IAM, logs
modules/stack     all of the above, sized by `profile`
envs/dev          standard profile, state key magentos/dev
envs/prod         ha profile, state key magentos/prod
```

`terraform fmt -recursive -check` and `terraform validate` (in each env, after
`init -backend=false`) are what CI runs.
