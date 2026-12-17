output "cluster_name" {
  value = aws_ecs_cluster.this.name
}

output "service_names" {
  value = [for s in aws_ecs_service.this : s.name]
}

output "operator_token" {
  description = "Signs the first operator in, until an identity provider is configured (docs/IDENTITY.md)."
  value       = random_password.operator_token.result
  sensitive   = true
}

output "operator_token_parameter" {
  description = "Where the operator token lives, to read it without Terraform state."
  value       = aws_ssm_parameter.operator_token.name
}

output "log_groups" {
  value = { for k, g in aws_cloudwatch_log_group.this : k => g.name }
}
