# The only way in: an internet-facing ALB in the public subnets.
#   /shell/ws        -> shell (when enabled)
#   mcp.<domain>     -> mcp   (when enabled)
#   everything else  -> api, which serves the console and forwards /identity
#                       and /analytics to their services.

locals {
  tags     = merge(var.tags, { Component = "edge" })
  manage   = var.route53_zone_id != ""
  mcp_host = "mcp.${var.domain_name}"
}

# --- Certificate ----------------------------------------------------------------

resource "aws_acm_certificate" "this" {
  count                     = var.certificate_arn == "" ? 1 : 0
  domain_name               = var.domain_name
  subject_alternative_names = var.enable_mcp ? [local.mcp_host] : []
  validation_method         = "DNS"
  tags                      = local.tags

  lifecycle {
    create_before_destroy = true

    precondition {
      condition     = local.manage
      error_message = "Set route53_zone_id so the certificate can be validated, or pass certificate_arn."
    }
  }
}

resource "aws_route53_record" "validation" {
  for_each = var.certificate_arn == "" && local.manage ? {
    for option in aws_acm_certificate.this[0].domain_validation_options : option.domain_name => {
      name   = option.resource_record_name
      record = option.resource_record_value
      type   = option.resource_record_type
    }
  } : {}

  zone_id         = var.route53_zone_id
  name            = each.value.name
  type            = each.value.type
  records         = [each.value.record]
  ttl             = 60
  allow_overwrite = true
}

resource "aws_acm_certificate_validation" "this" {
  count                   = var.certificate_arn == "" ? 1 : 0
  certificate_arn         = aws_acm_certificate.this[0].arn
  validation_record_fqdns = [for record in aws_route53_record.validation : record.fqdn]
}

locals {
  certificate_arn = var.certificate_arn != "" ? var.certificate_arn : aws_acm_certificate_validation.this[0].certificate_arn
}

# --- Load balancer -------------------------------------------------------------------

resource "aws_lb" "this" {
  name                       = var.name
  load_balancer_type         = "application"
  internal                   = false
  subnets                    = var.public_subnet_ids
  security_groups            = [var.alb_security_group_id]
  idle_timeout               = var.idle_timeout_seconds
  drop_invalid_header_fields = true
  enable_deletion_protection = var.deletion_protection
  tags                       = local.tags
}

resource "aws_lb_target_group" "api" {
  name                 = "${var.name}-api"
  vpc_id               = var.vpc_id
  port                 = 8080
  protocol             = "HTTP"
  target_type          = "ip"
  deregistration_delay = 30

  health_check {
    path                = "/healthz"
    matcher             = "200"
    interval            = 15
    healthy_threshold   = 2
    unhealthy_threshold = 3
  }

  tags = local.tags
}

resource "aws_lb_target_group" "shell" {
  count                = var.enable_shell ? 1 : 0
  name                 = "${var.name}-shell"
  vpc_id               = var.vpc_id
  port                 = 8083
  protocol             = "HTTP"
  target_type          = "ip"
  deregistration_delay = 30

  health_check {
    path    = "/healthz"
    matcher = "200"
  }

  tags = local.tags
}

resource "aws_lb_target_group" "mcp" {
  count                = var.enable_mcp ? 1 : 0
  name                 = "${var.name}-mcp"
  vpc_id               = var.vpc_id
  port                 = 8090
  protocol             = "HTTP"
  target_type          = "ip"
  deregistration_delay = 30

  health_check {
    path    = "/healthz"
    matcher = "200"
  }

  tags = local.tags
}

resource "aws_lb_listener" "http" {
  load_balancer_arn = aws_lb.this.arn
  port              = 80
  protocol          = "HTTP"

  default_action {
    type = "redirect"

    redirect {
      port        = "443"
      protocol    = "HTTPS"
      status_code = "HTTP_301"
    }
  }
}

resource "aws_lb_listener" "https" {
  load_balancer_arn = aws_lb.this.arn
  port              = 443
  protocol          = "HTTPS"
  ssl_policy        = "ELBSecurityPolicy-TLS13-1-2-2021-06"
  certificate_arn   = local.certificate_arn

  default_action {
    type             = "forward"
    target_group_arn = aws_lb_target_group.api.arn
  }
}

resource "aws_lb_listener_rule" "shell" {
  count        = var.enable_shell ? 1 : 0
  listener_arn = aws_lb_listener.https.arn
  priority     = 10

  action {
    type             = "forward"
    target_group_arn = aws_lb_target_group.shell[0].arn
  }

  condition {
    path_pattern {
      values = ["/shell/ws"]
    }
  }
}

resource "aws_lb_listener_rule" "mcp" {
  count        = var.enable_mcp ? 1 : 0
  listener_arn = aws_lb_listener.https.arn
  priority     = 20

  action {
    type             = "forward"
    target_group_arn = aws_lb_target_group.mcp[0].arn
  }

  condition {
    host_header {
      values = [local.mcp_host]
    }
  }
}

# --- DNS ------------------------------------------------------------------------------

resource "aws_route53_record" "app" {
  count   = local.manage ? 1 : 0
  zone_id = var.route53_zone_id
  name    = var.domain_name
  type    = "A"

  alias {
    name                   = aws_lb.this.dns_name
    zone_id                = aws_lb.this.zone_id
    evaluate_target_health = true
  }
}

resource "aws_route53_record" "mcp" {
  count   = local.manage && var.enable_mcp ? 1 : 0
  zone_id = var.route53_zone_id
  name    = local.mcp_host
  type    = "A"

  alias {
    name                   = aws_lb.this.dns_name
    zone_id                = aws_lb.this.zone_id
    evaluate_target_health = true
  }
}
