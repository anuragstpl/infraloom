//! Offline design checks: addressing, exposure, resilience and drawing hygiene.
use crate::catalog::{self, Shape};
use crate::model::{Node, Page};
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warning,
    Tip,
}

#[derive(Clone, Debug)]
pub struct Issue {
    pub level: Level,
    pub node: Option<String>,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cidr {
    pub base: u32,
    pub len: u8,
}

impl Cidr {
    pub fn parse(s: &str) -> Option<Self> {
        let (ip, len) = s.trim().split_once('/')?;
        let len: u8 = len.parse().ok().filter(|l| *l <= 32)?;
        Some(Cidr { base: u32::from(ip.trim().parse::<Ipv4Addr>().ok()?), len })
    }
    fn mask(self) -> u32 {
        if self.len == 0 { 0 } else { u32::MAX << (32 - self.len) }
    }
    pub fn aligned(self) -> bool {
        self.base & !self.mask() == 0
    }
    pub fn contains(self, o: Cidr) -> bool {
        o.len >= self.len && o.base & self.mask() == self.base & self.mask()
    }
    pub fn overlaps(self, o: Cidr) -> bool {
        self.contains(o) || o.contains(self)
    }
    pub fn network(self) -> String {
        format!("{}/{}", Ipv4Addr::from(self.base & self.mask()), self.len)
    }
}

/// A property may hold several comma-separated ranges.
fn cidrs(n: &Node) -> Vec<Result<Cidr, String>> {
    n.prop("cidr")
        .into_iter()
        .flat_map(|s| s.split([',', ' ']))
        .filter(|s| !s.is_empty() && !s.contains(':')) // IPv6 is accepted but not analysed
        .map(|s| Cidr::parse(s).ok_or(s.to_string()))
        .collect()
}

pub const VNETS: &[&str] = &["aws.vpc", "azure.vnet", "gcp.vpc", "oci.vcn"];
pub const SUBNETS: &[&str] = &["aws.public_subnet", "aws.private_subnet", "azure.subnet", "gcp.subnet"];
const DATA: &[&str] = &[
    "aws.rds", "aws.aurora", "aws.elasticache", "aws.redshift", "aws.documentdb", "aws.memorydb", "azure.sql_mi", "azure.redis", "azure.sql", "azure.postgres", "azure.mysql", "azure.cosmos",
    "gcp.sql", "gcp.alloydb", "gcp.memorystore", "app.postgres", "app.mysql", "app.mongodb", "app.redis", "net.database", "do.db",
];
const OUTSIDE: &[&str] = &["net.internet", "net.user", "net.users", "net.mobile", "app.external", "aws.igw"];

pub fn run(page: &Page) -> Vec<Issue> {
    let mut out = vec![];
    let mut add = |level, node: Option<&Node>, title: String, detail: &str| out.push(Issue { level, node: node.map(|n| n.id.clone()), title, detail: detail.into() });
    let kids = |id: &str| page.nodes.iter().filter(|n| n.parent.as_deref() == Some(id)).collect::<Vec<_>>();
    let by_id: HashMap<&str, &Node> = page.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let under = |id: &str| -> Vec<&Node> {
        let d = page.descendants(id);
        page.nodes.iter().filter(|n| d.contains(&n.id)).collect() // page order, so results are stable
    };
    let cloudy = |n: &Node| matches!(n.kind.split('.').next(), Some("aws" | "azure" | "gcp" | "oci" | "do"));
    let good = |n: &Node| -> Vec<Cidr> { cidrs(n).into_iter().flatten().collect() };

    // Addressing
    for n in page.nodes.iter().filter(|n| n.props.contains_key("cidr")) {
        for c in cidrs(n) {
            match c {
                Err(s) => add(Level::Error, Some(n), format!("{}: “{s}” is not a valid address range", n.label), "Use CIDR notation such as 10.0.1.0/24."),
                Ok(c) if !c.aligned() => add(Level::Error, Some(n), format!("{}: {} has host bits set", n.label, n.prop("cidr").unwrap_or("")), &format!("The network address for this range is {}.", c.network())),
                Ok(c) => {
                    let aws = n.kind.starts_with("aws.");
                    let (lo, hi) = if aws { (16, 28) } else { (0, 29) };
                    let sized = VNETS.contains(&n.kind.as_str()) || SUBNETS.contains(&n.kind.as_str());
                    if sized && (aws || n.kind.starts_with("azure.")) && !(lo..=hi).contains(&c.len) {
                        add(Level::Error, Some(n), format!("{}: /{} is outside the allowed size", n.label, c.len), if aws { "AWS VPCs and subnets must be between /16 and /28." } else { "The smallest Azure subnet is /29." });
                    }
                }
            }
        }
    }
    for s in page.nodes.iter().filter(|n| SUBNETS.contains(&n.kind.as_str())) {
        let Some(v) = page.ancestor(s, VNETS) else {
            add(Level::Error, Some(s), format!("{} is not inside a network", s.label), "Place the subnet inside a VPC or virtual network.");
            continue;
        };
        let (outer, inner) = (good(v), good(s));
        for c in &inner {
            if !outer.is_empty() && !outer.iter().any(|o| o.contains(*c)) {
                add(Level::Error, Some(s), format!("{} is outside the range of {}", s.label, v.label), &format!("{} does not fit in {}.", c.network(), v.prop("cidr").unwrap_or("")));
            }
        }
        if inner.is_empty() && !outer.is_empty() {
            add(Level::Tip, Some(s), format!("{} has no address range", s.label), "Set its CIDR to check for overlaps.");
        }
        // Azure subnets with fixed names have minimum sizes.
        let need = match s.label.trim() {
            "AzureFirewallSubnet" | "AzureBastionSubnet" => 26,
            "GatewaySubnet" => 27,
            _ => 32,
        };
        if inner.iter().any(|c| c.len > need) {
            add(Level::Error, Some(s), format!("{} needs at least a /{need}", s.label), "Azure requires (or, for GatewaySubnet, recommends) this size for the service that lives there.");
        }
    }
    for v in page.nodes.iter().filter(|n| VNETS.contains(&n.kind.as_str())) {
        let subs: Vec<&Node> = under(&v.id).into_iter().filter(|n| SUBNETS.contains(&n.kind.as_str())).collect();
        for (i, a) in subs.iter().enumerate() {
            for b in &subs[i + 1..] {
                if good(a).iter().any(|x| good(b).iter().any(|y| x.overlaps(*y))) {
                    add(Level::Error, Some(b), format!("{} overlaps {}", b.label, a.label), &format!("{} and {} share addresses.", a.prop("cidr").unwrap_or(""), b.prop("cidr").unwrap_or("")));
                }
            }
        }
    }
    // Networks that can reach each other must not overlap.
    let nets: Vec<&Node> = page.nodes.iter().filter(|n| VNETS.contains(&n.kind.as_str()) || n.kind == "net.site").collect();
    let hubs = ["aws.tgw", "aws.vpc_peering", "azure.vwan", "azure.vhub", "aws.vpn", "aws.dx", "azure.vpn_gateway", "azure.expressroute", "gcp.vpn", "gcp.interconnect"];
    let top = |id: &str| -> Option<String> {
        let n = by_id.get(id)?;
        if hubs.contains(&n.kind.as_str()) {
            return Some(n.id.clone());
        }
        nets.iter().find(|v| v.id == n.id).map(|v| v.id.clone())
    };
    let mut group: HashMap<String, String> = HashMap::new();
    fn root(g: &HashMap<String, String>, mut x: String) -> String {
        while let Some(p) = g.get(&x) {
            x = p.clone();
        }
        x
    }
    for e in &page.edges {
        if let (Some(a), Some(b)) = (top(&e.from), top(&e.to)) {
            let (a, b) = (root(&group, a), root(&group, b));
            if a != b {
                group.insert(a, b);
            }
        }
    }
    for (i, a) in nets.iter().enumerate() {
        for b in &nets[i + 1..] {
            if root(&group, a.id.clone()) == root(&group, b.id.clone()) && good(a).iter().any(|x| good(b).iter().any(|y| x.overlaps(*y))) {
                add(Level::Error, Some(b), format!("{} and {} are connected but overlap", a.label, b.label), "Peered or routed networks need distinct address ranges.");
            }
        }
    }

    // Exposure
    let public = |n: &Node| page.ancestor(n, &["aws.public_subnet", "net.dmz"]).is_some();
    for n in page.nodes.iter().filter(|n| DATA.contains(&n.kind.as_str())) {
        if public(n) {
            add(Level::Error, Some(n), format!("{} sits in a public subnet", n.label), "Move data stores to a private subnet and reach them from the application tier.");
        }
    }
    for e in &page.edges {
        let (Some(a), Some(b)) = (by_id.get(e.from.as_str()), by_id.get(e.to.as_str())) else { continue };
        for (x, y) in [(a, b), (b, a)] {
            if OUTSIDE.contains(&x.kind.as_str()) && DATA.contains(&y.kind.as_str()) {
                add(Level::Error, Some(y), format!("{} is reachable from {}", y.label, x.label), "Put an application or API tier between users and the data store.");
            }
        }
    }
    let has = |ks: &[&str]| page.nodes.iter().any(|n| ks.contains(&n.kind.as_str()));
    let entry: Vec<&Node> = page.nodes.iter().filter(|n| matches!(n.kind.as_str(), "aws.alb" | "aws.cloudfront" | "aws.api_gateway" | "azure.app_gateway" | "azure.front_door" | "gcp.lb") && !n.prop("scheme").is_some_and(|s| s.starts_with("internal"))).collect();
    if let Some(n) = entry.first() {
        let waf = has(&["aws.waf", "azure.waf", "gcp.armor", "aws.network_firewall", "azure.firewall"])
            || entry.iter().any(|n| n.prop("waf").is_some() || n.prop("sku").is_some_and(|s| s.to_lowercase().contains("waf") || s.to_lowercase().contains("premium")));
        if !waf {
            add(Level::Warning, Some(n), format!("{} has no web application firewall", n.label), "Add a WAF in front of public entry points, or set a `waf` property if one is attached.");
        }
    }
    for n in page.nodes.iter().filter(|n| n.kind == "aws.nat" && page.ancestor(n, &["aws.private_subnet"]).is_some()) {
        add(Level::Error, Some(n), format!("{} is in a private subnet", n.label), "A public NAT gateway must sit in a public subnet to reach the internet.");
    }
    for v in page.nodes.iter().filter(|n| n.kind == "aws.vpc") {
        let inside = under(&v.id);
        if inside.iter().any(|n| n.kind == "aws.public_subnet") && !has(&["aws.igw"]) {
            add(Level::Warning, Some(v), format!("{} has public subnets but no internet gateway", v.label), "Public subnets route to an internet gateway.");
        }
    }
    if page.nodes.iter().any(|n| n.kind == "azure.vm") && !has(&["azure.nsg"]) && !page.nodes.iter().any(|n| n.prop("nsg").is_some()) {
        add(Level::Warning, page.nodes.iter().find(|n| n.kind == "azure.vm"), "Virtual machines without a network security group".into(), "Attach an NSG to the subnet (set its `nsg` property) or add one to the diagram.");
    }
    if page.nodes.iter().any(|n| n.kind == "k8s.ingress" || n.kind == "k8s.namespace") && has(&["k8s.deployment", "k8s.pod"]) && !has(&["k8s.network_policy"]) {
        add(Level::Tip, None, "No Kubernetes network policy".into(), "Without one, every pod can talk to every other pod.");
    }

    // Resilience
    for v in page.nodes.iter().filter(|n| n.kind == "aws.vpc") {
        let inside = under(&v.id);
        let zones: HashSet<String> = inside.iter().filter_map(|n| if n.kind == "aws.az" { Some(n.id.clone()) } else { n.prop("zone").map(String::from) }).collect();
        let lb = inside.iter().find(|n| n.kind == "aws.alb");
        if zones.len() == 1 {
            add(Level::Warning, Some(lb.copied().unwrap_or(v)), format!("{} uses a single availability zone", v.label), if lb.is_some() { "An Application Load Balancer needs subnets in at least two zones." } else { "Spread workloads over at least two zones to survive a zone outage." });
        }
        let nats: Vec<&&Node> = inside.iter().filter(|n| n.kind == "aws.nat").collect();
        if zones.len() > 1 && nats.len() == 1 {
            add(Level::Tip, Some(nats[0]), "One NAT gateway serves several zones".into(), "If its zone fails, private subnets in the other zones lose outbound access. Use one per zone in production.");
        }
    }
    for n in &page.nodes {
        let off = |k: &str| n.prop(k).is_some_and(|v| matches!(v.to_lowercase().as_str(), "false" | "no" | "off" | "disabled" | "none"));
        if n.kind == "aws.rds" && off("multi_az") {
            add(Level::Warning, Some(n), format!("{} is not Multi-AZ", n.label), "A zone outage would take the database down until it is restored.");
        }
        if off("encrypted") || off("encryption") {
            add(Level::Warning, Some(n), format!("{} is not encrypted at rest", n.label), "Turn on encryption with a managed or customer key.");
        }
        if n.kind == "aws.sqs" && n.props.contains_key("dlq") && off("dlq") {
            add(Level::Warning, Some(n), format!("{} has no dead-letter queue", n.label), "Messages that keep failing will be retried until they expire.");
        }
    }

    // Hygiene
    let linked: HashSet<&str> = page.edges.iter().flat_map(|e| [e.from.as_str(), e.to.as_str()]).collect();
    if page.edges.len() >= 3 {
        for n in page.nodes.iter().filter(|n| cloudy(n) && catalog::shape_of(&n.kind) == Shape::Icon && !linked.contains(n.id.as_str())) {
            let library_wide = catalog::get(&n.kind).is_some_and(|k| k.category.contains("Security") || k.category.contains("Management"));
            if !library_wide {
                add(Level::Tip, Some(n), format!("{} is not connected to anything", n.label), "Connect it, or remove it if it is no longer part of the design.");
            }
        }
    }
    let mut names: HashMap<(&str, &str, Option<&str>), usize> = HashMap::new();
    for n in page.nodes.iter().filter(|n| cloudy(n) && n.label != catalog::name_of(&n.kind)) {
        let c = names.entry((&n.kind, n.label.trim(), n.parent.as_deref())).or_default();
        *c += 1;
        if *c == 2 {
            add(Level::Tip, Some(n), format!("Two components are both called “{}”", n.label), "Distinct names make imports and reviews easier to match.");
        }
    }
    for b in page.nodes.iter().filter(|n| n.is_box() && cloudy(n) && kids(&n.id).is_empty()) {
        add(Level::Tip, Some(b), format!("{} is empty", b.label), "Add the components that live here.");
    }
    if page.nodes.iter().filter(|n| cloudy(n) && !n.is_box()).count() >= 6 && !has(&["aws.cloudwatch", "azure.monitor", "azure.app_insights", "azure.log_analytics", "gcp.monitoring", "app.prometheus", "app.logs", "app.tracing"]) {
        add(Level::Tip, None, "No monitoring on the diagram".into(), "Show where logs, metrics and alerts go.");
    }
    for n in &page.nodes {
        if n.props.values().chain([&n.label, &n.body]).any(|v| looks_secret(v)) {
            add(Level::Error, Some(n), format!("{} seems to contain a credential", n.label), "Remove it: diagrams get shared, exported and sent to AI providers.");
        }
    }
    out.sort_by_key(|i| i.level);
    out
}

pub fn looks_secret(s: &str) -> bool {
    s.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ';' | ',')).any(|w| {
        (w.len() == 20 && (w.starts_with("AKIA") || w.starts_with("ASIA")) && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
            || w.starts_with("sk-ant-")
            || (w.starts_with("ghp_") && w.len() > 30)
            || (w.starts_with("sk-") && w.len() > 40)
    }) || s.contains("-----BEGIN") && s.contains("PRIVATE KEY")
        || s.contains("AccountKey=")
}
