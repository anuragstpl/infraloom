//! Read-only inventory through the user's own `aws` / `az` CLI, conversion to a diagram, and drift comparison.
use crate::catalog;
use crate::checks::{SUBNETS, VNETS};
use crate::dsl::clean_id;
use crate::layout::{self, Direction};
use crate::model::{Arrow, Node, Page};
use eframe::egui::Pos2;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const CLOUD_ID: &str = "cloud_id";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cloud {
    Aws,
    Azure,
    Cpanel,
    Plesk,
}

impl Cloud {
    pub fn program(self) -> &'static str {
        match self {
            Cloud::Aws => "aws",
            Cloud::Azure => "az",
            Cloud::Cpanel | Cloud::Plesk => "",
        }
    }
    pub fn library(self) -> &'static str {
        match self {
            Cloud::Aws => "aws",
            Cloud::Azure => "azure",
            Cloud::Cpanel | Cloud::Plesk => "host",
        }
    }
}

/// Runs one CLI command and returns its JSON output.
pub trait Runner {
    fn run(&self, args: &[&str]) -> Result<Value, String>;
}

pub struct Cli {
    pub cloud: Cloud,
    /// AWS profile or Azure subscription; empty for the CLI's default.
    pub account: String,
    pub region: String,
}

/// Only listing commands ever leave this program.
pub fn read_only(args: &[&str]) -> bool {
    let verb = args.iter().take_while(|a| !a.starts_with('-')).last().copied().unwrap_or("");
    ["describe-", "list-", "get-"].iter().any(|p| verb.starts_with(p)) || matches!(verb, "list" | "show" | "list-profiles")
}

impl Runner for Cli {
    fn run(&self, args: &[&str]) -> Result<Value, String> {
        if !read_only(args) {
            return Err(format!("Refused to run a command that is not read-only: {}", args.join(" ")));
        }
        if self.cloud.program().is_empty() {
            return Err("Sign in to the hosting panel first.".into());
        }
        // On Windows the Azure CLI is a .cmd script; aws ships as an .exe.
        let mut last = String::new();
        for prog in if cfg!(windows) { vec![format!("{}.exe", self.cloud.program()), format!("{}.cmd", self.cloud.program())] } else { vec![self.cloud.program().to_string()] } {
            let mut c = Command::new(&prog);
            c.args(args).args(["--output", "json"]);
            match self.cloud {
                Cloud::Aws => {
                    c.env("AWS_PAGER", "");
                    if !self.account.is_empty() {
                        c.args(["--profile", &self.account]);
                    }
                    if !self.region.is_empty() {
                        c.args(["--region", &self.region]);
                    }
                }
                Cloud::Azure => {
                    c.arg("--only-show-errors");
                    if !self.account.is_empty() && args != ["account", "list"] {
                        c.args(["--subscription", &self.account]);
                    }
                }
                Cloud::Cpanel | Cloud::Plesk => {}
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000); // no console window
            }
            match c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    last = format!("The `{}` command was not found. Install the {} and make sure it is on your PATH, then restart InfraLoom.", self.cloud.program(), if self.cloud == Cloud::Aws { "AWS CLI" } else { "Azure CLI" });
                }
                Err(e) => return Err(e.to_string()),
                Ok(child) => return collect(child, Duration::from_secs(120)),
            }
        }
        Err(last)
    }
}

fn collect(mut child: std::process::Child, limit: Duration) -> Result<Value, String> {
    let (mut o, mut e) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let out = std::thread::spawn(move || {
        let mut v = vec![];
        let _ = o.read_to_end(&mut v);
        v
    });
    let err = std::thread::spawn(move || {
        let mut v = vec![];
        let _ = e.read_to_end(&mut v);
        v
    });
    let t = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if t.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("The command took too long and was stopped.".into());
            }
            None => std::thread::sleep(Duration::from_millis(40)),
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if !status.success() {
        let m = String::from_utf8_lossy(&err).trim().to_string();
        return Err(if m.is_empty() { format!("The command failed ({status}).") } else { m.chars().take(500).collect() });
    }
    let s = String::from_utf8_lossy(&out);
    if s.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&s).map_err(|e| format!("Unexpected output: {e}"))
}

#[derive(Clone, Debug, Default)]
pub struct Res {
    pub key: String,
    pub kind: &'static str,
    pub name: String,
    pub parent: Option<String>,
    pub props: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub account: String,
    pub items: Vec<Res>,
    pub links: Vec<(String, String, String)>,
    /// Kinds that were listed successfully; anything else cannot be judged missing.
    pub covered: HashSet<&'static str>,
    pub notes: Vec<String>,
}

impl Inventory {
    fn get(&self, key: &str) -> Option<&Res> {
        self.items.iter().find(|r| r.key == key)
    }
    pub fn add(&mut self, key: impl Into<String>, kind: &'static str, name: impl Into<String>, parent: Option<String>, props: &[(&str, String)]) {
        let key = key.into();
        if key.is_empty() || self.get(&key).is_some() {
            return;
        }
        let props = props.iter().filter(|p| !p.1.is_empty()).map(|p| (p.0.to_string(), p.1.clone())).collect();
        self.items.push(Res { key, kind, name: name.into(), parent, props });
    }
    /// Forget connectors to things that were not listed.
    pub fn trim_links(&mut self) {
        let keys: HashSet<String> = self.items.iter().map(|i| i.key.clone()).collect();
        self.links.retain(|l| keys.contains(&l.0) && keys.contains(&l.1));
    }
    pub fn link(&mut self, a: &str, b: &str, label: impl Into<String>) {
        if a != b && !self.links.iter().any(|l| l.0 == a && l.1 == b) {
            self.links.push((a.into(), b.into(), label.into()));
        }
    }
}

fn st(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        o => o.to_string(),
    }
}
fn arr<'a>(v: &'a Value) -> impl Iterator<Item = &'a Value> {
    v.as_array().into_iter().flatten()
}
fn tail(s: &str) -> String {
    s.rsplit(['/', ':']).next().unwrap_or(s).to_string()
}
fn tag_name(v: &Value, fallback: &str) -> String {
    arr(&v["Tags"]).find(|t| t["Key"] == "Name").map(|t| st(&t["Value"])).filter(|s| !s.is_empty()).unwrap_or_else(|| fallback.into())
}

