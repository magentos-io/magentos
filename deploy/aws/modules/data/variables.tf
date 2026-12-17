variable "name" {
  type = string
}

variable "vpc_id" {
  type = string
}

variable "data_subnet_ids" {
  description = "Subnets without a route to the internet."
  type        = list(string)
}

variable "tasks_security_group_id" {
  description = "The only source allowed to reach PostgreSQL and EFS."
  type        = string
}

variable "db_instance_class" {
  type    = string
  default = "db.t4g.micro"
}

variable "db_allocated_storage_gb" {
  type    = number
  default = 20
}

variable "db_max_allocated_storage_gb" {
  description = "Storage autoscaling ceiling; 0 turns autoscaling off."
  type        = number
  default     = 100
}

variable "db_multi_az" {
  type    = bool
  default = false
}

variable "db_backup_retention_days" {
  type    = number
  default = 7
}

variable "db_deletion_protection" {
  type    = bool
  default = false
}

variable "db_skip_final_snapshot" {
  type    = bool
  default = true
}

variable "create_artifact_bucket" {
  description = "An S3 bucket for artifacts. Nothing reads artifacts from S3 yet."
  type        = bool
  default     = true
}

variable "tags" {
  type    = map(string)
  default = {}
}
