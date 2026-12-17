output "public_url" {
  value = "https://${var.domain_name}"
}

output "alb_dns_name" {
  description = "Point the domain's CNAME or alias here when route53_zone_id is empty."
  value       = aws_lb.this.dns_name
}

output "api_target_group_arn" {
  value = aws_lb_target_group.api.arn
}

output "shell_target_group_arn" {
  value = var.enable_shell ? aws_lb_target_group.shell[0].arn : null
}

output "mcp_target_group_arn" {
  value = var.enable_mcp ? aws_lb_target_group.mcp[0].arn : null
}