pub fn accounts(cloud: Cloud) -> Result<Vec<(String, String)>, String> {
    let cli = Cli { cloud, account: String::new(), region: String::new() };
    match cloud {
        Cloud::Cpanel | Cloud::Plesk => Ok(vec![]),
        Cloud::Azure => {
            let v = cli.run(&["account", "list"])?;
            let list: Vec<_> = arr(&v).map(|a| (st(&a["id"]), st(&a["name"]))).collect();
            if list.is_empty() { Err("No subscriptions found. Run `az login` in a terminal first.".into()) } else { Ok(list) }
        }
        Cloud::Aws => {
            // `list-profiles` prints plain text, so read the shared files instead.
            let home = directories::BaseDirs::new().map(|d| d.home_dir().join(".aws")).ok_or("No home folder")?;
            let file = |var: &str, name: &str| std::env::var_os(var).map(Into::into).unwrap_or_else(|| home.join(name));
            let mut out: Vec<(String, String)> = vec![];
            for f in [file("AWS_CONFIG_FILE", "config"), file("AWS_SHARED_CREDENTIALS_FILE", "credentials")] {
                // Only section headers are read; keys in the file are ignored.
                for l in std::fs::read_to_string(f).unwrap_or_default().lines() {
                    if let Some(n) = l.trim().strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                        let n = n.trim_start_matches("profile ").trim().to_string();
                        if !n.starts_with("sso-session") && !n.starts_with("services ") && !out.iter().any(|o| o.0 == n) {
                            out.push((n.clone(), n));
                        }
                    }
                }
            }
            if out.is_empty() { Err("No AWS profiles found. Run `aws configure` or `aws configure sso` first.".into()) } else { Ok(out) }
        }
    }
}

type Progress<'a> = &'a dyn Fn(&str);

pub fn scan(cloud: Cloud, r: &dyn Runner, region: &str, progress: Progress) -> Result<Inventory, String> {
    match cloud {
        Cloud::Aws => scan_aws(r, region, progress),
        Cloud::Azure => scan_azure(r, region, progress),
        Cloud::Cpanel | Cloud::Plesk => Err("Hosting panels are read by the hosting module.".into()),
    }
}

