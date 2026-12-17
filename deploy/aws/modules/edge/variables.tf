variable "name" {
  type = string
}

variable "vpc_id" {
  type = string
}

variable "public_subnet_ids" {
  type = list(string)
}

variable "alb_security_group_id" {
  type = string
}

variable "domain_name" {
  description = "The public name of the deployment, such as magentos.example.com."
  type        = string
}

variable "route53_zone_id" {
  description = "Hosted zone of the domain. When set, the certificate is requested and validated, and the DNS records are created. Leave empty to manage DNS yourself."
  type        = string
  default     = ""
}

variable "certificate_arn" {
  description = "An existing ACM certificate in this region, used instead of requesting one. Required when route53_zone_id is empty."
  type        = string
  default     = ""
}

variable "enable_shell" {
  description = "Route /shell/ws to the shell service."
  type        = bool
  default     = false
}

variable "enable_mcp" {
  description = "Route mcp.<domain_name> to the MCP service."
  type        = bool
  default     = false
}

variable "idle_timeout_seconds" {
  description = "How long a connection may stay silent. Server-sent events and the shell's WebSocket are long-lived."
  type        = number
  default     = 3600
}

variable "deletion_protection" {
  type    = bool
  default = false
}

variable "tags" {
  type    = map(string)
  default = {}
}
