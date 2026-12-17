variable "name" {
  description = "Prefix of every resource name."
  type        = string
}

variable "vpc_cidr" {
  description = "CIDR block of the VPC. Subnets are /24 blocks derived from it, so use a /16."
  type        = string
  default     = "10.20.0.0/16"
}

variable "az_count" {
  description = "How many availability zones the three subnet tiers span (2 or 3)."
  type        = number
  default     = 2

  validation {
    condition     = var.az_count >= 2 && var.az_count <= 3
    error_message = "az_count must be 2 or 3."
  }
}

variable "nat_mode" {
  description = <<-EOT
    How private subnets reach the internet (GitHub, GHCR, AWS APIs):
    `gateway_single` is one managed NAT gateway, `gateway_per_az` one per
    availability zone (survives a zone outage), `instance` a self-managed
    t4g.nano that costs a few dollars but is a single point of failure.
  EOT
  type        = string
  default     = "gateway_single"

  validation {
    condition     = contains(["gateway_single", "gateway_per_az", "instance"], var.nat_mode)
    error_message = "nat_mode must be gateway_single, gateway_per_az, or instance."
  }
}

variable "alb_ingress_cidrs" {
  description = "Who may reach the load balancer."
  type        = list(string)
  default     = ["0.0.0.0/0"]
}

variable "target_ports" {
  description = "Container ports the load balancer forwards to."
  type        = list(number)
  default     = [8080]
}

variable "flow_logs_retention_days" {
  description = "Retention of VPC flow logs; 0 turns them off (they cost money)."
  type        = number
  default     = 0
}

variable "tags" {
  description = "Tags added to every resource."
  type        = map(string)
  default     = {}
}
