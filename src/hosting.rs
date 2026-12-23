//! Shared and managed hosting: read sites, databases, mail and apps from cPanel or Plesk.
use crate::azure::{agent, encode};
use crate::cloud::Inventory;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Cpanel,
    Plesk,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Login {
    pub server: String,
    pub user: String,
    /// Password, or an API token / secret key when `token` is set.
    pub secret: String,
    pub token: bool,
}

pub struct Session {
    pub panel: Panel,
    base: String,
    auth: (&'static str, String),
    pub user: String,
    pub server: String,
}

/// `example.com` -> `https://example.com:2083`. Full addresses are accepted if they use https.
pub fn address(panel: Panel, s: &str) -> Result<String, String> {
    let s = s.trim().trim_end_matches('/');
    if s.starts_with("http://") {
        return Err("Use https. Over plain http your password could be read on the way.".into());
    }
    let host = s.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || "-.:[]".contains(c)) {
        return Err("Enter the server's name, such as server.example.com.".into());
    }
    let has_port = host.rsplit_once(':').is_some_and(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) && (!host.contains("::") || host.contains("]:")));
    let port = if panel == Panel::Cpanel { 2083 } else { 8443 };
    Ok(if has_port { format!("https://{host}") } else { format!("https://{host}:{port}") })
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// `test_base` replaces the address in tests.
pub fn sign_in(panel: Panel, l: &Login, test_base: Option<String>) -> Result<Session, String> {
    let base = match test_base {
        Some(b) => b,
        None => address(panel, &l.server)?,
    };
    let (user, secret) = (l.user.trim(), l.secret.trim());
    let needs_user = panel == Panel::Cpanel || !l.token;
    if secret.is_empty() || (needs_user && user.is_empty()) {
        return Err(if needs_user { "Enter your user name and password or token." } else { "Enter the API key." }.into());
    }
    if user.contains(':') || !user.chars().chain(secret.chars()).all(|c| !c.is_control()) || (l.token && !secret.chars().all(|c| c.is_ascii_graphic())) {
        return Err("The user name or token contains characters that are not allowed.".into());
    }
    let basic = || ("authorization", format!("Basic {}", crate::export::base64(format!("{user}:{secret}").as_bytes())));
    let auth = match (panel, l.token) {
        (Panel::Cpanel, true) => ("authorization", format!("cpanel {user}:{secret}")),
        (Panel::Plesk, true) => ("x-api-key", secret.to_string()),
        _ => basic(),
    };
    let server = base.trim_start_matches("https://").trim_start_matches("http://").split(':').next().unwrap_or("").to_string();
    let mut s = Session { panel, base, auth, user: user.into(), server };
    match panel {
        Panel::Cpanel => {
            s.cpanel("DomainInfo/list_domains")?;
        }
        Panel::Plesk => {
            let v = s.get("/api/v2/server")?;
            if let Some(h) = v["hostname"].as_str().filter(|h| !h.is_empty()) {
                s.server = h.into();
            }
        }
    }
    Ok(s)
}

impl Session {
    fn get(&self, path: &str) -> Result<Value, String> {
        let mut r = agent().get(format!("{}{path}", self.base)).header(self.auth.0, &self.auth.1).header("accept", "application/json").call().map_err(|e| {
            let m = e.to_string();
            if m.to_lowercase().contains("certificate") || m.contains("InvalidCertificate") || m.contains("UnknownIssuer") {
                "The server's security certificate is not trusted, so nothing was sent. Use the host name the certificate was issued for (your provider's panel address) instead of an IP address, or ask for a valid certificate.".to_string()
            } else {
                format!("Could not reach {}: {m}. Check the address, and that your network allows the panel's port.", self.base)
            }
        })?;
        let status = r.status().as_u16();
        let b = r.body_mut().with_config().limit(32 << 20).read_to_string().map_err(|e| e.to_string())?;
        match status {
            200..=299 => serde_json::from_str(&b).map_err(|_| "The server did not answer like a hosting panel. Check the address and port.".into()),
            401 => Err(if self.panel == Panel::Cpanel { "cPanel refused the sign-in. Check the user name and password. If two-factor sign-in is on, use an API token instead." } else { "Plesk refused the sign-in. The API needs an administrator account or an API key." }.into()),
            403 => Err("The panel does not allow this account to use its API. Your host may have turned it off.".into()),
            300..=399 => Err("The server redirected to another address. Enter the panel's final address.".into()),
            _ => Err(format!("The panel answered {status}.")),
        }
    }

    /// Call a cPanel UAPI function and return its data.
    fn cpanel(&self, call: &str) -> Result<Value, String> {
        let v = self.get(&format!("/execute/{call}"))?;
        let v = if v["result"].is_object() { &v["result"] } else { &v };
        if v["status"].as_i64() != Some(1) {
            return Err(list(&v["errors"]).map(text).next().unwrap_or("cPanel refused the request.".into()));
        }
        Ok(v["data"].clone())
    }

    pub fn scan(&self, progress: &dyn Fn(&str)) -> Result<Inventory, String> {
        let mut inv = Inventory { account: self.server.clone(), ..Default::default() };
        match self.panel {
            Panel::Cpanel => self.scan_cpanel(&mut inv, progress)?,
            Panel::Plesk => self.scan_plesk(&mut inv, progress)?,
        }
        Ok(inv)
    }