fn scan_aws(r: &dyn Runner, region: &str, progress: Progress) -> Result<Inventory, String> {
    let mut inv = Inventory::default();
    progress("Checking credentials");
    let who = r.run(&["sts", "get-caller-identity"])?;
    inv.account = st(&who["Account"]);
    let mut get = |inv: &mut Inventory, what: &str, kinds: &[&'static str], args: &[&str]| -> Value {
        progress(what);
        match r.run(args) {
            Ok(v) => {
                inv.covered.extend(kinds);
                v
            }
            Err(e) => {
                inv.notes.push(format!("{what}: {}", e.lines().last().unwrap_or("failed").trim()));
                Value::Null
            }
        }
    };
    let get = &mut get;
    // With no region given the CLI picks one; find out which, because some ids are built from it.
    let mut region = region.to_string();
    if region.is_empty() {
        let v = get(&mut inv, "Region", &[], &["ec2", "describe-availability-zones"]);
        region = st(&v["AvailabilityZones"][0]["RegionName"]);
    }
    let region = region.as_str();
    let reg = format!("region:{region}");
    inv.add(&reg, "aws.region", if region.is_empty() { "Default region" } else { region }, None, &[]);
    let root = Some(reg.clone());

    let v = get(&mut inv, "VPCs", &["aws.vpc"], &["ec2", "describe-vpcs"]);
    for x in arr(&v["Vpcs"]) {
        let id = st(&x["VpcId"]);
        inv.add(&id, "aws.vpc", tag_name(x, &id), root.clone(), &[("cidr", st(&x["CidrBlock"]))]);
    }
    // A subnet is public when its route table (its own, or the VPC's main one) sends 0.0.0.0/0 to an internet gateway.
    let rt = get(&mut inv, "Route tables", &[], &["ec2", "describe-route-tables"]);
    let (mut own, mut main): (HashMap<String, bool>, HashMap<String, bool>) = Default::default();
    for t in arr(&rt["RouteTables"]) {
        let public = arr(&t["Routes"]).any(|x| x["DestinationCidrBlock"] == "0.0.0.0/0" && st(&x["GatewayId"]).starts_with("igw-"));
        for a in arr(&t["Associations"]) {
            if a["Main"] == true {
                main.insert(st(&t["VpcId"]), public);
            }
            own.insert(st(&a["SubnetId"]), public);
        }
    }
    let v = get(&mut inv, "Subnets", &["aws.public_subnet", "aws.private_subnet"], &["ec2", "describe-subnets"]);
    for x in arr(&v["Subnets"]) {
        let (id, vpc, az) = (st(&x["SubnetId"]), st(&x["VpcId"]), st(&x["AvailabilityZone"]));
        let zone = format!("{vpc}/{az}");
        inv.add(&zone, "aws.az", &az, Some(vpc.clone()), &[]);
        let public = own.get(&id).or(main.get(&vpc)).copied().unwrap_or(false);
        inv.add(&id, if public { "aws.public_subnet" } else { "aws.private_subnet" }, tag_name(x, &id), Some(zone), &[("cidr", st(&x["CidrBlock"]))]);
    }
    let v = get(&mut inv, "Internet gateways", &["aws.igw"], &["ec2", "describe-internet-gateways"]);
    for x in arr(&v["InternetGateways"]) {
        let id = st(&x["InternetGatewayId"]);
        let vpc = arr(&x["Attachments"]).next().map(|a| st(&a["VpcId"]));
        inv.add(&id, "aws.igw", tag_name(x, "Internet Gateway"), vpc.or(root.clone()), &[]);
    }
    let v = get(&mut inv, "NAT gateways", &["aws.nat"], &["ec2", "describe-nat-gateways"]);
    for x in arr(&v["NatGateways"]).filter(|x| x["State"] != "deleted") {
        let id = st(&x["NatGatewayId"]);
        inv.add(&id, "aws.nat", tag_name(x, "NAT Gateway"), Some(st(&x["SubnetId"])), &[("elastic_ip", st(&x["NatGatewayAddresses"][0]["PublicIp"]))]);
    }
    let mut groups: HashMap<String, Vec<String>> = HashMap::new(); // security group -> resources
    let v = get(&mut inv, "EC2 instances", &["aws.ec2"], &["ec2", "describe-instances"]);
    for x in arr(&v["Reservations"]).flat_map(|x| arr(&x["Instances"])).filter(|x| x["State"]["Name"] != "terminated") {
        let id = st(&x["InstanceId"]);
        inv.add(&id, "aws.ec2", tag_name(x, &id), Some(st(&x["SubnetId"])), &[("instance_type", st(&x["InstanceType"])), ("private_ip", st(&x["PrivateIpAddress"]))]);
        for g in arr(&x["SecurityGroups"]) {
            groups.entry(st(&g["GroupId"])).or_default().push(id.clone());
        }
    }
    let v = get(&mut inv, "Load balancers", &["aws.alb", "aws.nlb"], &["elbv2", "describe-load-balancers"]);
    for x in arr(&v["LoadBalancers"]) {
        let (id, vpc) = (st(&x["LoadBalancerArn"]), st(&x["VpcId"]));
        inv.add(&id, if x["Type"] == "network" { "aws.nlb" } else { "aws.alb" }, st(&x["LoadBalancerName"]), Some(vpc.clone()), &[("scheme", st(&x["Scheme"])), ("dns", st(&x["DNSName"]))]);
        if x["Scheme"] == "internet-facing" {
            let igw = inv.items.iter().find(|i| i.kind == "aws.igw" && i.parent.as_ref() == Some(&vpc)).map(|i| i.key.clone());
            if let Some(g) = igw {
                inv.link(&g, &id, "");
            }
        }
        for g in arr(&x["SecurityGroups"]) {
            groups.entry(st(g)).or_default().push(id.clone());
        }
    }
    let v = get(&mut inv, "Target groups", &[], &["elbv2", "describe-target-groups"]);
    for x in arr(&v["TargetGroups"]).take(60).filter(|x| x["LoadBalancerArns"][0].is_string()) {
        let arn = st(&x["TargetGroupArn"]);
        let h = get(&mut inv, "Target health", &[], &["elbv2", "describe-target-health", "--target-group-arn", &arn]);
        for t in arr(&h["TargetHealthDescriptions"]) {
            let id = st(&t["Target"]["Id"]);
            let hit = inv.items.iter().find(|i| i.key == id || i.props.get("private_ip") == Some(&id)).map(|i| i.key.clone());
            if let Some(k) = hit {
                for lb in arr(&x["LoadBalancerArns"]) {
                    inv.link(&st(lb), &k, format!("{} {}", st(&x["Protocol"]), st(&t["Target"]["Port"])));
                }
            }
        }
    }
    let v = get(&mut inv, "RDS databases", &["aws.rds"], &["rds", "describe-db-instances"]);
    for x in arr(&v["DBInstances"]) {
        let id = st(&x["DBInstanceArn"]);
        inv.add(&id, "aws.rds", st(&x["DBInstanceIdentifier"]), Some(st(&x["DBSubnetGroup"]["VpcId"])).filter(|s| !s.is_empty()).or(root.clone()), &[
            ("engine", format!("{} {}", st(&x["Engine"]), st(&x["EngineVersion"]))),
            ("instance_class", st(&x["DBInstanceClass"])),
            ("multi_az", st(&x["MultiAZ"])),
            ("encrypted", st(&x["StorageEncrypted"])),
        ]);
        for g in arr(&x["VpcSecurityGroups"]) {
            groups.entry(st(&g["VpcSecurityGroupId"])).or_default().push(id.clone());
        }
    }
    let v = get(&mut inv, "ElastiCache", &["aws.elasticache"], &["elasticache", "describe-cache-clusters"]);
    for x in arr(&v["CacheClusters"]) {
        let id = st(&x["ARN"]);
        inv.add(&id, "aws.elasticache", st(&x["CacheClusterId"]), root.clone(), &[("engine", st(&x["Engine"])), ("node_type", st(&x["CacheNodeType"]))]);
        for g in arr(&x["SecurityGroups"]) {
            groups.entry(st(&g["SecurityGroupId"])).or_default().push(id.clone());
        }
    }
    let v = get(&mut inv, "Lambda functions", &["aws.lambda"], &["lambda", "list-functions"]);
    for x in arr(&v["Functions"]) {
        let id = st(&x["FunctionArn"]);
        let vpc = st(&x["VpcConfig"]["VpcId"]);
        inv.add(&id, "aws.lambda", st(&x["FunctionName"]), if vpc.is_empty() { root.clone() } else { Some(vpc) }, &[("runtime", st(&x["Runtime"])), ("memory", st(&x["MemorySize"]))]);
        for g in arr(&x["VpcConfig"]["SecurityGroupIds"]) {
            groups.entry(st(g)).or_default().push(id.clone());
        }
    }
    let v = get(&mut inv, "SQS queues", &["aws.sqs"], &["sqs", "list-queues"]);
    for x in arr(&v["QueueUrls"]) {
        let u = st(x);
        let arn = format!("arn:aws:sqs:{region}:{}:{}", inv.account, tail(&u));
        inv.add(arn, "aws.sqs", tail(&u), root.clone(), &[]);
    }
    let v = get(&mut inv, "SNS topics", &["aws.sns"], &["sns", "list-topics"]);
    for x in arr(&v["Topics"]) {
        let id = st(&x["TopicArn"]);
        inv.add(&id, "aws.sns", tail(&id), root.clone(), &[]);
    }
    let v = get(&mut inv, "DynamoDB tables", &["aws.dynamodb"], &["dynamodb", "list-tables"]);
    for x in arr(&v["TableNames"]) {
        inv.add(format!("arn:aws:dynamodb:{region}:{}:table/{}", inv.account, st(x)), "aws.dynamodb", st(x), root.clone(), &[]);
    }
    let v = get(&mut inv, "Event sources", &[], &["lambda", "list-event-source-mappings"]);
    for x in arr(&v["EventSourceMappings"]) {
        let (src, f) = (st(&x["EventSourceArn"]), st(&x["FunctionArn"]));
        let src = src.split("/stream/").next().unwrap_or("").to_string();
        if inv.get(&src).is_some() && inv.get(&f).is_some() {
            inv.link(&src, &f, "trigger");
        }
    }
    let v = get(&mut inv, "ECS clusters", &["aws.ecs"], &["ecs", "list-clusters"]);
    for x in arr(&v["clusterArns"]) {
        inv.add(st(x), "aws.ecs", tail(&st(x)), root.clone(), &[]);
    }
    let v = get(&mut inv, "EKS clusters", &["aws.eks"], &["eks", "list-clusters"]);
    for x in arr(&v["clusters"]) {
        let d = get(&mut inv, "EKS cluster details", &[], &["eks", "describe-cluster", "--name", &st(x)]);
        let vpc = st(&d["cluster"]["resourcesVpcConfig"]["vpcId"]);
        inv.add(format!("arn:aws:eks:{region}:{}:cluster/{}", inv.account, st(x)), "aws.eks", st(x), if vpc.is_empty() { root.clone() } else { Some(vpc) }, &[("version", st(&d["cluster"]["version"]))]);
    }
    let v = get(&mut inv, "REST APIs", &["aws.api_gateway"], &["apigateway", "get-rest-apis"]);
    for x in arr(&v["items"]) {
        inv.add(format!("apigw:{}", st(&x["id"])), "aws.api_gateway", st(&x["name"]), root.clone(), &[("type", "REST".into())]);
    }
    let v = get(&mut inv, "HTTP APIs", &["aws.api_gateway"], &["apigatewayv2", "get-apis"]);
    for x in arr(&v["Items"]) {
        inv.add(format!("apigw:{}", st(&x["ApiId"])), "aws.api_gateway", st(&x["Name"]), root.clone(), &[("type", st(&x["ProtocolType"]))]);
    }
    let v = get(&mut inv, "S3 buckets", &["aws.s3"], &["s3api", "list-buckets"]);
    for x in arr(&v["Buckets"]) {
        inv.add(format!("arn:aws:s3:::{}", st(&x["Name"])), "aws.s3", st(&x["Name"]), None, &[]);
    }
    let v = get(&mut inv, "CloudFront", &["aws.cloudfront"], &["cloudfront", "list-distributions"]);
    for x in arr(&v["DistributionList"]["Items"]) {
        let id = st(&x["ARN"]);
        let name = x["Aliases"]["Items"][0].as_str().map(String::from).unwrap_or(st(&x["DomainName"]));
        inv.add(&id, "aws.cloudfront", name, None, &[("domain", st(&x["DomainName"]))]);
        for o in arr(&x["Origins"]["Items"]) {
            let d = st(&o["DomainName"]).to_lowercase();
            let hit = inv
                .items
                .iter()
                .find(|i| (i.kind == "aws.s3" && d.starts_with(&format!("{}.s3", i.name.to_lowercase()))) || i.props.get("dns").is_some_and(|n| n.to_lowercase() == d) || i.key.strip_prefix("apigw:").is_some_and(|a| d.starts_with(&format!("{a}."))))
                .map(|i| i.key.clone());
            if let Some(h) = hit {
                inv.link(&id, &h, "origin");
            }
        }
    }
    let v = get(&mut inv, "VPC peering", &[], &["ec2", "describe-vpc-peering-connections"]);
    for x in arr(&v["VpcPeeringConnections"]).filter(|x| x["Status"]["Code"] == "active") {
        let (a, b) = (st(&x["RequesterVpcInfo"]["VpcId"]), st(&x["AccepterVpcInfo"]["VpcId"]));
        if inv.get(&a).is_some() && inv.get(&b).is_some() {
            inv.link(&a, &b, "peering");
        }
    }
    let v = get(&mut inv, "Transit gateways", &["aws.tgw"], &["ec2", "describe-transit-gateways"]);
    for x in arr(&v["TransitGateways"]).filter(|x| x["State"] == "available") {
        let id = st(&x["TransitGatewayId"]);
        inv.add(&id, "aws.tgw", tag_name(x, &id), root.clone(), &[("asn", st(&x["Options"]["AmazonSideAsn"]))]);
    }
    let v = get(&mut inv, "Transit gateway attachments", &[], &["ec2", "describe-transit-gateway-attachments"]);
    for x in arr(&v["TransitGatewayAttachments"]) {
        let (a, b) = (st(&x["ResourceId"]), st(&x["TransitGatewayId"]));
        if inv.get(&a).is_some() && inv.get(&b).is_some() {
            inv.link(&a, &b, "attachment");
        }
    }
    // Security groups that admit other security groups tell us who talks to whom.
    let v = get(&mut inv, "Security group rules", &[], &["ec2", "describe-security-groups"]);
    for x in arr(&v["SecurityGroups"]) {
        let Some(to) = groups.get(&st(&x["GroupId"])).cloned() else { continue };
        for p in arr(&x["IpPermissions"]) {
            let port = st(&p["FromPort"]);
            let label = if port.is_empty() { "any".into() } else { format!("{} {port}", st(&p["IpProtocol"]).to_uppercase()) };
            for g in arr(&p["UserIdGroupPairs"]) {
                let from = groups.get(&st(&g["GroupId"])).cloned().unwrap_or_default();
                if from.len() * to.len() <= 24 {
                    for (a, b) in from.iter().flat_map(|a| to.iter().map(move |b| (a, b))) {
                        inv.link(a, b, label.clone());
                    }
                }
            }
        }
    }
    drop_orphans(&mut inv, root);
    Ok(inv)
}

