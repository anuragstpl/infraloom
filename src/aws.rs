//! Sign in to AWS from inside the app (IAM Identity Center or an access key) and read resources over the
//! service APIs. Requests are signed with Signature Version 4; only listing calls exist here.
use crate::azure::{agent, encode, plain_id};
use crate::cloud::{read_only, Runner};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const REGIONS: &[&str] = &[
    "us-east-1", "us-east-2", "us-west-1", "us-west-2", "ca-central-1", "sa-east-1", "eu-west-1", "eu-west-2", "eu-west-3", "eu-central-1", "eu-north-1", "eu-south-1", "me-south-1", "me-central-1",
    "af-south-1", "ap-south-1", "ap-south-2", "ap-southeast-1", "ap-southeast-2", "ap-southeast-3", "ap-southeast-5", "ap-northeast-1", "ap-northeast-2", "ap-northeast-3", "ap-east-1",
];

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Keys {
    pub id: String,
    pub secret: String,
    #[serde(default)]
    pub token: String,
}

/// An account and role offered by IAM Identity Center.
#[derive(Clone, Debug, PartialEq)]
pub struct Role {
    pub account: String,
    pub name: String,
    pub role: String,
}

enum Source {
    Keys(Keys),
    Sso { region: String, token: String, cache: Mutex<Option<(usize, Keys, Instant)>> },
}

pub struct Session {
    source: Source,
    /// Replaces `https://<service>.<region>.amazonaws.com` in tests.
    test_host: Option<String>,
    pub user: String,
    pub roles: Vec<Role>,
}

fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |x: u8| k.map(|b| b ^ x);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(msg).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// `20150830T123600Z` for a Unix time.
pub fn stamp(secs: u64) -> String {
    let (days, s) = ((secs / 86_400) as i64, secs % 86_400);
    // Days to civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

pub struct Request<'a> {
    pub method: &'a str,
    pub host: &'a str,
    pub path: &'a str,
    /// Already encoded and sorted.
    pub query: &'a str,
    /// Lower-case names; `host` and `x-amz-date` are added.
    pub headers: Vec<(String, String)>,
    pub body: &'a str,
}

/// Returns the Authorization header value.
pub fn sign(r: &Request, keys: &Keys, region: &str, service: &str, at: &str) -> String {
    let mut h = r.headers.clone();
    h.push(("host".into(), r.host.into()));
    h.push(("x-amz-date".into(), at.into()));
    h.sort();
    let signed = h.iter().map(|h| h.0.as_str()).collect::<Vec<_>>().join(";");
    let canon: String = h.iter().map(|h| format!("{}:{}\n", h.0, h.1.trim())).collect();
    let request = format!("{}\n{}\n{}\n{canon}\n{signed}\n{}", r.method, r.path, r.query, hex(&Sha256::digest(r.body.as_bytes())));
    let day = &at[..8];
    let scope = format!("{day}/{region}/{service}/aws4_request");
    let text = format!("AWS4-HMAC-SHA256\n{at}\n{scope}\n{}", hex(&Sha256::digest(request.as_bytes())));
    let mut k = hmac(format!("AWS4{}", keys.secret).as_bytes(), day.as_bytes());
    for part in [region, service, "aws4_request"] {
        k = hmac(&k, part.as_bytes());
    }
    format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={}", keys.id, hex(&hmac(&k, text.as_bytes())))
}

/// Containers whose children form a list, for the services that do not mark list items.
const LISTS: &[&str] = &["DBInstances", "VpcSecurityGroups", "CacheClusters", "Buckets", "Items", "LoadBalancers", "TargetGroups", "TargetHealthDescriptions", "LoadBalancerArns", "SecurityGroups", "Topics"];
/// EC2's wire names that differ from the documented (and CLI) names.
const EC2_NAMES: &[(&str, &str)] = &[
    ("VpcSet", "Vpcs"),
    ("SubnetSet", "Subnets"),
    ("RouteTableSet", "RouteTables"),
    ("RouteSet", "Routes"),
    ("AssociationSet", "Associations"),
    ("InternetGatewaySet", "InternetGateways"),
    ("AttachmentSet", "Attachments"),
    ("NatGatewaySet", "NatGateways"),
    ("NatGatewayAddressSet", "NatGatewayAddresses"),
    ("ReservationSet", "Reservations"),
    ("InstancesSet", "Instances"),
    ("InstanceState", "State"),
    ("GroupSet", "SecurityGroups"),
    ("SecurityGroupInfo", "SecurityGroups"),
    ("Groups", "UserIdGroupPairs"),
    ("TagSet", "Tags"),
    ("VpcPeeringConnectionSet", "VpcPeeringConnections"),
    ("TransitGatewaySet", "TransitGateways"),
    ("AvailabilityZoneInfo", "AvailabilityZones"),
];

