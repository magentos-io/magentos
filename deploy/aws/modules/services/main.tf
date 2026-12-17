# One ECS cluster on Fargate. Every service runs in the private app subnets
# and finds the others through Cloud Map (<service>.<name>.internal).

data "aws_region" "current" {}

locals {
  tags = merge(var.tags, { Component = "services" })

  namespace = "${var.name}.internal"
  host      = { for k in ["api", "identity", "analytics", "nats"] : k => "${k}.${local.namespace}" }

  enabled = concat(
    ["api", "identity", "worker", "nats"],
    var.enable_analytics ? ["analytics"] : [],
    var.enable_shell ? ["shell"] : [],
    var.enable_mcp ? ["mcp"] : [],
  )

  # Services other services call, so they get a DNS name.
  discoverable = [for k in local.enabled : k if contains(["api", "identity", "analytics", "nats"], k)]

  images = {
    for k in local.enabled : k => k == "nats" ? "nats:2.11-alpine" : "${var.image_prefix}/${k}:${var.image_tag}"
  }

  ports = {
    api       = 8080
    identity  = 8085
    analytics = 8086
    nats      = 4222
    shell     = 8083
    mcp       = 8090
    worker    = 0
  }

  load_balancer = {
    api   = var.api_target_group_arn
    shell = var.shell_target_group_arn
    mcp   = var.mcp_target_group_arn
  }

  default_size = { cpu = 256, memory = 512 }
  size = {
    for k in local.enabled : k => lookup(var.sizing, k, contains(["api", "shell"], k) ? { cpu = 512, memory = 1024 } : local.default_size)
  }

  count = {
    for k in local.enabled : k => k == "nats" ? 1 : lookup(var.desired_count, k, 1)
  }

  # The URL of a database on the instance, over TLS (RDS requires it).
  database_url = {
    for db, name in {
      api       = "magentos"
      identity  = "magentos_identity"
      analytics = "magentos_analytics"
    } : db => "postgres://${var.db_username}:${var.db_password}@${var.db_address}:${var.db_port}/${name}?sslmode=require"
  }

  nats_url = "nats://${local.host["nats"]}:4222"

  issuer = "${var.public_url}/identity"

  environment = {
    api = tomap(merge({
      MAGENTOS_BIND_ADDRESS         = "0.0.0.0:8080"
      MAGENTOS_SECRET_KEY_VERSION   = "v1"
      MAGENTOS_IDENTITY_URL         = "http://${local.host["identity"]}:8085"
      MAGENTOS_IDENTITY_ISSUER      = local.issuer
      MAGENTOS_GIT_MIRROR_DIR       = "/var/lib/magentos/git"
      MAGENTOS_SHELL_ENABLED        = tostring(var.enable_shell)
      MAGENTOS_CORS_ALLOWED_ORIGINS = var.public_url
      RUST_LOG                      = "magentos_api=info,tower_http=info"
      }, var.enable_analytics ? { MAGENTOS_ANALYTICS_URL = "http://${local.host["analytics"]}:8086" } : {}
    ))

    identity = tomap({
      MAGENTOS_IDENTITY_BIND_ADDRESS       = "0.0.0.0:8085"
      MAGENTOS_IDENTITY_SECRET_KEY_VERSION = "v1"
      MAGENTOS_IDENTITY_PUBLIC_URL         = var.public_url
      MAGENTOS_OPERATOR_TOKEN_RECOVERY     = "false"
      MAGENTOS_BOOTSTRAP_ADMIN_EMAILS      = var.bootstrap_admin_emails
      MAGENTOS_CONSOLE_URL                 = var.public_url
      MAGENTOS_NATS_URL                    = local.nats_url
      RUST_LOG                             = "magentos_identity=info,tower_http=info"
    })

    analytics = tomap({
      MAGENTOS_ANALYTICS_BIND_ADDRESS = "0.0.0.0:8086"
      MAGENTOS_IDENTITY_URL           = "http://${local.host["identity"]}:8085"
      MAGENTOS_IDENTITY_ISSUER        = local.issuer
      MAGENTOS_NATS_URL               = local.nats_url
      RUST_LOG                        = "magentos_analytics=info,tower_http=info"
    })

    worker = tomap({
      MAGENTOS_SECRET_KEY_VERSION = "v1"
      MAGENTOS_NATS_URL           = local.nats_url
      RUST_LOG                    = "magentos_worker=info"
    })

    nats = tomap({})

    shell = tomap({
      MAGENTOS_API_URL                    = "http://${local.host["api"]}:8080"
      MAGENTOS_SHELL_LISTEN               = "0.0.0.0:8083"
      MAGENTOS_SHELL_ALLOWED_ORIGINS      = var.public_url
      MAGENTOS_SHELL_MAX_SESSIONS         = "16"
      MAGENTOS_SHELL_IDLE_TIMEOUT_SECONDS = "1800"
    })

    mcp = tomap({
      MAGENTOS_API_URL           = "http://${local.host["api"]}:8080"
      MAGENTOS_MCP_ALLOWED_HOSTS = var.mcp_host
    })
  }

  secret_environment = {
    api       = tomap({ DATABASE_URL = aws_ssm_parameter.database_url["api"].arn, MAGENTOS_SECRET_KEY = aws_ssm_parameter.secret_key.arn })
    identity  = tomap({ DATABASE_URL = aws_ssm_parameter.database_url["identity"].arn, MAGENTOS_IDENTITY_SECRET_KEY = aws_ssm_parameter.identity_secret_key.arn, MAGENTOS_OPERATOR_TOKEN = aws_ssm_parameter.operator_token.arn })
    analytics = tomap({ DATABASE_URL = aws_ssm_parameter.database_url["analytics"].arn })
    worker    = tomap({ DATABASE_URL = aws_ssm_parameter.database_url["api"].arn, MAGENTOS_SECRET_KEY = aws_ssm_parameter.secret_key.arn })
    nats      = tomap({})
    shell     = tomap({})
    mcp       = tomap({})
  }

  commands = {
    nats = ["-js", "-sd", "/data", "-m", "8222"]
  }

  users = {
    nats = "1000"
  }

  # EFS volumes: service -> access point and where it is mounted.
  efs_mounts = {
    nats = { access_point = var.efs_access_point_nats, path = "/data" }
    api  = { access_point = var.efs_access_point_git, path = "/var/lib/magentos/git" }
  }

  # The shell runs read-only: its terminals need scratch space.
  scratch_mounts = {
    shell = ["/tmp", "/home/magentos"]
  }

  read_only = toset(["shell"])

  extra_secret_values = flatten([for k, m in var.extra_secret_arns : values(m)])
  ssm_arns = concat(
    [for p in aws_ssm_parameter.database_url : p.arn],
    [aws_ssm_parameter.secret_key.arn, aws_ssm_parameter.identity_secret_key.arn, aws_ssm_parameter.operator_token.arn],
    [for a in local.extra_secret_values : a if startswith(a, "arn:aws:ssm:")],
  )
  secretsmanager_arns = concat(
    [for a in local.extra_secret_values : a if startswith(a, "arn:aws:secretsmanager:")],
    var.registry_credentials_secret_arn != "" ? [var.registry_credentials_secret_arn] : [],
  )
}