fn drop_orphans(inv: &mut Inventory, root: Option<String>) {
    let keys: HashSet<String> = inv.items.iter().map(|i| i.key.clone()).collect();
    for i in &mut inv.items {
        if i.parent.as_ref().is_some_and(|p| !keys.contains(p)) {
            i.parent = root.clone().filter(|r| *r != i.key);
        }
    }
    inv.links.retain(|l| keys.contains(&l.0) && keys.contains(&l.1));
}

const AZURE_TYPES: &[(&str, &str)] = &[
    ("microsoft.web/sites", "azure.app_service"),
    ("microsoft.web/serverfarms", "azure.app_service_plan"),
    ("microsoft.web/staticsites", "azure.static_web_app"),
    ("microsoft.compute/virtualmachinescalesets", "azure.vmss"),
    ("microsoft.containerservice/managedclusters", "azure.aks"),
    ("microsoft.app/containerapps", "azure.container_app"),
    ("microsoft.app/managedenvironments", "azure.cae"),
    ("microsoft.containerinstance/containergroups", "azure.container_instance"),
    ("microsoft.containerregistry/registries", "azure.acr"),
    ("microsoft.storage/storageaccounts", "azure.storage"),
    ("microsoft.sql/servers", "azure.sql_server"),
    ("microsoft.sql/servers/databases", "azure.sql"),
    ("microsoft.sql/managedinstances", "azure.sql_mi"),
    ("microsoft.documentdb/databaseaccounts", "azure.cosmos"),
    ("microsoft.dbforpostgresql/flexibleservers", "azure.postgres"),
    ("microsoft.dbformysql/flexibleservers", "azure.mysql"),
    ("microsoft.cache/redis", "azure.redis"),
    ("microsoft.keyvault/vaults", "azure.key_vault"),
    ("microsoft.network/networksecuritygroups", "azure.nsg"),
    ("microsoft.network/azurefirewalls", "azure.firewall"),
    ("microsoft.network/bastionhosts", "azure.bastion"),
    ("microsoft.network/natgateways", "azure.nat"),
    ("microsoft.network/publicipaddresses", "azure.public_ip"),
    ("microsoft.network/routetables", "azure.route_table"),
    ("microsoft.network/virtualnetworkgateways", "azure.vpn_gateway"),
    ("microsoft.network/expressroutecircuits", "azure.expressroute"),
    ("microsoft.network/virtualwans", "azure.vwan"),
    ("microsoft.network/virtualhubs", "azure.vhub"),
    ("microsoft.network/frontdoors", "azure.front_door"),
    ("microsoft.cdn/profiles", "azure.front_door"),
    ("microsoft.network/trafficmanagerprofiles", "azure.traffic_manager"),
    ("microsoft.network/dnszones", "azure.dns"),
    ("microsoft.network/privatednszones", "azure.private_dns"),
    ("microsoft.apimanagement/service", "azure.apim"),
    ("microsoft.servicebus/namespaces", "azure.service_bus"),
    ("microsoft.eventhub/namespaces", "azure.event_hub"),
    ("microsoft.eventgrid/topics", "azure.event_grid"),
    ("microsoft.logic/workflows", "azure.logic_app"),
    ("microsoft.appconfiguration/configurationstores", "azure.app_config"),
    ("microsoft.signalrservice/signalr", "azure.signalr"),
    ("microsoft.managedidentity/userassignedidentities", "azure.managed_identity"),
    ("microsoft.operationalinsights/workspaces", "azure.log_analytics"),
    ("microsoft.insights/components", "azure.app_insights"),
    ("microsoft.automation/automationaccounts", "azure.automation"),
    ("microsoft.recoveryservices/vaults", "azure.backup"),
    ("microsoft.cognitiveservices/accounts", "azure.ai_services"),
    ("microsoft.search/searchservices", "azure.ai_search"),
    ("microsoft.machinelearningservices/workspaces", "azure.ml"),
    ("microsoft.databricks/workspaces", "azure.databricks"),
    ("microsoft.datafactory/factories", "azure.data_factory"),
    ("microsoft.synapse/workspaces", "azure.synapse"),
    ("microsoft.devices/iothubs", "azure.iot_hub"),
];

