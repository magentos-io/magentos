# AWS runs on Fargate behind an ALB, in three subnet tiers

Magentos needs a managed AWS deployment that costs little to leave running,
without pretending that its parts are all serverless functions.

## Decision

`deploy/aws` is Terraform. The services run on **ECS Fargate** behind an
**Application Load Balancer**, in private subnets, with PostgreSQL on **RDS**,
NATS JetStream on a Fargate task with **EFS**, and secrets in **SSM Parameter
Store**. The network has three tiers over two zones: public (the ALB and the
NAT), app (every task, out through the NAT only), and data (RDS and EFS, no route
to the internet). A `profile` variable (`minimal`, `standard`, `ha`) sizes the
NAT, the database, and the task counts, and `standard` is the default.

## Why

The change log and live attempts are server-sent events, and the web shell is a
WebSocket. NATS and the Git mirror need a disk. Those rule out the cheapest
serverless front doors for the whole system, and an ALB handles all of it with
one route table. Putting tasks in private subnets means nothing but the load
balancer is reachable; the price is a NAT, the largest fixed cost after the ALB,
so the profile lets a small environment use a cheap NAT instance and a
production one use a gateway per zone.

## Alternatives rejected

- **API Gateway and Lambda.** HTTP APIs time integrations out at thirty seconds
  and do not proxy WebSockets, which breaks live attempts and the shell. The
  services are long-running Axum processes, not handlers.
- **No load balancer** (a task with a public address, Caddy, and a DNS record
  kept current by a function, or a tunnel). Cheaper, but one task without
  zero-downtime deploys or a health-checked front door, and public addresses on
  tasks. Not chosen as the default; it could be added as a profile.
- **Tasks in public subnets, no NAT.** Saves the NAT but exposes every task to
  the internet at the network layer, held back only by security groups.
- **A managed NATS substitute.** AWS has no JetStream equivalent; changing the
  event bus is a different decision.

## Consequences

- A small environment still has a fixed bill (the ALB and NAT), and the AWS free
  tier does not cover them.
- NATS is one task: JetStream's store has one writer, so a deploy briefly stops
  it, and events wait in the outbox.
- The Terraform state holds the root keys and the database password: it must
  live in an encrypted bucket.
- Images must exist for the CPU architecture in use; they are built for
  `X86_64` today.