# --- Secrets: generated once, kept in SSM Parameter Store ------------------------------------
# The values are in Terraform state too: keep the state in an encrypted bucket.
# MAGENTOS_SECRET_KEY must never change once data exists (it encrypts stored
# connection credentials), so treat this resource as permanent.

resource "random_id" "secret_key" {
  byte_length = 32
}

resource "random_id" "identity_secret_key" {
  byte_length = 32
}

resource "random_password" "operator_token" {
  length  = 48
  special = false
}

resource "aws_ssm_parameter" "secret_key" {
  name  = "/${var.name}/secret-key"
  type  = "SecureString"
  value = random_id.secret_key.b64_std
  tags  = local.tags
}

resource "aws_ssm_parameter" "identity_secret_key" {
  name  = "/${var.name}/identity-secret-key"
  type  = "SecureString"
  value = random_id.identity_secret_key.b64_std
  tags  = local.tags
}

resource "aws_ssm_parameter" "operator_token" {
  name  = "/${var.name}/operator-token"
  type  = "SecureString"
  value = random_password.operator_token.result
  tags  = local.tags
}

resource "aws_ssm_parameter" "database_url" {
  for_each = local.database_url
  name     = "/${var.name}/database-url/${each.key}"
  type     = "SecureString"
  value    = each.value
  tags     = local.tags
}

