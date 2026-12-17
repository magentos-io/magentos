variable "name" {
  description = "Prefix of every resource, such as magentos-dev."
  type        = string
}

variable "profile" {
  description = <<-EOT
    How much to spend. `minimal`: a NAT instance, a single database, one task
    each (lowest cost, no redundancy). `standard`: one NAT gateway, a single
    database, one task each. `ha`: a NAT gateway per zone, a Multi-AZ database,
    two api and identity tasks, deletion protection.
  EOT
  type        = string
  default     = "standard"

  validation {
    condition     = contains(["minimal", "standard", "ha"], var.profile)
    error_message = "profile must be minimal, standard, or ha."
  }
}

variable "domain_name" {
  description = "Public name of the deployment, such as magentos.example.com."
  type        = string
}

variable "route53_zone_id" {
  description = "Hosted zone of domain_name: certificate and DNS records are then managed here."
  type        = string
  default     = ""
}

variable "certificate_arn" {
  description = "An existing ACM certificate, when route53_zone_id is empty."
  type        = string
  default     = ""
}

variable "vpc_cidr" {
  type    = string
  default = "10.20.0.0/16"
}

variable "alb_ingress_cidrs" {
  description = "Who may reach the load balancer; narrow it for a private deployment."
  type        = list(string)
  default     = ["0.0.0.0/0"]
}

variable "image_prefix" {
  type    = string
  default = "ghcr.io/magentos-io/magentos"
}

variable "image_tag" {
  description = "Release of the images, such as 1.4.0."
  type        = string
}

variable "registry_credentials_secret_arn" {
  type    = string
  default = ""
}

variable "cpu_architecture" {
  type    = string
  default = "X86_64"
}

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

variable "bootstrap_admin_emails" {
  type    = string
  default = ""
}

variable "extra_environment" {
  type    = map(map(string))
  default = {}
}

variable "extra_secret_arns" {
  type    = map(map(string))
  default = {}
}

variable "tags" {
  type    = map(string)
  default = {}
}
