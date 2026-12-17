variable "name" {
  description = "Prefix of every resource name; also the Cloud Map namespace (<name>.internal)."
  type        = string
}

variable "app_subnet_ids" {
  type = list(string)
}

variable "tasks_security_group_id" {
  type = string
}

variable "public_url" {
  description = "https://<domain>, as people and agents reach the deployment."
  type        = string
}

variable "mcp_host" {
  description = "Host name the MCP service answers to (mcp.<domain>)."
  type        = string
}

variable "image_prefix" {
  description = "Registry path of the images, such as ghcr.io/magentos-io/magentos; each service is <prefix>/<service>:<tag>."
  type        = string
}

variable "image_tag" {
  description = "Version of the images. Pin a release, not `latest`."
  type        = string
}

variable "registry_credentials_secret_arn" {
  description = "Secrets Manager secret ({\"username\",\"password\"}) to pull private images. Empty for public images."
  type        = string
  default     = ""
}

variable "cpu_architecture" {
  description = "X86_64, or ARM64 (about 20% cheaper) once the images are published for it."
  type        = string
  default     = "X86_64"

  validation {
    condition     = contains(["X86_64", "ARM64"], var.cpu_architecture)
    error_message = "cpu_architecture must be X86_64 or ARM64."
  }
}

# --- Data -------------------------------------------------------------------------

variable "db_address" {
  type = string
}

variable "db_port" {
  type = number
}

variable "db_username" {
  type = string
}

variable "db_password" {
  type      = string
  sensitive = true
}

variable "efs_id" {
  type = string
}

variable "efs_access_point_nats" {
  type = string
}

variable "efs_access_point_git" {
  type = string
}

variable "artifact_bucket_arn" {
  description = "Granted to the tasks when set."
  type        = string
  default     = null
}

# --- Edge --------------------------------------------------------------------------

variable "api_target_group_arn" {
  type = string
}

variable "shell_target_group_arn" {
  type    = string
  default = null
}

variable "mcp_target_group_arn" {
  type    = string
  default = null
}

# --- What runs ------------------------------------------------------------------------

variable "enable_analytics" {
  type    = bool
  default = true
}

variable "enable_shell" {
  type    = bool
  default = false
}

variable "enable_mcp" {
  type    = bool
  default = false
}

variable "desired_count" {
  description = "Tasks per service. NATS always runs one: JetStream's store is a single writer."
  type        = map(number)
  default     = {}
}

variable "sizing" {
  description = "Fargate cpu (units) and memory (MiB) per service, overriding the defaults."
  type        = map(object({ cpu = number, memory = number }))
  default     = {}
}

variable "worker_spot" {
  description = "Run the worker on Fargate Spot: it drains a durable outbox, so an interruption only delays it."
  type        = bool
  default     = true
}

variable "log_retention_days" {
  type    = number
  default = 14
}

variable "bootstrap_admin_emails" {
  description = "Comma-separated emails that become administrators when they first sign in."
  type        = string
  default     = ""
}

variable "extra_environment" {
  description = "More environment per service (api, identity, analytics, worker, shell, mcp), such as the GitHub OAuth client id."
  type        = map(map(string))
  default     = {}
}

variable "extra_secret_arns" {
  description = "More secrets per service: environment variable name to the ARN of an SSM parameter or Secrets Manager secret, such as MAGENTOS_OAUTH_GITHUB_CLIENT_SECRET."
  type        = map(map(string))
  default     = {}
}

variable "tags" {
  type    = map(string)
  default = {}
}
