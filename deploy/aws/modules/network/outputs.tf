output "vpc_id" {
  value = aws_vpc.this.id
}

output "vpc_cidr" {
  value = aws_vpc.this.cidr_block
}

output "public_subnet_ids" {
  value = aws_subnet.public[*].id
}

output "app_subnet_ids" {
  value = aws_subnet.app[*].id
}

output "data_subnet_ids" {
  value = aws_subnet.data[*].id
}

output "alb_security_group_id" {
  value = aws_security_group.alb.id
}

output "tasks_security_group_id" {
  value = aws_security_group.tasks.id
}

output "nat_public_ips" {
  description = "Addresses the tasks reach the internet from (allow-list them where needed)."
  value       = local.nat_gw ? aws_eip.nat[*].public_ip : (var.nat_mode == "instance" ? aws_instance.nat[*].public_ip : [])
}
