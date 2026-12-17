# The whole deployment, sized by `profile`. envs/* call this module.

locals {
  profiles = {
    minimal = {
      nat_mode           = "instance"
      db_instance_class  = "db.t4g.micro"
      db_multi_az        = false
      db_backup_days     = 3
      protect            = false
      api_tasks          = 1
      identity_tasks     = 1
      log_retention_days = 7
      worker_spot        = true
    }
    standard = {
      nat_mode           = "gateway_single"
      db_instance_class  = "db.t4g.micro"
      db_multi_az        = false
      db_backup_days     = 7
      protect            = false
      api_tasks          = 1
      identity_tasks     = 1
      log_retention_days = 14
      worker_spot        = true
    }
    ha = {
      nat_mode           = "gateway_per_az"
      db_instance_class  = "db.t4g.small"
      db_multi_az        = true
      db_backup_days     = 14
      protect            = true
      api_tasks          = 2
      identity_tasks     = 2
      log_retention_days = 30
      worker_spot        = false
    }
  }

  p = local.profiles[var.profile]

  tags = merge(var.tags, { Project = "magentos", Stack = var.name, Profile = var.profile })

  target_ports = concat([8080], var.enable_shell ? [8083] : [], var.enable_mcp ? [8090] : [])
}

module "network" {
  source = "../network"

  name              = var.name
  vpc_cidr          = var.vpc_cidr
  az_count          = 2
  nat_mode          = local.p.nat_mode
  alb_ingress_cidrs = var.alb_ingress_cidrs
  target_ports      = local.target_ports
  tags              = local.tags
}

module "data" {
  source = "../data"

  name                     = var.name
  vpc_id                   = module.network.vpc_id
  data_subnet_ids          = module.network.data_subnet_ids
  tasks_security_group_id  = module.network.tasks_security_group_id
  db_instance_class        = local.p.db_instance_class
  db_multi_az              = local.p.db_multi_az
  db_backup_retention_days = local.p.db_backup_days
  db_deletion_protection   = local.p.protect
  db_skip_final_snapshot   = !local.p.protect
  tags                     = local.tags
}

module "edge" {
  source = "../edge"

  name                  = var.name
  vpc_id                = module.network.vpc_id
  public_subnet_ids     = module.network.public_subnet_ids
  alb_security_group_id = module.network.alb_security_group_id
  domain_name           = var.domain_name
  route53_zone_id       = var.route53_zone_id
  certificate_arn       = var.certificate_arn
  enable_shell          = var.enable_shell
  enable_mcp            = var.enable_mcp
  deletion_protection   = local.p.protect
  tags                  = local.tags
}

module "services" {
  source = "../services"

  name                            = var.name
  app_subnet_ids                  = module.network.app_subnet_ids
  tasks_security_group_id         = module.network.tasks_security_group_id
  public_url                      = module.edge.public_url
  mcp_host                        = "mcp.${var.domain_name}"
  image_prefix                    = var.image_prefix
  image_tag                       = var.image_tag
  registry_credentials_secret_arn = var.registry_credentials_secret_arn
  cpu_architecture                = var.cpu_architecture

  db_address  = module.data.db_address
  db_port     = module.data.db_port
  db_username = module.data.db_username
  db_password = module.data.db_password

  efs_id                = module.data.efs_id
  efs_access_point_nats = module.data.efs_access_point_nats
  efs_access_point_git  = module.data.efs_access_point_git
  artifact_bucket_arn   = module.data.artifact_bucket_arn

  api_target_group_arn   = module.edge.api_target_group_arn
  shell_target_group_arn = module.edge.shell_target_group_arn
  mcp_target_group_arn   = module.edge.mcp_target_group_arn

  enable_analytics = var.enable_analytics
  enable_shell     = var.enable_shell
  enable_mcp       = var.enable_mcp

  desired_count = {
    api      = local.p.api_tasks
    identity = local.p.identity_tasks
  }
  worker_spot            = local.p.worker_spot
  log_retention_days     = local.p.log_retention_days
  bootstrap_admin_emails = var.bootstrap_admin_emails
  extra_environment      = var.extra_environment
  extra_secret_arns      = var.extra_secret_arns
  tags                   = local.tags

  depends_on = [module.data]
}