fn scan_azure(r: &dyn Runner, group: &str, progress: Progress) -> Result<Inventory, String> {
    let mut inv = Inventory::default();
    progress("Checking sign-in");
    let who = r.run(&["account", "show"]).map_err(|e| if e.contains("az login") { "Not signed in. Run `az login` in a terminal first.".to_string() } else { e })?;
    inv.account = st(&who["name"]);
    let sub = st(&who["id"]);
    let get = |inv: &mut Inventory, what: &str, kinds: &[&'static str], args: &[&str]| -> Value {
        progress(what);
        let mut a = args.to_vec();
        if !group.is_empty() {
            a.extend(["--resource-group", group]);
        }
        match r.run(&a) {
            Ok(v) => {
                inv.covered.extend(kinds);
                v
            }
            Err(e) => {
                inv.notes.push(format!("{what}: {}", e.lines().next().unwrap_or("failed").trim()));
                Value::Null
            }
        }
    };
    let id = |v: &Value| st(v).to_lowercase();
    // `/subscriptions/x/resourcegroups/y/...` -> the resource group's own id
    let rg_of = |i: &str| -> String { i.split('/').take(5).collect::<Vec<_>>().join("/") };
    fn ensure_rg(inv: &mut Inventory, sub: &str, rg: &str) {
        inv.add(rg, "azure.resource_group", tail(rg), Some(sub.into()), &[]);
    }
    inv.add(&sub, "azure.subscription", st(&who["name"]), None, &[]);

    let vnets = get(&mut inv, "Virtual networks", &["azure.vnet", "azure.subnet"], &["network", "vnet", "list"]);
    for v in arr(&vnets) {
        let i = id(&v["id"]);
        ensure_rg(&mut inv, &sub, &rg_of(&i));
        let cidr = arr(&v["addressSpace"]["addressPrefixes"]).map(st).collect::<Vec<_>>().join(", ");
        inv.add(&i, "azure.vnet", st(&v["name"]), Some(rg_of(&i)), &[("cidr", cidr), ("location", st(&v["location"]))]);
        for s in arr(&v["subnets"]) {
            let c = s["addressPrefix"].as_str().map(String::from).unwrap_or_else(|| arr(&s["addressPrefixes"]).map(st).collect::<Vec<_>>().join(", "));
            inv.add(id(&s["id"]), "azure.subnet", st(&s["name"]), Some(i.clone()), &[("cidr", c), ("nsg", tail(&st(&s["networkSecurityGroup"]["id"])))]);
        }
    }
    for v in arr(&vnets) {
        for p in arr(&v["virtualNetworkPeerings"]) {
            let (a, b) = (id(&v["id"]), id(&p["remoteVirtualNetwork"]["id"]));
            if !inv.links.iter().any(|l| l.0 == b && l.1 == a) {
                inv.link(&a, &b, "peering");
            }
        }
    }
    let nics = get(&mut inv, "Network interfaces", &[], &["network", "nic", "list"]);
    let mut nic: HashMap<String, (String, String)> = HashMap::new();
    for n in arr(&nics) {
        let c = &n["ipConfigurations"][0];
        let c = if c["subnet"].is_object() { c } else { &c["properties"] };
        nic.insert(id(&n["id"]), (id(&c["subnet"]["id"]), st(c.get("privateIPAddress").or(c.get("privateIpAddress")).unwrap_or(&Value::Null))));
    }
    let mut vm_by_nic: HashMap<String, String> = HashMap::new();
    let vms = get(&mut inv, "Virtual machines", &["azure.vm"], &["vm", "list"]);
    for v in arr(&vms) {
        let i = id(&v["id"]);
        ensure_rg(&mut inv, &sub, &rg_of(&i));
        let n = id(&v["networkProfile"]["networkInterfaces"][0]["id"]);
        let (subnet, ip) = nic.get(&n).cloned().unwrap_or_default();
        for k in arr(&v["networkProfile"]["networkInterfaces"]) {
            vm_by_nic.insert(id(&k["id"]), i.clone());
        }
        inv.add(&i, "azure.vm", st(&v["name"]), Some(if subnet.is_empty() { rg_of(&i) } else { subnet }), &[
            ("size", st(&v["hardwareProfile"]["vmSize"])),
            ("private_ip", ip),
            ("os", st(&v["storageProfile"]["osDisk"]["osType"])),
            ("zone", st(&v["zones"][0])),
        ]);
    }
    let mut behind: Vec<(String, String, String)> = vec![];
    for (what, kind, args) in [("Application gateways", "azure.app_gateway", ["network", "application-gateway", "list"]), ("Load balancers", "azure.lb", ["network", "lb", "list"])] {
        let v = get(&mut inv, what, &[kind], &args);
        for g in arr(&v) {
            let i = id(&g["id"]);
            ensure_rg(&mut inv, &sub, &rg_of(&i));
            let subnet = id(&g["gatewayIPConfigurations"][0]["subnet"]["id"]);
            let subnet = if subnet.is_empty() { id(&g["frontendIPConfigurations"][0]["subnet"]["id"]) } else { subnet };
            inv.add(&i, kind, st(&g["name"]), Some(if subnet.is_empty() { rg_of(&i) } else { subnet }), &[("sku", st(&g["sku"]["name"]))]);
            for p in arr(&g["backendAddressPools"]) {
                for c in arr(&p["backendIPConfigurations"]) {
                    let nic = id(&c["id"]).split("/ipconfigurations/").next().unwrap_or("").to_string();
                    behind.push((i.clone(), nic, String::new()));
                }
                for b in arr(&p["backendAddresses"]) {
                    behind.push((i.clone(), String::new(), st(&b["fqdn"])));
                }
            }
        }
    }
    let all = get(&mut inv, "All resources", &[], &["resource", "list"]);
    if !all.is_null() {
        inv.covered.extend(AZURE_TYPES.iter().map(|t| t.1).filter(|k| *k != "azure.cae"));
        inv.covered.insert("azure.function_app");
        if group.is_empty() {
            inv.covered.insert("azure.resource_group");
        }
    }
    for x in arr(&all) {
        let (t, i, name) = (id(&x["type"]), id(&x["id"]), st(&x["name"]));
        let Some(&(_, mut kind)) = AZURE_TYPES.iter().find(|k| k.0 == t) else { continue };
        if name == "master" || name.ends_with("/master") {
            continue;
        }
        let k = st(&x["kind"]).to_lowercase();
        if kind == "azure.app_service" && k.contains("functionapp") {
            kind = "azure.function_app";
        }
        if kind == "azure.ai_services" && k == "openai" {
            kind = "azure.openai";
        }
        ensure_rg(&mut inv, &sub, &rg_of(&i));
        inv.add(&i, kind, tail(&name), Some(rg_of(&i)), &[("sku", st(&x["sku"]["name"])), ("location", st(&x["location"]))]);
        if kind == "azure.sql" {
            let server = i.split("/databases/").next().unwrap_or("").to_string();
            inv.link(&server, &i, "");
        }
    }
    inv.covered.insert("azure.openai");
    let pe = get(&mut inv, "Private endpoints", &["azure.private_endpoint"], &["network", "private-endpoint", "list"]);
    for p in arr(&pe) {
        let i = id(&p["id"]);
        let subnet = id(&p["subnet"]["id"]);
        ensure_rg(&mut inv, &sub, &rg_of(&i));
        inv.add(&i, "azure.private_endpoint", st(&p["name"]), Some(if subnet.is_empty() { rg_of(&i) } else { subnet }), &[]);
        for c in arr(&p["privateLinkServiceConnections"]) {
            inv.link(&i, &id(&c["privateLinkServiceId"]), "private link");
        }
    }
    for (gw, nic_id, fqdn) in behind {
        if let Some(vm) = vm_by_nic.get(&nic_id) {
            inv.link(&gw, vm, "");
        } else if let Some(host) = fqdn.split('.').next().filter(|h| !h.is_empty()) {
            let hit = inv.items.iter().find(|i| i.name.eq_ignore_ascii_case(host) && i.kind.starts_with("azure.")).map(|i| i.key.clone());
            if let Some(h) = hit {
                inv.link(&gw, &h, "HTTPS");
            }
        }
    }
    if group.is_empty() {
        drop_orphans(&mut inv, Some(sub));
    } else {
        drop_orphans(&mut inv, Some(sub));
        inv.covered.remove("azure.subscription");
    }
    Ok(inv)
}

