variable "region" {
  type    = string
  default = "eu-west-1"
}

variable "profile" {
  description = "minimal, standard, or ha (see modules/stack)."
  type        = string
  default     = "standard"
}

variable "domain_name" {
  type = string
}

variable "route53_zone_id" {
  type    = string
  default = ""
}

variable "certificate_arn" {
  type    = string
  default = ""
}

variable "alb_ingress_cidrs" {
  type    = list(string)
  default = ["0.0.0.0/0"]
}

variable "image_prefix" {
  type    = string
  default = "ghcr.io/magentos-io/magentos"
}

variable "image_tag" {
  type = string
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