fn upper(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
}

fn from_xml(n: roxmltree::Node, ec2: bool) -> Value {
    let kids: Vec<_> = n.children().filter(|c| c.is_element()).collect();
    if kids.is_empty() {
        return match n.text().unwrap_or("").trim() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            t => Value::String(t.into()),
        };
    }
    let all = |name: &str| kids.iter().all(|k| k.tag_name().name() == name);
    if all("item") || all("member") || (!ec2 && LISTS.contains(&n.tag_name().name())) {
        return Value::Array(kids.into_iter().map(|k| from_xml(k, ec2)).collect());
    }
    let mut m = Map::new();
    for k in kids {
        let mut name = k.tag_name().name().to_string();
        if ec2 {
            name = upper(&name);
            if let Some(r) = EC2_NAMES.iter().find(|r| r.0 == name) {
                name = r.1.into();
            }
        }
        m.insert(name, from_xml(k, ec2));
    }
    Value::Object(m)
}

pub fn parse_xml(s: &str, ec2: bool) -> Result<Value, String> {
    let d = roxmltree::Document::parse(s).map_err(|e| format!("Unexpected answer from AWS: {e}"))?;
    let root = d.root_element();
    let v = from_xml(root, ec2);
    // Query services wrap the answer in <ActionResult>.
    if let Some(r) = root.children().find(|c| c.is_element() && c.tag_name().name().ends_with("Result")) {
        return Ok(from_xml(r, ec2));
    }
    Ok(if root.tag_name().name() == "DistributionList" { json!({ "DistributionList": v }) } else { v })
}

fn failure(status: u16, body: &str) -> String {
    let (mut code, mut text) = (String::new(), String::new());
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        code = v["__type"].as_str().or(v["error"].as_str()).unwrap_or("").rsplit('#').next().unwrap_or("").into();
        text = v["message"].as_str().or(v["Message"].as_str()).or(v["error_description"].as_str()).unwrap_or("").into();
    } else if let Ok(d) = roxmltree::Document::parse(body) {
        let get = |n: &str| d.descendants().find(|x| x.tag_name().name() == n).and_then(|x| x.text()).unwrap_or("").to_string();
        (code, text) = (get("Code"), get("Message"));
    }
    match code.as_str() {
        "InvalidClientTokenId" | "UnrecognizedClientException" | "InvalidAccessKeyId" | "AuthFailure" => "AWS does not recognise this access key.".into(),
        "SignatureDoesNotMatch" => "The secret access key does not match the key ID.".into(),
        "ExpiredToken" | "ExpiredTokenException" | "RequestExpired" => "These credentials have expired. Sign in again. (If they are new, check this computer's clock.)".into(),
        _ if code.is_empty() && text.is_empty() => format!("AWS answered {status}."),
        _ => format!("{code} {text}").trim().chars().take(300).collect(),
    }
}

