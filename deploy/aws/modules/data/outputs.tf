output "db_address" {
  value = aws_db_instance.this.address
}

output "db_port" {
  value = aws_db_instance.this.port
}

output "db_username" {
  value = aws_db_instance.this.username
}

output "db_password" {
  value     = random_password.db.result
  sensitive = true
}

output "efs_id" {
  value = aws_efs_file_system.this.id
}

output "efs_access_point_nats" {
  value = aws_efs_access_point.nats.id
}

output "efs_access_point_git" {
  value = aws_efs_access_point.git.id
}

output "artifact_bucket_arn" {
  value = var.create_artifact_bucket ? aws_s3_bucket.artifacts[0].arn : null
}

output "artifact_bucket_name" {
  value = var.create_artifact_bucket ? aws_s3_bucket.artifacts[0].bucket : null
}