    fn scan_cpanel(&self, inv: &mut Inventory, progress: &dyn Fn(&str)) -> Result<(), String> {
        let root = format!("cpanel:{}/{}", self.server, self.user);
        let key = |k: &str, n: &str| format!("{root}/{k}/{}", n.to_lowercase());
        progress("Domains");
        let d = self.cpanel("DomainInfo/domains_data?format=hash")?;
        inv.covered.extend(["host.cpanel", "host.site"]);
        inv.add(&root, "host.cpanel", format!("{} on {}", self.user, self.server), None, &[("server", self.server.clone()), ("ip", text(&d["main_domain"]["ip"]))]);
        let up = Some(root.clone());
        let mut sites: Vec<(&Value, &str)> = vec![(&d["main_domain"], "main domain")];
        sites.extend(list(&d["addon_domains"]).map(|x| (x, "addon domain")));
        sites.extend(list(&d["sub_domains"]).map(|x| (x, "subdomain")));
        for (s, role) in sites {
            let n = text(&s["domain"]);
            // Addon domains also appear as technical subdomains; the first entry wins.
            if !n.is_empty() {
                inv.add(key("site", &n), "host.site", &n, up.clone(), &[("role", role.into()), ("document_root", text(&s["documentroot"])), ("php", text(&s["phpversion"]))]);
            }
        }
        for a in list(&d["parked_domains"]) {
            let n = a.as_str().map(String::from).unwrap_or_else(|| text(&a["domain"]));
            if !n.is_empty() {
                inv.add(key("site", &n), "host.site", &n, up.clone(), &[("role", "alias".into())]);
                inv.link(&key("site", &n), &key("site", &text(&d["main_domain"]["domain"])), "alias");
            }
        }
        for (what, call, engine) in [("MySQL databases", "Mysql/list_databases", "MySQL"), ("PostgreSQL databases", "Postgresql/list_databases", "PostgreSQL")] {
            progress(what);
            match self.cpanel(call) {
                Ok(v) => {
                    inv.covered.insert("host.database");
                    for x in list(&v) {
                        let n = text(&x["database"]);
                        let users = list(&x["users"]).map(text).collect::<Vec<_>>().join(", ");
                        inv.add(key(engine, &n), "host.database", &n, up.clone(), &[("engine", engine.into()), ("users", users)]);
                    }
                }
                // Most plans have no PostgreSQL; that is not worth reporting.
                Err(_) if engine == "PostgreSQL" => {}
                Err(e) => inv.notes.push(format!("{what}: {e}")),
            }
        }
        progress("Mailboxes");
        match self.cpanel("Email/list_pops") {
            Ok(v) => {
                inv.covered.insert("host.mail");
                let mut by: BTreeMap<String, usize> = BTreeMap::new();
                // Only counts are kept; addresses are personal data and not needed on a diagram.
                for x in list(&v) {
                    if let Some((_, dom)) = text(&x["email"]).split_once('@') {
                        *by.entry(dom.to_lowercase()).or_default() += 1;
                    }
                }
                self.mail(inv, by, &root);
            }
            Err(e) => inv.notes.push(format!("Mailboxes: {e}")),
        }
        progress("Applications");
        if let Ok(v) = self.cpanel("PassengerApps/list_applications") {
            inv.covered.insert("host.app");
            let apps: Vec<&Value> = v.as_object().map(|o| o.values().collect()).unwrap_or_else(|| list(&v).collect());
            for a in apps {
                let n = text(&a["name"]);
                inv.add(key("app", &n), "host.app", &n, up.clone(), &[("path", text(&a["path"])), ("base_uri", text(&a["base_uri"]))]);
                inv.link(&key("site", &text(&a["domain"])), &key("app", &n), text(&a["base_uri"]));
            }
        }
        inv.trim_links();
        Ok(())
    }

    fn mail(&self, inv: &mut Inventory, by: BTreeMap<String, usize>, root: &str) {
        for (dom, n) in by {
            let k = format!("{root}/mail/{dom}");
            inv.add(&k, "host.mail", format!("Mail for {dom}"), Some(root.into()), &[("mailboxes", n.to_string())]);
            inv.link(&format!("{root}/site/{dom}"), &k, "MX");
        }
    }

    fn scan_plesk(&self, inv: &mut Inventory, progress: &dyn Fn(&str)) -> Result<(), String> {
        let root = format!("plesk:{}", self.server);
        progress("Server");
        let s = self.get("/api/v2/server")?;
        inv.covered.insert("host.plesk");
        inv.add(&root, "host.plesk", &self.server, None, &[("version", text(&s["panel_version"])), ("platform", text(&s["platform"]))]);
        let up = Some(root.clone());
        progress("Domains");
        let v = self.get("/api/v2/domains")?;
        inv.covered.insert("host.site");
        let site = |n: &str| format!("{root}/site/{}", n.to_lowercase());
        for d in list(&v) {
            let n = text(&d["name"]);
            inv.add(site(&n), "host.site", &n, up.clone(), &[("hosting", text(&d["hosting_type"])), ("document_root", text(&d["www_root"]))]);
            // Each site's databases have to be asked for by domain.
            progress(&format!("Databases of {n}"));
            match self.get(&format!("/api/v2/databases?domain={}", encode(&n))) {
                Ok(dbs) => {
                    inv.covered.insert("host.database");
                    for b in list(&dbs) {
                        let engine = match text(&b["type"]).as_str() {
                            "mysql" => "MySQL".to_string(),
                            "postgresql" => "PostgreSQL".into(),
                            "mssql" => "SQL Server".into(),
                            o => o.to_string(),
                        };
                        let k = format!("{root}/db/{}", text(&b["id"]));
                        inv.add(&k, "host.database", text(&b["name"]), up.clone(), &[("engine", engine)]);
                        inv.link(&site(&n), &k, "SQL");
                    }
                }
                Err(e) => inv.notes.push(format!("Databases of {n}: {e}")),
            }
        }
        inv.trim_links();
        Ok(())
    }
}
