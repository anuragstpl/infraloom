//! Sign in to Azure from inside the app and read resources over the Azure Resource Manager API.
//!
//! OAuth 2.0 authorization code flow with PKCE: the system browser shows Microsoft's own page and hands a
//! one-time code back to a listener on this computer. Passwords never reach InfraLoom, and tokens stay in
//! memory until sign-out or exit.
use crate::cloud::{read_only, Runner};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Microsoft's shared public client for developer tools (the one the Azure CLI and Azure SDKs use).
/// Organisations can enter their own app registration instead.
pub const DEFAULT_CLIENT: &str = "04b07795-8ddb-461a-bbee-02f9e1bf7b46";
const SCOPE: &str = "https://management.azure.com/.default offline_access openid profile";

#[derive(Clone, Debug)]
pub struct Hosts {
    pub login: String,
    pub arm: String,
}
impl Default for Hosts {
    fn default() -> Self {
        // Development builds can be pointed at a local stand-in; release builds never can.
        #[cfg(debug_assertions)]
        if let Ok(u) = std::env::var("INFRALOOM_TEST_AZURE") {
            return Hosts { login: u.clone(), arm: u };
        }
        Hosts { login: "https://login.microsoftonline.com".into(), arm: "https://management.azure.com".into() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subscription {
    pub id: String,
    pub name: String,
    pub tenant: String,
}

struct Token {
    access: String,
    until: Instant,
}

pub struct Session {
    hosts: Hosts,
    client: String,
    refresh: Mutex<String>,
    tokens: Mutex<HashMap<String, Token>>,
    pub user: String,
    pub subscriptions: Vec<Subscription>,
    /// Directories that could not be read, for example because they ask for extra verification.
    pub notes: Vec<String>,
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).http_status_as_error(false).max_redirects(0).build().new_agent()
}

fn b64url(d: &[u8]) -> String {
    crate::export::base64(d).trim_end_matches('=').replace('+', "-").replace('/', "_")
}
fn random() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(b64url(&b))
}
pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
fn decode(s: &str) -> String {
    crate::drawio::unpercent(s.replace('+', " ").as_bytes())
}
/// Directory and client ids end up in URLs, so only accept what they can look like.
pub fn plain_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

/// Run the whole browser sign-in. `open` receives the address to show.
pub fn sign_in(hosts: Hosts, client: &str, tenant: &str, cancel: &AtomicBool, open: impl FnOnce(&str) -> Result<(), String>) -> Result<Session, String> {
    let client = if client.trim().is_empty() { DEFAULT_CLIENT } else { client.trim() };
    let tenant = if tenant.trim().is_empty() { "organizations" } else { tenant.trim() };
    if !plain_id(client) || !plain_id(tenant) {
        return Err("The directory or application ID contains characters that are not allowed.".into());
    }
    let v4 = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Could not listen for the browser's answer: {e}"))?;
    let port = v4.local_addr().map_err(|e| e.to_string())?.port();
    // Browsers may resolve localhost to either address.
    let mut doors = vec![v4];
    doors.extend(TcpListener::bind(("::1", port)).ok());
    for d in &doors {
        d.set_nonblocking(true).map_err(|e| e.to_string())?;
    }
    let redirect = format!("http://localhost:{port}");
    let (state, verifier) = (random()?, random()?);
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    open(&format!(
        "{}/{tenant}/oauth2/v2.0/authorize?client_id={client}&response_type=code&response_mode=query&redirect_uri={}&scope={}&state={state}&code_challenge={challenge}&code_challenge_method=S256&prompt=select_account",
        hosts.login,
        encode(&redirect),
        encode(SCOPE)
    ))?;
    let code = wait_for_code(&doors, &state, cancel)?;
    drop(doors);

    let t = token(&hosts, tenant, &[("client_id", client), ("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &redirect), ("code_verifier", &verifier), ("scope", SCOPE)])?;
    let claims = t["id_token"].as_str().and_then(|j| j.split('.').nth(1)).and_then(|p| crate::drawio::unbase64(&p.replace('-', "+").replace('_', "/"))).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
    let user = ["preferred_username", "email", "name"].iter().find_map(|k| claims[k].as_str()).unwrap_or("Microsoft account").to_string();
    let home = claims["tid"].as_str().filter(|t| plain_id(t)).unwrap_or(tenant).to_string();
    let mut s = Session { hosts, client: client.into(), refresh: Mutex::new(String::new()), tokens: Mutex::default(), user, subscriptions: vec![], notes: vec![] };
    s.keep(&home, &t)?;
    s.find_subscriptions(&home)?;
    Ok(s)
}

fn wait_for_code(doors: &[TcpListener], state: &str, cancel: &AtomicBool) -> Result<String, String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(300) {
        if cancel.load(Ordering::Relaxed) {
            return Err("Sign-in cancelled.".into());
        }
        for d in doors {
            if let Ok((s, _)) = d.accept() {
                if let Some(r) = answer(s, state) {
                    return r;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    Err("Sign-in was not finished within five minutes. Try again.".into())
}

/// Handle one browser request. Anything that is not our answer is ignored.
fn answer(mut s: TcpStream, state: &str) -> Option<Result<String, String>> {
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let (mut buf, mut k) = (vec![], [0u8; 2048]);
    while buf.len() < 32_768 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match s.read(&mut k) {
            Ok(n) if n > 0 => buf.extend_from_slice(&k[..n]),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let query = text.strip_prefix("GET /").and_then(|r| r.split(' ').next()).and_then(|p| p.split_once('?')).map(|q| q.1.to_string()).unwrap_or_default();
    let q: HashMap<String, String> = query.split('&').filter_map(|p| p.split_once('=')).map(|(a, b)| (a.to_string(), decode(b))).collect();
    let mut say = |status: &str, title: &str, body: &str| {
        let h = format!("<!doctype html><meta charset=utf-8><title>InfraLoom</title><body style='font:16px system-ui;max-width:32em;margin:18vh auto;color:#20293a'><h1 style='font-size:24px'>{title}</h1><p>{body}</p>");
        let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{h}", h.len());
    };
    if q.get("state").map(String::as_str) != Some(state) {
        say("404 Not Found", "Nothing here", "This address only completes a sign-in started from InfraLoom.");
        return None;
    }
    if let Some(c) = q.get("code") {
        say("200 OK", "You are signed in", "You can close this tab and go back to InfraLoom.");
        return Some(Ok(c.clone()));
    }
    say("200 OK", "Sign-in did not finish", "Go back to InfraLoom for details.");
    Some(Err(explain(q.get("error").map_or("", |e| e), q.get("error_description").map_or("", |e| e))))
}

fn explain(code: &str, text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    match code {
        "access_denied" => "Sign-in was cancelled or refused in the browser.".into(),
        _ if line.contains("AADSTS65001") || line.contains("AADSTS90094") => "Your organisation needs an administrator to approve this app. Ask for approval, or enter your own application ID under Sign-in options.".into(),
        _ if line.contains("AADSTS53003") || line.contains("AADSTS50105") => format!("Your organisation's access policy blocked this sign-in. {line}"),
        _ if line.is_empty() => format!("Microsoft refused the sign-in ({code})."),
        _ => format!("Microsoft refused the sign-in: {line}"),
    }
}

fn token(h: &Hosts, tenant: &str, form: &[(&str, &str)]) -> Result<Value, String> {
    let url = format!("{}/{tenant}/oauth2/v2.0/token", h.login);
    let mut r = agent().post(&url).send_form(form.iter().copied()).map_err(|e| format!("Could not reach Microsoft's sign-in service: {e}"))?;
    let ok = r.status().is_success();
    let v: Value = r.body_mut().read_json().map_err(|_| "Microsoft's sign-in service gave an unexpected answer.".to_string())?;
    if !ok || !v["access_token"].is_string() {
        return Err(explain(v["error"].as_str().unwrap_or(""), v["error_description"].as_str().unwrap_or("")));
    }
    Ok(v)
}

impl Session {
    fn keep(&self, tenant: &str, t: &Value) -> Result<String, String> {
        let access = t["access_token"].as_str().ok_or("No access token received")?.to_string();
        let life = t["expires_in"].as_u64().unwrap_or(3000).saturating_sub(120);
        if let Some(r) = t["refresh_token"].as_str() {
            *self.refresh.lock().unwrap() = r.into();
        }
        self.tokens.lock().unwrap().insert(tenant.into(), Token { access: access.clone(), until: Instant::now() + Duration::from_secs(life) });
        Ok(access)
    }

    fn access(&self, tenant: &str) -> Result<String, String> {
        if let Some(t) = self.tokens.lock().unwrap().get(tenant).filter(|t| t.until > Instant::now()) {
            return Ok(t.access.clone());
        }
        let r = self.refresh.lock().unwrap().clone();
        if r.is_empty() {
            return Err("Your sign-in has expired. Sign in again.".into());
        }
        let t = token(&self.hosts, tenant, &[("client_id", &self.client), ("grant_type", "refresh_token"), ("refresh_token", &r), ("scope", SCOPE)])?;
        self.keep(tenant, &t)
    }

    /// GET a management API path, following pages. Only ever reads.
    fn get(&self, tenant: &str, path: &str) -> Result<Vec<Value>, String> {
        let mut url = format!("{}{path}", self.hosts.arm);
        let mut out = vec![];
        for _ in 0..500 {
            // Never follow a page link that would carry the token to another host.
            if !url.starts_with(&format!("{}/", self.hosts.arm)) {
                return Err("Azure returned a page link to an unexpected address.".into());
            }
            let mut tries = 0;
            let v: Value = loop {
                let mut r = agent().get(&url).header("Authorization", format!("Bearer {}", self.access(tenant)?)).call().map_err(|e| format!("Could not reach Azure: {e}"))?;
                let status = r.status().as_u16();
                if status == 429 && tries < 4 {
                    tries += 1;
                    let wait = r.headers().get("retry-after").and_then(|h| h.to_str().ok()).and_then(|h| h.parse().ok()).unwrap_or(5u64);
                    std::thread::sleep(Duration::from_secs(wait.clamp(1, 60)));
                    continue;
                }
                let body = r.body_mut().with_config().limit(64 << 20).read_to_string().map_err(|e| e.to_string())?;
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                if status >= 400 {
                    let m = v["error"]["message"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string();
                    return Err(match status {
                        403 => format!("No permission. The Reader role is needed. {m}"),
                        404 => format!("Not found. {m}"),
                        _ => format!("Azure answered {status}. {m}"),
                    });
                }
                break v;
            };
            out.extend(v["value"].as_array().cloned().unwrap_or_default());
            match v["nextLink"].as_str().filter(|n| !n.is_empty()) {
                Some(n) => url = n.to_string(),
                None => return Ok(out),
            }
        }
        Err("Azure returned too many pages.".into())
    }

    /// Names of the resource groups this account can see in a subscription.
    pub fn resource_groups(&self, subscription: &str) -> Result<Vec<String>, String> {
        let s = self.subscriptions.iter().find(|s| s.id == subscription).ok_or("Choose a subscription first.")?;
        let v = self.get(&s.tenant, &format!("/subscriptions/{}/resourcegroups?api-version=2021-04-01", s.id))?;
        let mut names: Vec<String> = v.iter().filter_map(|g| g["name"].as_str().map(String::from)).collect();
        names.sort_by_key(|n| n.to_lowercase());
        Ok(names)
    }

    /// Subscriptions can live in several directories, each needing its own token.
    fn find_subscriptions(&mut self, home: &str) -> Result<(), String> {
        let mut tenants = vec![(home.to_string(), home.to_string())];
        for t in self.get(home, "/tenants?api-version=2020-01-01").unwrap_or_default() {
            if let Some(id) = t["tenantId"].as_str().filter(|i| plain_id(i) && *i != home) {
                tenants.push((id.into(), t["displayName"].as_str().unwrap_or(id).into()));
            }
        }
        let mut first_error = None;
        for (id, name) in tenants {
            match self.get(&id, "/subscriptions?api-version=2020-01-01") {
                Ok(v) => {
                    for s in v {
                        let (Some(sid), Some(n)) = (s["subscriptionId"].as_str().filter(|i| plain_id(i)), s["displayName"].as_str()) else { continue };
                        if s["state"] != "Disabled" && !self.subscriptions.iter().any(|x| x.id == sid) {
                            self.subscriptions.push(Subscription { id: sid.into(), name: n.into(), tenant: id.clone() });
                        }
                    }
                }
                Err(e) => {
                    self.notes.push(format!("Directory {name}: {e}"));
                    first_error.get_or_insert(e);
                }
            }
        }
        self.subscriptions.sort_by_key(|s| s.name.to_lowercase());
        match first_error {
            Some(e) if self.subscriptions.is_empty() => Err(e),
            _ => Ok(()),
        }
    }
}

/// Answers the same questions as the `az` CLI, from the REST API.
pub struct Arm {
    pub session: Arc<Session>,
    pub subscription: String,
}

impl Runner for Arm {
    fn run(&self, args: &[&str]) -> Result<Value, String> {
        if !read_only(args) {
            return Err(format!("Refused to run a command that is not read-only: {}", args.join(" ")));
        }
        let sub = self.session.subscriptions.iter().find(|s| s.id == self.subscription).ok_or("Choose a subscription first.")?;
        let flag = args.iter().position(|a| *a == "--resource-group");
        let group = flag.and_then(|i| args.get(i + 1)).map(|g| format!("/resourceGroups/{}", encode(g))).unwrap_or_default();
        let verb = args[..flag.unwrap_or(args.len())].join(" ");
        let (path, api) = match verb.as_str() {
            "account show" => return Ok(json!({"id": sub.id, "name": sub.name})),
            "resource list" => ("/resources", "2021-04-01"),
            "network vnet list" => ("/providers/Microsoft.Network/virtualNetworks", "2023-09-01"),
            "network nic list" => ("/providers/Microsoft.Network/networkInterfaces", "2023-09-01"),
            "network application-gateway list" => ("/providers/Microsoft.Network/applicationGateways", "2023-09-01"),
            "network lb list" => ("/providers/Microsoft.Network/loadBalancers", "2023-09-01"),
            "network private-endpoint list" => ("/providers/Microsoft.Network/privateEndpoints", "2023-09-01"),
            "vm list" => ("/providers/Microsoft.Compute/virtualMachines", "2023-09-01"),
            v => return Err(format!("Not supported without the Azure CLI: {v}")),
        };
        let v = self.session.get(&sub.tenant, &format!("/subscriptions/{}{group}{path}?api-version={api}", sub.id))?;
        Ok(Value::Array(v.into_iter().map(flatten).collect()))
    }
}

/// The CLI lifts everything under `properties` one level up; do the same so both sources look alike.
pub fn flatten(v: Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.into_iter().map(flatten).collect()),
        Value::Object(o) => {
            let mut out = Map::new();
            let mut inner = None;
            for (k, x) in o {
                match (k.as_str(), flatten(x)) {
                    ("properties", Value::Object(p)) => inner = Some(p),
                    (_, x) => {
                        out.insert(k, x);
                    }
                }
            }
            for (k, x) in inner.into_iter().flatten() {
                out.entry(k).or_insert(x);
            }
            Value::Object(out)
        }
        v => v,
    }
}

pub fn open_browser(url: &str) -> Result<(), String> {
    webbrowser::open(url).map_err(|e| format!("Could not open your browser: {e}"))
}