pub fn region_ok(r: &str) -> bool {
    !r.is_empty() && r.len() < 30 && r.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Sign in with an access key; checks it straight away.
pub fn with_keys(keys: Keys, region: &str, test_host: Option<String>) -> Result<Session, String> {
    let keys = Keys { id: keys.id.trim().into(), secret: keys.secret.trim().into(), token: keys.token.trim().into() };
    if keys.id.is_empty() || keys.secret.is_empty() {
        return Err("Enter both the access key ID and the secret access key.".into());
    }
    // They become header values.
    if [&keys.id, &keys.secret, &keys.token].iter().any(|k| !k.chars().all(|c| c.is_ascii_graphic())) {
        return Err("The access key contains characters that do not belong in one. Copy it again.".into());
    }
    let mut s = Session { source: Source::Keys(keys), test_host, user: String::new(), roles: vec![] };
    let who = s.query("sts", region, 0, "GetCallerIdentity", "2011-06-15", &[])?;
    s.user = who["Arn"].as_str().map(|a| a.split_once("::").map_or(a, |x| x.1).to_string()).unwrap_or("AWS account".into());
    Ok(s)
}

/// Sign in through IAM Identity Center. `open` shows AWS's approval page, whose code should match the one passed along.
pub fn with_sso(start_url: &str, region: &str, cancel: &AtomicBool, test_host: Option<String>, open: impl FnOnce(&str, &str) -> Result<(), String>) -> Result<Session, String> {
    let (start, region) = (start_url.trim(), region.trim());
    if !start.starts_with("https://") {
        return Err("The start URL looks like https://your-company.awsapps.com/start. Your AWS administrator can tell you yours.".into());
    }
    if !region_ok(region) {
        return Err("Enter the region your IAM Identity Center runs in, such as us-east-1.".into());
    }
    let oidc = test_host.clone().unwrap_or(format!("https://oidc.{region}.amazonaws.com"));
    let post = |path: &str, v: Value| -> Result<(u16, Value, String), String> {
        let mut r = agent().post(format!("{oidc}{path}")).send_json(v).map_err(|e| format!("Could not reach AWS: {e}. Check the region."))?;
        let b = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
        Ok((r.status().as_u16(), serde_json::from_str(&b).unwrap_or(Value::Null), b))
    };
    let need = |r: (u16, Value, String)| if r.0 < 400 { Ok(r.1) } else { Err(failure(r.0, &r.2)) };
    let app = need(post("/client/register", json!({"clientName": "InfraLoom", "clientType": "public", "scopes": ["sso:account:access"]}))?)?;
    let dev = need(post("/device_authorization", json!({"clientId": app["clientId"], "clientSecret": app["clientSecret"], "startUrl": start}))?)?;
    let page = dev["verificationUriComplete"].as_str().or(dev["verificationUri"].as_str()).filter(|u| u.starts_with("https://")).ok_or("AWS did not return a sign-in page.")?;
    open(page, dev["userCode"].as_str().unwrap_or(""))?;
    let mut pause = dev["interval"].as_u64().unwrap_or(5).clamp(1, 30);
    let end = Instant::now() + Duration::from_secs(dev["expiresIn"].as_u64().unwrap_or(600).min(900));
    let token = loop {
        let wake = Instant::now() + Duration::from_secs(pause);
        while Instant::now() < wake {
            if cancel.load(Ordering::Relaxed) {
                return Err("Sign-in cancelled.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if Instant::now() > end {
            return Err("Sign-in was not finished in time. Try again.".into());
        }
        let (st, v, raw) = post("/token", json!({"clientId": app["clientId"], "clientSecret": app["clientSecret"], "deviceCode": dev["deviceCode"], "grantType": "urn:ietf:params:oauth:grant-type:device_code"}))?;
        if let Some(t) = v["accessToken"].as_str() {
            break t.to_string();
        }
        match v["error"].as_str().unwrap_or("") {
            "authorization_pending" => {}
            "slow_down" => pause += 5,
            "access_denied" => return Err("The request was refused on the AWS page.".into()),
            "expired_token" => return Err("Sign-in was not finished in time. Try again.".into()),
            _ => return Err(failure(st, &raw)),
        }
    };
    let mut s = Session { source: Source::Sso { region: region.into(), token, cache: Mutex::new(None) }, test_host, user: String::new(), roles: vec![] };
    let accounts = s.portal_list("/assignment/accounts?max_result=100", "accountList")?;
    for a in accounts.iter().take(300) {
        let id = a["accountId"].as_str().unwrap_or("").to_string();
        for r in s.portal_list(&format!("/assignment/roles?account_id={}&max_result=100", encode(&id)), "roleList").unwrap_or_default() {
            s.roles.push(Role { account: id.clone(), name: a["accountName"].as_str().unwrap_or(&id).into(), role: r["roleName"].as_str().unwrap_or("").into() });
        }
    }
    s.roles.sort_by_key(|r| (r.name.to_lowercase(), r.role.to_lowercase()));
    s.user = start.trim_start_matches("https://").split('/').next().unwrap_or("IAM Identity Center").into();
    Ok(s)
}

impl Session {
    /// The role to preselect: a read-only one where there is one.
    pub fn suggested(&self) -> usize {
        self.roles.iter().position(|r| ["readonly", "viewonly", "audit"].iter().any(|w| r.role.to_lowercase().contains(w))).unwrap_or(0)
    }

    fn portal(&self, path: &str) -> Result<Value, String> {
        let Source::Sso { region, token, .. } = &self.source else { return Err("Not signed in with IAM Identity Center.".into()) };
        let host = self.test_host.clone().unwrap_or(format!("https://portal.sso.{region}.amazonaws.com"));
        let mut r = agent().get(format!("{host}{path}")).header("x-amz-sso_bearer_token", token).call().map_err(|e| format!("Could not reach AWS: {e}"))?;
        let b = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
        if r.status().as_u16() == 401 {
            return Err("Your AWS sign-in has expired. Sign in again.".into());
        }
        if !r.status().is_success() {
            return Err(failure(r.status().as_u16(), &b));
        }
        serde_json::from_str(&b).map_err(|e| e.to_string())
    }
    fn portal_list(&self, path: &str, field: &str) -> Result<Vec<Value>, String> {
        let (mut out, mut next) = (vec![], String::new());
        for _ in 0..50 {
            let v = self.portal(&format!("{path}{next}"))?;
            out.extend(v[field].as_array().cloned().unwrap_or_default());
            match v["nextToken"].as_str().filter(|t| !t.is_empty()) {
                Some(t) => next = format!("&next_token={}", encode(t)),
                None => break,
            }
        }
        Ok(out)
    }

    fn keys(&self, role: usize) -> Result<Keys, String> {
        match &self.source {
            Source::Keys(k) => Ok(k.clone()),
            Source::Sso { cache, .. } => {
                let mut c = cache.lock().unwrap();
                if let Some((r, k, until)) = &*c {
                    if *r == role && *until > Instant::now() {
                        return Ok(k.clone());
                    }
                }
                let r = self.roles.get(role).ok_or("Choose an account and role first.")?;
                let v = self.portal(&format!("/federation/credentials?role_name={}&account_id={}", encode(&r.role), encode(&r.account)))?;
                let g = |k: &str| v["roleCredentials"][k].as_str().unwrap_or("").to_string();
                let k = Keys { id: g("accessKeyId"), secret: g("secretAccessKey"), token: g("sessionToken") };
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
                let life = v["roleCredentials"]["expiration"].as_u64().unwrap_or(0).saturating_sub(now) / 1000;
                *c = Some((role, k.clone(), Instant::now() + Duration::from_secs(life.saturating_sub(120))));
                Ok(k)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn send(&self, method: &str, service: &str, region: &str, role: usize, path: &str, query: &str, extra: &[(&str, &str)], body: &str) -> Result<String, String> {
        if !region_ok(region) {
            return Err("Choose a region first.".into());
        }
        let keys = self.keys(role)?;
        // CloudFront is global and signed for us-east-1.
        let (host, region) = match service {
            "cloudfront" => ("cloudfront.amazonaws.com".to_string(), "us-east-1"),
            _ => (format!("{service}.{region}.amazonaws.com"), region),
        };
        let mut tries = 0;
        loop {
            let at = stamp(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs());
            let mut headers: Vec<(String, String)> = extra.iter().map(|h| (h.0.into(), h.1.into())).collect();
            headers.push(("x-amz-content-sha256".into(), hex(&Sha256::digest(body.as_bytes()))));
            if !keys.token.is_empty() {
                headers.push(("x-amz-security-token".into(), keys.token.clone()));
            }
            let auth = sign(&Request { method, host: &host, path, query, headers: headers.clone(), body }, &keys, region, service, &at);
            let base = self.test_host.clone().unwrap_or(format!("https://{host}"));
            let url = format!("{base}{path}{}{query}", if query.is_empty() { "" } else { "?" });
            let headers: Vec<(String, String)> = headers.into_iter().chain([("x-amz-date".into(), at), ("authorization".into(), auth), ("x-test-service".into(), service.into())]).filter(|h| self.test_host.is_some() || h.0 != "x-test-service").collect();
            let sent = if method == "GET" {
                headers.iter().fold(agent().get(&url), |r, h| r.header(&h.0, &h.1)).call()
            } else {
                headers.iter().fold(agent().post(&url), |r, h| r.header(&h.0, &h.1)).send(body)
            };
            let mut r = sent.map_err(|e| format!("Could not reach AWS {service} in {region}: {e}"))?;
            let status = r.status().as_u16();
            let text = r.body_mut().with_config().limit(64 << 20).read_to_string().map_err(|e| e.to_string())?;
            if status < 300 {
                return Ok(text);
            }
            if (status == 429 || status == 503 || text.contains("Throttling") || text.contains("RequestLimitExceeded")) && tries < 5 {
                std::thread::sleep(Duration::from_millis(400 << tries));
                tries += 1;
                continue;
            }
            return Err(failure(status, &text));
        }
    }

    fn query(&self, service: &str, region: &str, role: usize, action: &str, version: &str, args: &[(&str, &str)]) -> Result<Value, String> {
        let mut body = format!("Action={action}&Version={version}");
        for (k, v) in args {
            body += &format!("&{k}={}", encode(v));
        }
        parse_xml(&self.send("POST", service, region, role, "/", "", &[("content-type", "application/x-www-form-urlencoded; charset=utf-8")], &body)?, service == "ec2")
    }

    /// Repeat a query action until there are no more pages, joining the list in `field`.
    #[allow(clippy::too_many_arguments)]
    fn pages(&self, service: &str, region: &str, role: usize, action: &str, version: &str, args: &[(&str, &str)], field: &str, (given, send): (&str, &str)) -> Result<Value, String> {
        let (mut out, mut next) = (vec![], String::new());
        for _ in 0..200 {
            let mut a = args.to_vec();
            if !next.is_empty() {
                a.push((send, &next));
            }
            let v = self.query(service, region, role, action, version, &a)?;
            out.extend(v[field].as_array().cloned().unwrap_or_default());
            match v[given].as_str().filter(|s| !s.is_empty()) {
                Some(n) => next = n.to_string(),
                None => break,
            }
        }
        Ok(json!({ field: out }))
    }

    /// JSON services: either a POST with a target header, or a plain GET.
    #[allow(clippy::too_many_arguments)]
    fn json(&self, service: &str, region: &str, role: usize, call: Result<(&str, &str), &str>, field: &str, given: &str, send: &str) -> Result<Value, String> {
        let (mut out, mut next) = (vec![], String::new());
        for _ in 0..200 {
            let t = match call {
                Ok((target, kind)) => {
                    let body = if next.is_empty() { json!({}) } else { json!({ send: next }) }.to_string();
                    self.send("POST", service, region, role, "/", "", &[("content-type", kind), ("x-amz-target", target)], &body)?
                }
                Err(path) => self.send("GET", service, region, role, path, &if next.is_empty() { String::new() } else { format!("{send}={}", encode(&next)) }, &[("accept", "application/json")], "")?,
            };
            let v: Value = serde_json::from_str(&t).map_err(|e| format!("Unexpected answer from AWS: {e}"))?;
            if field.is_empty() {
                return Ok(v);
            }
            out.extend(v[field].as_array().cloned().unwrap_or_default());
            match v[given].as_str().filter(|s| !s.is_empty()) {
                Some(n) => next = n.to_string(),
                None => break,
            }
        }
        Ok(json!({ field: out }))
    }
}

/// Answers the same questions as the `aws` CLI, from the service APIs.
pub struct Api {
    pub session: Arc<Session>,
    pub region: String,
    pub role: usize,
}

impl Runner for Api {
    fn run(&self, args: &[&str]) -> Result<Value, String> {
        if !read_only(args) {
            return Err(format!("Refused to run a command that is not read-only: {}", args.join(" ")));
        }
        let (s, r, role) = (&self.session, self.region.as_str(), self.role);
        let value = args.get(3).copied().unwrap_or("");
        let cmd = args.get(..2).map(|a| a.join(" ")).unwrap_or_default();
        if let Some(verb) = cmd.strip_prefix("ec2 ") {
            let action: String = verb.split('-').map(upper).collect();
            let field = action.trim_start_matches("Describe").to_string();
            let field = if field == "Instances" { "Reservations" } else { &field };
            return s.pages("ec2", r, role, &action, "2016-11-15", &[], field, ("NextToken", "NextToken"));
        }
        let marker = ("Marker", "Marker");
        let elb = ("NextMarker", "Marker");
        let v = match cmd.as_str() {
            "sts get-caller-identity" => s.query("sts", r, role, "GetCallerIdentity", "2011-06-15", &[])?,
            "elbv2 describe-load-balancers" => s.pages("elasticloadbalancing", r, role, "DescribeLoadBalancers", "2015-12-01", &[], "LoadBalancers", elb)?,
            "elbv2 describe-target-groups" => s.pages("elasticloadbalancing", r, role, "DescribeTargetGroups", "2015-12-01", &[], "TargetGroups", elb)?,
            "elbv2 describe-target-health" => s.query("elasticloadbalancing", r, role, "DescribeTargetHealth", "2015-12-01", &[("TargetGroupArn", value)])?,
            "rds describe-db-instances" => s.pages("rds", r, role, "DescribeDBInstances", "2014-10-31", &[], "DBInstances", marker)?,
            "elasticache describe-cache-clusters" => s.pages("elasticache", r, role, "DescribeCacheClusters", "2015-02-02", &[], "CacheClusters", marker)?,
            "sns list-topics" => s.pages("sns", r, role, "ListTopics", "2010-03-31", &[], "Topics", ("NextToken", "NextToken"))?,
            "sqs list-queues" => s.json("sqs", r, role, Ok(("AmazonSQS.ListQueues", "application/x-amz-json-1.0")), "QueueUrls", "NextToken", "NextToken")?,
            "dynamodb list-tables" => s.json("dynamodb", r, role, Ok(("DynamoDB_20120810.ListTables", "application/x-amz-json-1.0")), "TableNames", "LastEvaluatedTableName", "ExclusiveStartTableName")?,
            "ecs list-clusters" => s.json("ecs", r, role, Ok(("AmazonEC2ContainerServiceV20141113.ListClusters", "application/x-amz-json-1.1")), "clusterArns", "nextToken", "nextToken")?,
            "lambda list-functions" => s.json("lambda", r, role, Err("/2015-03-31/functions/"), "Functions", "NextMarker", "Marker")?,
            "lambda list-event-source-mappings" => s.json("lambda", r, role, Err("/2015-03-31/event-source-mappings/"), "EventSourceMappings", "NextMarker", "Marker")?,
            "eks list-clusters" => s.json("eks", r, role, Err("/clusters"), "clusters", "nextToken", "nextToken")?,
            "eks describe-cluster" => s.json("eks", r, role, Err(&format!("/clusters/{}", encode(value))), "", "", "")?,
            "apigateway get-rest-apis" => {
                let v = s.json("apigateway", r, role, Err("/restapis"), "item", "position", "position")?;
                json!({"items": v["item"]})
            }
            "apigatewayv2 get-apis" => {
                let v = s.json("apigateway", r, role, Err("/v2/apis"), "items", "nextToken", "nextToken")?;
                let items: Vec<Value> = v["items"].as_array().into_iter().flatten().map(|a| json!({"ApiId": a["apiId"], "Name": a["name"], "ProtocolType": a["protocolType"]})).collect();
                json!({ "Items": items })
            }
            "s3api list-buckets" => parse_xml(&s.send("GET", "s3", r, role, "/", "", &[], "")?, false)?,
            "cloudfront list-distributions" => {
                let (mut all, mut next) = (vec![], String::new());
                for _ in 0..50 {
                    let q = if next.is_empty() { String::new() } else { format!("Marker={}", encode(&next)) };
                    let v = parse_xml(&s.send("GET", "cloudfront", r, role, "/2020-05-31/distribution", &q, &[], "")?, false)?;
                    let l = &v["DistributionList"];
                    all.extend(l["Items"].as_array().cloned().unwrap_or_default());
                    match l["NextMarker"].as_str().filter(|n| !n.is_empty() && l["IsTruncated"] == true) {
                        Some(n) => next = n.to_string(),
                        None => break,
                    }
                }
                json!({"DistributionList": {"Items": all}})
            }
            c => return Err(format!("Not supported without the AWS CLI: {c}")),
        };
        Ok(v)
    }
}

/// Role names are shown in a list; keep ids tidy.
pub fn label(r: &Role) -> String {
    if plain_id(&r.name) && r.name == r.account { format!("{} / {}", r.account, r.role) } else { format!("{} / {}", r.name, r.role) }
}
