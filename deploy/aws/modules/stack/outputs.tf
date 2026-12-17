output "public_url" {
  value = module.edge.public_url
}

output "alb_dns_name" {
  description = "Create a CNAME or alias from the domain to this when route53_zone_id is empty."
  value       = module.edge.alb_dns_name
}

output "nat_public_ips" {
  description = "Source addresses of the tasks' outbound traffic."
  value       = module.network.nat_public_ips
}

output "cluster_name" {
  value = module.services.cluster_name
}

output "operator_token_parameter" {
  value = module.services.operator_token_parameter
}

output "operator_token" {
  value     = module.services.operator_token
  sensitive = true
}

output "log_groups" {
  value = module.services.log_groups
}

output "artifact_bucket" {
  value = module.data.artifact_bucket_name
}