/// Draw an inventory as a new page.
pub fn to_page(inv: &Inventory, name: &str, skip_empty_defaults: bool) -> Page {
    let mut p = Page::new(name);
    let mut keep: Vec<&Res> = inv.items.iter().collect();
    if skip_empty_defaults {
        // Hide networks nothing runs in (typically the default VPC of every region).
        let mut used: HashSet<&str> = HashSet::new();
        for i in inv.items.iter().filter(|i| catalog::shape_of(i.kind) != catalog::Shape::Box && i.kind != "aws.igw") {
            let mut cur = i.parent.as_deref();
            while let Some(k) = cur {
                if !used.insert(k) {
                    break;
                }
                cur = inv.get(k).and_then(|r| r.parent.as_deref());
            }
        }
        let linked: HashSet<&str> = inv.links.iter().filter(|l| l.2 == "peering" || l.2 == "attachment").flat_map(|l| [l.0.as_str(), l.1.as_str()]).collect();
        let idle = |k: &str| inv.get(k).is_some_and(|r| r.kind == "aws.vpc") && !used.contains(k) && !linked.contains(k);
        keep.retain(|i| {
            let mut cur = Some(i.key.as_str());
            while let Some(k) = cur {
                if idle(k) {
                    return false;
                }
                cur = inv.get(k).and_then(|r| r.parent.as_deref());
            }
            true
        });
    }
    let mut ids: HashMap<&str, String> = HashMap::new();
    for i in &keep {
        let id = add_res(&mut p, i, None);
        ids.insert(&i.key, id);
    }
    for i in &keep {
        if let Some(par) = i.parent.as_ref().and_then(|k| ids.get(k.as_str())) {
            let par = par.clone();
            p.node_mut(&ids[i.key.as_str()]).unwrap().parent = Some(par);
        }
    }
    for l in &inv.links {
        if let (Some(a), Some(b)) = (ids.get(l.0.as_str()), ids.get(l.1.as_str())) {
            let e = p.connect(a, b, &l.2);
            if l.2 == "peering" {
                p.edge_mut(&e).unwrap().arrow = Arrow::Both;
            }
        }
    }
    p.repair();
    layout::layout(&mut p, Direction::Right);
    p
}