# --- Cluster ---------------------------------------------------------------------------------

resource "aws_ecs_cluster" "this" {
  name = var.name
  tags = local.tags

  setting {
    name  = "containerInsights"
    value = "disabled"
  }
}

resource "aws_ecs_cluster_capacity_providers" "this" {
  cluster_name       = aws_ecs_cluster.this.name
  capacity_providers = ["FARGATE", "FARGATE_SPOT"]
}

resource "aws_service_discovery_private_dns_namespace" "this" {
  name = local.namespace
  vpc  = data.aws_subnet.first.vpc_id
  tags = local.tags
}

data "aws_subnet" "first" {
  id = var.app_subnet_ids[0]
}

resource "aws_service_discovery_service" "this" {
  for_each = toset(local.discoverable)
  name     = each.key

  dns_config {
    namespace_id   = aws_service_discovery_private_dns_namespace.this.id
    routing_policy = "MULTIVALUE"

    dns_records {
      type = "A"
      ttl  = 10
    }
  }

  health_check_custom_config {}

  tags = local.tags
}

resource "aws_cloudwatch_log_group" "this" {
  for_each          = toset(local.enabled)
  name              = "/${var.name}/${each.key}"
  retention_in_days = var.log_retention_days
  tags              = local.tags
}

# --- IAM ---------------------------------------------------------------------------------------

data "aws_iam_policy_document" "tasks_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["ecs-tasks.amazonaws.com"]
    }
  }
}

resource "aws_iam_role" "execution" {
  name               = "${var.name}-execution"
  assume_role_policy = data.aws_iam_policy_document.tasks_assume.json
  tags               = local.tags
}

