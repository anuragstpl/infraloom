//! A Terraform starting point: resource stubs from the diagram, with unmapped parts listed as comments.
use crate::checks::{SUBNETS, VNETS};
use crate::model::{Node, Page};
use std::collections::{BTreeSet, HashSet};
use std::fmt::Write;

fn q(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace("${", "$${").replace("%{", "%%{"))
}
fn slug(s: &str) -> String {
    let t: String = s.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    t.split('-').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("-")
}

pub fn write(page: &Page) -> String {
    let (mut body, mut skipped, mut libs, mut vars) = (String::new(), vec![], BTreeSet::new(), BTreeSet::new());
    let tf = |n: &Node| {
        let s: String = n.id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        if s.starts_with(|c: char| c.is_ascii_digit()) { format!("r_{s}") } else { s }
    };
    let prop = |n: &Node, k: &str, d: &str| n.prop(k).unwrap_or(d).to_string();
    let net = |n: &Node| page.ancestor(n, VNETS).map(|v| format!("aws_vpc.{}.id", tf(v))).unwrap_or("null # TODO: VPC".into());
    let subnet = |n: &Node, t: &str| page.ancestor(n, SUBNETS).map(|v| format!("{t}.{}.id", tf(v))).unwrap_or("null # TODO: subnet".into());
    let mut rgs: HashSet<String> = HashSet::new();
    for n in page.nodes.iter() {
        let (id, name) = (tf(n), q(&n.label));
        let lib = n.kind.split('.').next().unwrap_or("");
        let (rg, loc) = match page.ancestor(n, &["azure.resource_group"]) {
            Some(g) => (format!("azurerm_resource_group.{}.name", tf(g)), format!("azurerm_resource_group.{}.location", tf(g))),
            None => ("var.resource_group_name".into(), "var.location".into()),
        };
        let mut need = |v: &'static str| {
            vars.insert(v);
            format!("var.{v}")
        };
        if lib == "azure" && rg.starts_with("var.") && !matches!(n.kind.as_str(), "azure.resource_group" | "azure.subscription" | "azure.cloud" | "azure.region" | "azure.az" | "azure.subnet") {
            need("resource_group_name");
            need("location");
        }
        let az = |t: &str, extra: String| format!("resource \"{t}\" \"{id}\" {{\n  name                = {}\n  resource_group_name = {rg}\n  location            = {loc}\n{extra}}}\n", q(&slug(&n.label)));
        let tags = format!("\n  tags = {{\n    Name = {name}\n  }}\n");
        let block = match n.kind.as_str() {
            "aws.vpc" => format!("resource \"aws_vpc\" \"{id}\" {{\n  cidr_block           = {}\n  enable_dns_support   = true\n  enable_dns_hostnames = true\n{tags}}}\n", q(&prop(n, "cidr", "10.0.0.0/16"))),
            "aws.public_subnet" | "aws.private_subnet" => {
                let zone = n.prop("zone").map(String::from).or_else(|| page.ancestor(n, &["aws.az"]).map(|a| a.prop("zone").unwrap_or(&a.label).to_string())).filter(|z| z.chars().filter(|c| *c == '-').count() == 2 && !z.contains(' '));
                format!(
                    "resource \"aws_subnet\" \"{id}\" {{\n  vpc_id                  = {}\n  cidr_block              = {}\n{}  map_public_ip_on_launch = {}\n{tags}}}\n",
                    net(n),
                    q(&prop(n, "cidr", "TODO")),
                    zone.map(|z| format!("  availability_zone       = {}\n", q(&z))).unwrap_or_default(),
                    n.kind == "aws.public_subnet"
                )
            }
            "aws.igw" => format!("resource \"aws_internet_gateway\" \"{id}\" {{\n  vpc_id = {}\n{tags}}}\n", net(n)),
            "aws.nat" => format!("resource \"aws_eip\" \"{id}\" {{\n  domain = \"vpc\"\n}}\n\nresource \"aws_nat_gateway\" \"{id}\" {{\n  allocation_id = aws_eip.{id}.id\n  subnet_id     = {}\n{tags}}}\n", subnet(n, "aws_subnet")),
            "aws.ec2" => format!("resource \"aws_instance\" \"{id}\" {{\n  ami           = {}\n  instance_type = {}\n  subnet_id     = {}\n\n  metadata_options {{\n    http_tokens = \"required\"\n  }}\n{tags}}}\n", n.prop("ami").map(q).unwrap_or_else(|| need("ami_id")), q(&prop(n, "instance_type", "t3.micro")), subnet(n, "aws_subnet")),
            "aws.alb" | "aws.nlb" => {
                let v = page.ancestor(n, VNETS).map(|v| v.id.clone());
                let internal = n.prop("scheme").is_some_and(|s| s.starts_with("internal"));
                let want = if internal { "aws.private_subnet" } else { "aws.public_subnet" };
                let s: Vec<String> = page.nodes.iter().filter(|s| s.kind == want && page.ancestor(s, VNETS).map(|x| x.id.clone()) == v).map(|s| format!("aws_subnet.{}.id", tf(s))).collect();
                format!("resource \"aws_lb\" \"{id}\" {{\n  name               = {}\n  load_balancer_type = \"{}\"\n  internal           = {internal}\n  subnets            = [{}]\n}}\n", q(&slug(&n.label)), if n.kind == "aws.alb" { "application" } else { "network" }, s.join(", "))
            }
            "aws.rds" => {
                let engine = prop(n, "engine", "postgres").split_whitespace().next().unwrap_or("postgres").to_lowercase();
                format!(
                    "resource \"aws_db_instance\" \"{id}\" {{\n  identifier                  = {}\n  engine                      = {}\n  instance_class              = {}\n  allocated_storage           = {}\n  multi_az                    = {}\n  storage_encrypted           = true\n  username                    = \"dbadmin\"\n  manage_master_user_password = true\n  skip_final_snapshot         = false\n  final_snapshot_identifier   = {}\n  # TODO: db_subnet_group_name and vpc_security_group_ids\n}}\n",
                    q(&slug(&n.label)), q(&engine), q(&prop(n, "instance_class", "db.t4g.medium")),
                    n.prop("storage").map(|s| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).filter(|s| !s.is_empty()).unwrap_or("50".into()),
                    n.prop("multi_az").is_some_and(|v| matches!(v.to_lowercase().as_str(), "true" | "yes")), q(&format!("{}-final", slug(&n.label)))
                )
            }
            "aws.s3" => format!("resource \"aws_s3_bucket\" \"{id}\" {{\n  bucket = {} # TODO: must be globally unique\n}}\n\nresource \"aws_s3_bucket_public_access_block\" \"{id}\" {{\n  bucket                  = aws_s3_bucket.{id}.id\n  block_public_acls       = true\n  block_public_policy     = true\n  ignore_public_acls      = true\n  restrict_public_buckets = true\n}}\n", q(&slug(&n.label))),
            "aws.sqs" => format!("resource \"aws_sqs_queue\" \"{id}\" {{\n  name = {}\n}}\n", q(&slug(&n.label))),
            "aws.sns" => format!("resource \"aws_sns_topic\" \"{id}\" {{\n  name = {}\n}}\n", q(&slug(&n.label))),
            "aws.dynamodb" => {
                let k = q(&prop(n, "partition_key", "id"));
                format!("resource \"aws_dynamodb_table\" \"{id}\" {{\n  name         = {}\n  billing_mode = \"PAY_PER_REQUEST\"\n  hash_key     = {k}\n\n  attribute {{\n    name = {k}\n    type = \"S\"\n  }}\n}}\n", q(&slug(&n.label)))
            }
            "aws.security_group" => format!("resource \"aws_security_group\" \"{id}\" {{\n  name   = {}\n  vpc_id = {}\n  # TODO: ingress and egress rules\n}}\n", q(&slug(&n.label)), net(n)),
            "aws.ecs" | "aws.ecs_cluster" => format!("resource \"aws_ecs_cluster\" \"{id}\" {{\n  name = {}\n}}\n", q(&slug(&n.label))),
            "aws.ecr" => format!("resource \"aws_ecr_repository\" \"{id}\" {{\n  name = {}\n}}\n", q(&slug(&n.label))),
            "aws.kms" => format!("resource \"aws_kms_key\" \"{id}\" {{\n  description         = {name}\n  enable_key_rotation = true\n}}\n"),
            "azure.resource_group" => {
                rgs.insert(id.clone());
                format!("resource \"azurerm_resource_group\" \"{id}\" {{\n  name     = {name}\n  location = {}\n}}\n", n.prop("location").map(q).unwrap_or_else(|| need("location")))
            }
            "azure.vnet" => {
                let c: Vec<String> = prop(n, "cidr", "10.0.0.0/16").split(',').map(|s| q(s.trim())).collect();
                az("azurerm_virtual_network", format!("  address_space       = [{}]\n", c.join(", ")))
            }
            "azure.subnet" => {
                let v = page.ancestor(n, VNETS);
                let c: Vec<String> = prop(n, "cidr", "TODO").split(',').map(|s| q(s.trim())).collect();
                if v.is_some() && rg.starts_with("var.") {
                    need("resource_group_name");
                }
                format!("resource \"azurerm_subnet\" \"{id}\" {{\n  name                 = {name}\n  resource_group_name  = {rg}\n  virtual_network_name = {}\n  address_prefixes     = [{}]\n}}\n", v.map(|v| format!("azurerm_virtual_network.{}.name", tf(v))).unwrap_or("null # TODO: virtual network".into()), c.join(", "))
            }
            "azure.nsg" => az("azurerm_network_security_group", "  # TODO: security_rule blocks\n".into()),
            "azure.route_table" => az("azurerm_route_table", String::new()),
            "azure.public_ip" => az("azurerm_public_ip", "  allocation_method   = \"Static\"\n  sku                 = \"Standard\"\n".into()),
            "azure.nat" => az("azurerm_nat_gateway", "  sku_name            = \"Standard\"\n".into()),
            "azure.log_analytics" => az("azurerm_log_analytics_workspace", "  sku                 = \"PerGB2018\"\n  retention_in_days   = 30\n".into()),
            "azure.key_vault" => {
                need("tenant_id");
                az("azurerm_key_vault", "  tenant_id           = var.tenant_id\n  sku_name            = \"standard\"\n  purge_protection_enabled = true\n".into())
            }
            "azure.service_bus" => az("azurerm_servicebus_namespace", format!("  sku                 = {}\n", q(&prop(n, "sku", "Standard")))),
            "azure.app_service_plan" => az("azurerm_service_plan", format!("  os_type             = \"Linux\"\n  sku_name            = {}\n", q(&prop(n, "sku", "P0v3")))),
            "azure.managed_identity" => az("azurerm_user_assigned_identity", String::new()),
            "azure.acr" => format!("resource \"azurerm_container_registry\" \"{id}\" {{\n  name                = {}\n  resource_group_name = {rg}\n  location            = {loc}\n  sku                 = {}\n}}\n", q(&slug(&n.label).replace('-', "")), q(&prop(n, "sku", "Standard"))),
            "azure.storage" => format!("resource \"azurerm_storage_account\" \"{id}\" {{\n  name                     = {}\n  resource_group_name      = {rg}\n  location                 = {loc}\n  account_tier             = \"Standard\"\n  account_replication_type = \"ZRS\"\n  min_tls_version          = \"TLS1_2\"\n}}\n", q(&slug(&n.label).replace('-', "").chars().take(24).collect::<String>())),
            "aws.region" | "aws.az" | "aws.cloud" | "aws.account" | "azure.subscription" | "azure.cloud" | "azure.region" | "azure.az" => continue,
            _ => {
                if matches!(lib, "aws" | "azure" | "gcp" | "oci" | "do" | "k8s") {
                    skipped.push(format!("#   {} ({})", n.label.replace('\n', " "), n.kind));
                }
                continue;
            }
        };
        libs.insert(if lib == "aws" { "aws" } else { "azurerm" });
        body.push_str(&block);
        body.push('\n');
    }
    let mut o = String::from("# Starting point generated by InfraLoom from a diagram.\n# Review every value, then run `terraform validate` and `terraform plan`.\n\nterraform {\n  required_providers {\n");
    for l in &libs {
        let _ = writeln!(o, "    {l} = {{\n      source = \"hashicorp/{l}\"\n    }}");
    }
    o.push_str("  }\n}\n\n");
    if libs.contains("azurerm") {
        vars.insert("subscription_id");
        o.push_str("provider \"azurerm\" {\n  features {}\n  subscription_id = var.subscription_id\n}\n\n");
    }
    if libs.contains("aws") {
        let region = page.nodes.iter().find(|n| n.kind == "aws.region").map(|n| n.prop("region").unwrap_or(&n.label).to_string()).filter(|r| r.contains('-') && !r.contains(' '));
        let r = region.map(|r| q(&r)).unwrap_or_else(|| {
            vars.insert("aws_region");
            "var.aws_region".into()
        });
        let _ = writeln!(o, "provider \"aws\" {{\n  region = {r}\n}}\n");
    }
    for v in &vars {
        let _ = writeln!(o, "variable \"{v}\" {{\n  type = string\n}}\n");
    }
    o.push_str(&body);
    if !skipped.is_empty() {
        let _ = writeln!(o, "# On the diagram but not generated:\n{}", skipped.join("\n"));
    }
    o
}