fn add_res(p: &mut Page, r: &Res, parent: Option<String>) -> String {
    let base = clean_id(&r.name).to_lowercase();
    let id = if p.node(&base).is_none() { base } else { (2..).map(|n| format!("{base}_{n}")).find(|c| p.node(c).is_none()).unwrap() };
    let mut n = Node::new(&id, r.kind, r.name.clone(), Pos2::ZERO);
    n.props = r.props.clone();
    n.props.insert(CLOUD_ID.into(), r.key.clone());
    n.parent = parent;
    p.nodes.push(n);
    id
}

/// The chosen items with the containers around them.
pub fn select(inv: &Inventory, items: &[usize]) -> Inventory {
    let mut keep: HashSet<&str> = HashSet::new();
    for &i in items {
        let mut cur = inv.items.get(i);
        while let Some(r) = cur {
            if !keep.insert(&r.key) {
                break;
            }
            cur = r.parent.as_deref().and_then(|k| inv.get(k));
        }
    }
    let mut out = Inventory { account: inv.account.clone(), covered: inv.covered.clone(), ..Default::default() };
    out.items = inv.items.iter().filter(|r| keep.contains(r.key.as_str())).cloned().collect();
    out.links = inv.links.clone();
    out.trim_links();
    out
}

/// Which provider an inventory came from.
pub fn cloud_of(inv: &Inventory) -> Cloud {
    match inv.items.first().map(|r| r.kind.split('.').next().unwrap_or("")) {
        Some("azure") => Cloud::Azure,
        Some("host") => Cloud::Cpanel,
        _ => Cloud::Aws,
    }
}

/// What a language model gets to see of a scan: short references, types, names and settings, never cloud ids.
pub fn describe_live(inv: &Inventory, rep: &Report, share_props: bool) -> String {
    use std::fmt::Write;
    const MAX: usize = 450;
    let at: HashMap<&str, usize> = inv.items.iter().enumerate().map(|(i, r)| (r.key.as_str(), i)).collect();
    let drawn: HashMap<usize, &String> = rep.matched.iter().map(|(id, i)| (*i, id)).collect();
    // When there is too much, networks and traffic entry points matter most.
    let weight = |k: &str| match catalog::get(k) {
        Some(k) if k.shape == catalog::Shape::Box => 0,
        Some(k) if k.category == "Networking" => 1,
        Some(k) if ["Compute", "Database", "Hosted Services"].contains(&k.category) => 2,
        _ => 3,
    };
    let mut order: Vec<usize> = (0..inv.items.len()).collect();
    order.sort_by_key(|&i| (weight(inv.items[i].kind), i));
    order.truncate(MAX);
    order.sort();
    let mut o = String::new();
    for &i in &order {
        let r = &inv.items[i];
        let _ = write!(o, "L{i} {} \"{}\"", r.kind, r.name.replace(['"', '\n'], " "));
        if let Some(p) = r.parent.as_deref().and_then(|p| at.get(p)) {
            let _ = write!(o, " in=L{p}");
        }
        if share_props {
            for (k, v) in r.props.iter().filter(|(_, v)| !crate::checks::looks_secret(v)) {
                let _ = write!(o, " {k}={}", v.replace(' ', "_"));
            }
        }
        match drawn.get(&i) {
            Some(id) => {
                let _ = writeln!(o, " drawn_as={id}");
            }
            None => o.push('\n'),
        }
    }
    if inv.items.len() > order.len() {
        let _ = writeln!(o, "({} more resources are not listed here; tell the user to narrow the scan if they matter)", inv.items.len() - order.len());
    }
    let links: Vec<String> = inv.links.iter().take(300).filter_map(|l| Some(format!("L{}->L{}{}", at.get(l.0.as_str())?, at.get(l.1.as_str())?, if l.2.is_empty() { String::new() } else { format!(" ({})", l.2) }))).collect();
    let _ = writeln!(o, "Connections found: {}", links.join("; "));
    let mut list = |title: &str, v: Vec<String>| {
        if !v.is_empty() {
            let _ = writeln!(o, "{title}: {}", v.join("; "));
        }
    };
    list("Drawn but not found running", rep.drift.iter().filter_map(|d| if let Drift::Missing { node } = d { Some(node.clone()) } else { None }).collect());
    list(
        "Different",
        rep.drift
            .iter()
            .filter_map(|d| match d {
                Drift::Changed { node, diffs } => Some(format!("{node} ({})", diffs.iter().map(|d| if share_props { format!("{}: drawn {}, live {}", d.0, d.1, d.2) } else { d.0.clone() }).collect::<Vec<_>>().join(", "))),
                Drift::Moved { node, drawn, live } => Some(format!("{node} (drawn in {drawn}, runs in {live})")),
                _ => None,
            })
            .collect(),
    );
    list("Drawn, of a type the scan does not cover", rep.unchecked.clone());
    list("Listings that could not be read", inv.notes.iter().map(|n| n.split(':').next().unwrap_or("").to_string()).collect());
    o
}

#[derive(Clone, Debug, PartialEq)]
pub enum Drift {
    /// Drawn, but not found in the account.
    Missing { node: String },
    /// Running, but not drawn. Index into `Inventory::items`.
    Extra { item: usize },
    /// Property differs: (key, on diagram, live).
    Changed { node: String, diffs: Vec<(String, String, String)> },
    /// Lives in a different network or subnet than drawn.
    Moved { node: String, drawn: String, live: String },
}