resource "aws_iam_role_policy_attachment" "execution" {
  role       = aws_iam_role.execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "execution_secrets" {
  statement {
    actions   = ["ssm:GetParameters"]
    resources = local.ssm_arns
  }

  dynamic "statement" {
    for_each = length(local.secretsmanager_arns) > 0 ? [1] : []
    content {
      actions   = ["secretsmanager:GetSecretValue"]
      resources = local.secretsmanager_arns
    }
  }
}

resource "aws_iam_role_policy" "execution_secrets" {
  name   = "read-secrets"
  role   = aws_iam_role.execution.id
  policy = data.aws_iam_policy_document.execution_secrets.json
}

resource "aws_iam_role" "task" {
  name               = "${var.name}-task"
  assume_role_policy = data.aws_iam_policy_document.tasks_assume.json
  tags               = local.tags
}

data "aws_iam_policy_document" "task" {
  count = var.artifact_bucket_arn == null ? 0 : 1

  statement {
    actions   = ["s3:GetObject", "s3:PutObject", "s3:DeleteObject"]
    resources = ["${var.artifact_bucket_arn}/*"]
  }

  statement {
    actions   = ["s3:ListBucket"]
    resources = [var.artifact_bucket_arn]
  }
}

resource "aws_iam_role_policy" "task" {
  count  = var.artifact_bucket_arn == null ? 0 : 1
  name   = "artifacts"
  role   = aws_iam_role.task.id
  policy = data.aws_iam_policy_document.task[0].json
}

# --- Tasks and services --------------------------------------------------------------------------

locals {
  container_definitions = {
    for k in local.enabled : k => jsonencode([merge(
      {
        name      = k
        image     = local.images[k]
        essential = true
        environment = [
          for n, v in merge(local.environment[k], lookup(var.extra_environment, k, {})) : { name = n, value = v }
        ]
        secrets = [
          for n, arn in merge(local.secret_environment[k], lookup(var.extra_secret_arns, k, {})) : { name = n, valueFrom = arn }
        ]
        logConfiguration = {
          logDriver = "awslogs"
          options = {
            awslogs-group         = aws_cloudwatch_log_group.this[k].name
            awslogs-region        = data.aws_region.current.name
            awslogs-stream-prefix = k
          }
        }
        readonlyRootFilesystem = contains(local.read_only, k)
        mountPoints = concat(
          contains(keys(local.efs_mounts), k) ? [{ sourceVolume = "efs", containerPath = local.efs_mounts[k].path, readOnly = false }] : [],
          [for i, path in lookup(local.scratch_mounts, k, []) : { sourceVolume = "scratch-${i}", containerPath = path, readOnly = false }],
        )
      },
      local.ports[k] > 0 ? { portMappings = [{ containerPort = local.ports[k], protocol = "tcp" }] } : {},
      contains(keys(local.commands), k) ? { command = local.commands[k] } : {},
      contains(keys(local.users), k) ? { user = local.users[k] } : {},
      var.registry_credentials_secret_arn != "" && k != "nats" ? { repositoryCredentials = { credentialsParameter = var.registry_credentials_secret_arn } } : {},
    )])
  }
}

resource "aws_ecs_task_definition" "this" {
  for_each = toset(local.enabled)

  family                   = "${var.name}-${each.key}"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.size[each.key].cpu
  memory                   = local.size[each.key].memory
  execution_role_arn       = aws_iam_role.execution.arn
  task_role_arn            = aws_iam_role.task.arn
  container_definitions    = local.container_definitions[each.key]

  runtime_platform {
    operating_system_family = "LINUX"
    cpu_architecture        = var.cpu_architecture
  }

  dynamic "volume" {
    for_each = contains(keys(local.efs_mounts), each.key) ? [local.efs_mounts[each.key]] : []
    content {
      name = "efs"

      efs_volume_configuration {
        file_system_id     = var.efs_id
        transit_encryption = "ENABLED"

        authorization_config {
          access_point_id = volume.value.access_point
          iam             = "DISABLED"
        }
      }
    }
  }

  dynamic "volume" {
    for_each = { for i, path in lookup(local.scratch_mounts, each.key, []) : "scratch-${i}" => path }
    content {
      name = volume.key
    }
  }

  tags = local.tags
}

resource "aws_ecs_service" "this" {
  for_each = toset(local.enabled)

  name            = each.key
  cluster         = aws_ecs_cluster.this.id
  task_definition = aws_ecs_task_definition.this[each.key].arn
  desired_count   = local.count[each.key]

  # NATS's store has one writer: stop the old task before starting the new.
  deployment_minimum_healthy_percent = each.key == "nats" ? 0 : 100
  deployment_maximum_percent         = each.key == "nats" ? 100 : 200

  health_check_grace_period_seconds = lookup(local.load_balancer, each.key, null) != null ? 60 : null

  capacity_provider_strategy {
    capacity_provider = each.key == "worker" && var.worker_spot ? "FARGATE_SPOT" : "FARGATE"
    weight            = 1
  }

  network_configuration {
    subnets          = var.app_subnet_ids
    security_groups  = [var.tasks_security_group_id]
    assign_public_ip = false
  }

  dynamic "load_balancer" {
    for_each = lookup(local.load_balancer, each.key, null) != null ? [1] : []
    content {
      target_group_arn = local.load_balancer[each.key]
      container_name   = each.key
      container_port   = local.ports[each.key]
    }
  }

  dynamic "service_registries" {
    for_each = contains(local.discoverable, each.key) ? [1] : []
    content {
      registry_arn = aws_service_discovery_service.this[each.key].arn
    }
  }

  deployment_circuit_breaker {
    enable   = true
    rollback = true
  }

  depends_on = [aws_ecs_cluster_capacity_providers.this]

  tags = local.tags
}
