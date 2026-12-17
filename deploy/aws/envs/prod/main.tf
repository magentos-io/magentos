terraform {
  required_version = ">= 1.6"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = ">= 5.60, < 7.0"
    }
    random = {
      source  = "hashicorp/random"
      version = "~> 3.6"
    }
  }

  # Keep the state in an encrypted, versioned S3 bucket: it holds the root keys
  # and the database password. See backend.hcl.example, then
  #   terraform init -backend-config=backend.hcl
  backend "s3" {}
}

provider "aws" {
  region = var.region

  default_tags {
    tags = {
      Project     = "magentos"
      Environment = "prod"
      ManagedBy   = "terraform"
    }
  }
}

module "magentos" {
  source = "../../modules/stack"

  name                            = "magentos-prod"
  profile                         = var.profile
  domain_name                     = var.domain_name
  route53_zone_id                 = var.route53_zone_id
  certificate_arn                 = var.certificate_arn
  alb_ingress_cidrs               = var.alb_ingress_cidrs
  image_prefix                    = var.image_prefix
  image_tag                       = var.image_tag
  registry_credentials_secret_arn = var.registry_credentials_secret_arn
  cpu_architecture                = var.cpu_architecture
  enable_analytics                = var.enable_analytics
  enable_shell                    = var.enable_shell
  enable_mcp                      = var.enable_mcp
  bootstrap_admin_emails          = var.bootstrap_admin_emails
  extra_environment               = var.extra_environment
  extra_secret_arns               = var.extra_secret_arns
}

output "public_url" {
  value = module.magentos.public_url
}

output "alb_dns_name" {
  value = module.magentos.alb_dns_name
}

output "nat_public_ips" {
  value = module.magentos.nat_public_ips
}

output "operator_token_parameter" {
  value = module.magentos.operator_token_parameter
}

output "operator_token" {
  value     = module.magentos.operator_token
  sensitive = true
}

output "cluster_name" {
  value = module.magentos.cluster_name
}

output "log_groups" {
  value = module.magentos.log_groups
}