pub struct Report {
    pub drift: Vec<Drift>,
    pub matched: HashMap<String, usize>,
    /// Components of this provider that the scan does not cover.
    pub unchecked: Vec<String>,
}

fn same(k: &str, a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let mut v: Vec<String> = s.to_lowercase().split([',', ' ']).filter(|x| !x.is_empty()).map(|x| x.replace("standard_", "")).collect();
        v.sort();
        v
    };
    let (x, y) = (norm(a), norm(b));
    // "postgres" on the diagram matches "postgres 16.3" live.
    x == y || (matches!(k, "engine" | "version" | "runtime") && b.to_lowercase().starts_with(&a.to_lowercase()))
}

pub fn compare(page: &Page, inv: &Inventory, cloud: Cloud) -> Report {
    let mut matched: HashMap<String, usize> = HashMap::new();
    let mut taken: HashSet<usize> = HashSet::new();
    let ours: Vec<&Node> = page.nodes.iter().filter(|n| n.kind.split('.').next() == Some(cloud.library()) || n.prop(CLOUD_ID).is_some()).collect();
    let subnet = |k: &str| if k.starts_with("aws.") && SUBNETS.contains(&k) { "aws.subnet".to_string() } else { k.to_string() };
    let rules: [&dyn Fn(&Node, &Res) -> bool; 3] = [
        &|n, r| n.prop(CLOUD_ID).is_some_and(|c| c.eq_ignore_ascii_case(&r.key)),
        &|n, r| n.prop(CLOUD_ID).is_none() && subnet(&n.kind) == subnet(r.kind) && (n.label.trim().eq_ignore_ascii_case(&r.name) || n.label.trim() == tail(&r.key)),
        &|n, r| n.prop(CLOUD_ID).is_none() && subnet(&n.kind) == subnet(r.kind) && n.prop("cidr").is_some_and(|c| r.props.get("cidr").is_some_and(|d| same("cidr", c, d))),
    ];
    for rule in rules {
        for n in &ours {
            if matched.contains_key(&n.id) {
                continue;
            }
            if let Some(i) = (0..inv.items.len()).find(|i| !taken.contains(i) && rule(n, &inv.items[*i])) {
                matched.insert(n.id.clone(), i);
                taken.insert(i);
            }
        }
    }
    let mut drift = vec![];
    let mut unchecked = vec![];
    for n in &ours {
        let Some(&i) = matched.get(&n.id) else {
            if inv.covered.contains(n.kind.as_str()) {
                drift.push(Drift::Missing { node: n.id.clone() });
            } else if !matches!(n.kind.as_str(), "aws.region" | "aws.az" | "aws.cloud" | "aws.account" | "azure.cloud" | "azure.region") {
                unchecked.push(n.id.clone());
            }
            continue;
        };
        let r = &inv.items[i];
        let mut diffs: Vec<(String, String, String)> =
            n.props.iter().filter(|(k, v)| *k != CLOUD_ID && !v.trim().is_empty()).filter_map(|(k, v)| r.props.get(k).filter(|l| !same(k, v, l)).map(|l| (k.clone(), v.clone(), l.clone()))).collect();
        if n.kind != r.kind && SUBNETS.contains(&r.kind) {
            let w = |k: &str| if k.contains("public") { "public" } else { "private" }.to_string();
            diffs.push(("routing".into(), w(&n.kind), w(r.kind)));
        }
        if !diffs.is_empty() {
            drift.push(Drift::Changed { node: n.id.clone(), diffs });
        }
        // Compare the nearest network-level container on both sides.
        let nets: Vec<&str> = VNETS.iter().chain(SUBNETS).copied().collect();
        if let Some(d) = page.ancestor(n, &nets) {
            let mut cur = r.parent.as_deref();
            let mut chain: Vec<usize> = vec![];
            while let Some((k, x)) = cur.and_then(|c| inv.items.iter().enumerate().find(|(_, x)| x.key == c)) {
                chain.push(k);
                cur = x.parent.as_deref();
            }
            if let Some(m) = matched.get(&d.id) {
                let same_level = |k: &usize| subnet(inv.items[*k].kind) == subnet(&d.kind);
                // Only a conflict if the live resource sits in a different container of the same level.
                if let Some(l) = chain.iter().find(|k| same_level(k)) {
                    if l != m {
                        drift.push(Drift::Moved { node: n.id.clone(), drawn: d.label.clone(), live: inv.items[*l].name.clone() });
                    }
                }
            }
        }
    }
    for (i, r) in inv.items.iter().enumerate() {
        if !taken.contains(&i) && !matches!(r.kind, "aws.region" | "aws.az" | "azure.subscription") {
            drift.push(Drift::Extra { item: i });
        }
    }
    Report { drift, matched, unchecked }
}

/// Add one live resource (and any containers it needs) to an existing page.
pub fn adopt(page: &mut Page, inv: &Inventory, report: &mut Report, item: usize) -> String {
    let have = |rep: &Report, page: &Page, i: usize| rep.matched.iter().find(|(id, k)| **k == i && page.node(id).is_some()).map(|(id, _)| id.clone());
    if let Some(id) = have(report, page, item) {
        return id;
    }
    let r = &inv.items[item];
    let parent = r.parent.as_ref().and_then(|k| inv.items.iter().position(|x| x.key == *k)).and_then(|p| {
        let fresh_shell = matches!(inv.items[p].kind, "aws.region" | "azure.subscription");
        match have(report, page, p) {
            Some(id) => Some(id),
            // Do not wrap an existing drawing in a new outer shell.
            None if fresh_shell => None,
            None => Some(adopt(page, inv, report, p)),
        }
    });
    let id = add_res(page, r, parent);
    report.matched.insert(id.clone(), item);
    layout::place_new(page, &id);
    for l in inv.links.iter().filter(|l| l.0 == r.key || l.1 == r.key) {
        let find = |k: &str| inv.items.iter().position(|x| x.key == k).and_then(|i| have(report, page, i));
        if let (Some(a), Some(b)) = (find(&l.0), find(&l.1)) {
            if !page.edges.iter().any(|e| e.from == a && e.to == b) {
                page.connect(&a, &b, &l.2);
            }
        }
    }
    page.repair();
    id
}
