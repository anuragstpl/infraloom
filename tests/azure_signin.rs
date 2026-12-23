//! The whole in-app Azure sign-in and import against a local stand-in for Microsoft's servers.
use infraloom::azure::{self, Arm, Hosts};
use infraloom::cloud::{self, Cloud, Runner};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

fn unpct(s: &str) -> String {
    infraloom::drawio::unpercent(s.replace('+', " ").as_bytes())
}
fn form(s: &str) -> HashMap<String, String> {
    s.split('&').filter_map(|p| p.split_once('=')).map(|(a, b)| (a.into(), unpct(b))).collect()
}
fn get(url: &str) -> String {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').map_or((rest, String::new()), |(h, p)| (h, p.into()));
    let mut s = TcpStream::connect(host.replace("localhost", "127.0.0.1")).unwrap();
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut o = String::new();
    s.read_to_string(&mut o).unwrap();
    o
}

const S: &str = "/subscriptions/sub-1/resourceGroups";
fn arm(path: &str) -> Value {
    let vnet = format!("{S}/rg-shop/providers/Microsoft.Network/virtualNetworks/vnet-shop");
    let nic = format!("{S}/rg-shop/providers/Microsoft.Network/networkInterfaces/web-nic");
    let vm = format!("{S}/rg-shop/providers/Microsoft.Compute/virtualMachines/web");
    let value = if path.ends_with("virtualNetworks") {
        json!([{"id": vnet, "name": "vnet-shop", "location": "southeastasia", "properties": {"addressSpace": {"addressPrefixes": ["10.1.0.0/16"]},
            "subnets": [{"id": format!("{vnet}/subnets/web"), "name": "web", "properties": {"addressPrefix": "10.1.1.0/24"}}], "virtualNetworkPeerings": []}}])
    } else if path.ends_with("networkInterfaces") {
        json!([{"id": nic, "properties": {"ipConfigurations": [{"id": "x", "name": "ip", "properties": {"privateIPAddress": "10.1.1.4", "subnet": {"id": format!("{vnet}/subnets/web")}}}]}}])
    } else if path.ends_with("virtualMachines") {
        json!([{"id": vm, "name": "web", "zones": ["1"], "properties": {"hardwareProfile": {"vmSize": "Standard_D2s_v5"}, "storageProfile": {"osDisk": {"osType": "Linux"}}, "networkProfile": {"networkInterfaces": [{"id": nic, "properties": {"primary": true}}]}}}])
    } else if path.ends_with("loadBalancers") {
        json!([{"id": format!("{S}/rg-shop/providers/Microsoft.Network/loadBalancers/lb"), "name": "lb", "sku": {"name": "Standard"}, "properties": {"frontendIPConfigurations": [{"properties": {"subnet": {"id": format!("{vnet}/subnets/web")}}}],
            "backendAddressPools": [{"properties": {"backendIPConfigurations": [{"id": format!("{nic}/ipConfigurations/ip")}]}}]}}])
    } else if path.ends_with("/resources") {
        json!([{"id": format!("{S}/rg-shop/providers/Microsoft.KeyVault/vaults/kv"), "name": "kv", "type": "Microsoft.KeyVault/vaults"}])
    } else {
        json!([])
    };
    json!({ "value": value })
}

#[test]
fn sign_in_and_import_without_the_azure_cli() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let challenge: Arc<Mutex<String>> = Arc::default();
    let (seen2, challenge2, base2) = (seen.clone(), challenge.clone(), base.clone());
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let (mut b, mut k) = (vec![], [0; 4096]);
            let (head, body) = loop {
                let n = c.read(&mut k).unwrap();
                b.extend_from_slice(&k[..n]);
                let t = String::from_utf8_lossy(&b).to_string();
                if let Some((h, r)) = t.split_once("\r\n\r\n") {
                    let len: usize = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|x| x.parse().unwrap())).unwrap_or(0);
                    if r.len() >= len {
                        break (h.to_string(), r.to_string());
                    }
                }
            };
            let line = head.lines().next().unwrap().to_string();
            let path = line.split(' ').nth(1).unwrap().to_string();
            seen2.lock().unwrap().push(line.clone());
            let (status, v) = if path.contains("/oauth2/v2.0/token") {
                let f = form(&body);
                let tenant = path.split('/').nth(1).unwrap();
                if f["grant_type"] == "authorization_code" {
                    use sha2::Digest;
                    let sum = infraloom::export::base64(&sha2::Sha256::digest(f["code_verifier"].as_bytes()));
                    assert_eq!(sum.trim_end_matches('=').replace('+', "-").replace('/', "_"), *challenge2.lock().unwrap(), "PKCE");
                    assert_eq!(f["code"], "the-code");
                    let claims = infraloom::export::base64(br#"{"preferred_username":"ana@contoso.com","tid":"home"}"#);
                    (200, json!({"access_token": "at-home", "refresh_token": "rt", "expires_in": 3600, "id_token": format!("h.{}.s", claims.trim_end_matches('='))}))
                } else if tenant == "strict" {
                    (400, json!({"error": "invalid_grant", "error_description": "AADSTS50076: extra verification needed\nTrace: 1"}))
                } else {
                    assert_eq!(f["refresh_token"], "rt");
                    (200, json!({"access_token": format!("at-{tenant}"), "refresh_token": "rt", "expires_in": 3600}))
                }
            } else {
                let auth = head.lines().find_map(|l| l.to_lowercase().strip_prefix("authorization: bearer ").map(String::from)).expect("token sent");
                let p = path.split('?').next().unwrap();
                match (p, auth.as_str()) {
                    ("/tenants", _) => (200, json!({"value": [{"tenantId": "home"}, {"tenantId": "other", "displayName": "Other"}, {"tenantId": "strict", "displayName": "Strict"}]})),
                    ("/subscriptions", "at-home") if path.contains("page=2") => (200, json!({"value": [{"subscriptionId": "sub-1", "displayName": "Prod", "state": "Enabled"}]})),
                    ("/subscriptions", "at-home") => (200, json!({"value": [{"subscriptionId": "sub-0", "displayName": "Old", "state": "Disabled"}], "nextLink": format!("{base2}/subscriptions?page=2")})),
                    ("/subscriptions", "at-other") => (200, json!({"value": [{"subscriptionId": "sub-2", "displayName": "Dev", "state": "Enabled"}]})),
                    (p, "at-home") if p.starts_with("/subscriptions/sub-1/") && p.ends_with("privateEndpoints") => (403, json!({"error": {"message": "no access"}})),
                    ("/subscriptions/sub-1/resourcegroups", "at-home") => (200, json!({"value": [{"name": "rg-shop"}, {"name": "Data"}]})),
                    (p, "at-home") if p.starts_with("/subscriptions/sub-1/") => (200, arm(p)),
                    (p, "at-other") if p.starts_with("/subscriptions/sub-2/") => (200, json!({"value": [], "nextLink": "https://evil.example/steal"})),
                    x => panic!("unexpected request {x:?}"),
                }
            };
            let t = v.to_string();
            write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{t}", t.len()).unwrap();
        }
    });

    let hosts = Hosts { login: base.clone(), arm: base.clone() };
    let s = azure::sign_in(hosts, "", "", &AtomicBool::new(false), |url| {
        assert!(url.starts_with(&format!("{base}/organizations/oauth2/v2.0/authorize?")));
        let q = form(url.split_once('?').unwrap().1);
        assert_eq!(q["code_challenge_method"], "S256");
        *challenge.lock().unwrap() = q["code_challenge"].clone();
        std::thread::spawn(move || {
            let r = &q["redirect_uri"];
            assert!(r.starts_with("http://localhost:"));
            assert!(get(&format!("{r}/favicon.ico")).starts_with("HTTP/1.1 404"));
            assert!(get(&format!("{r}/?code=forged&state=wrong")).starts_with("HTTP/1.1 404"), "answers we did not ask for are ignored");
            assert!(get(&format!("{r}/?code=the-code&state={}", q["state"])).contains("You are signed in"));
        });
        Ok(())
    })
    .unwrap();
    assert_eq!(s.user, "ana@contoso.com");
    assert_eq!(s.subscriptions.iter().map(|s| (s.name.as_str(), s.tenant.as_str())).collect::<Vec<_>>(), [("Dev", "other"), ("Prod", "home")]);
    assert!(s.notes.len() == 1 && s.notes[0].contains("Strict") && s.notes[0].contains("AADSTS50076"));

    let session = Arc::new(s);
    assert_eq!(session.resource_groups("sub-1").unwrap(), ["Data", "rg-shop"]);
    assert!(session.resource_groups("nope").is_err());
    let r = Arm { session: session.clone(), subscription: "sub-1".into() };
    let inv = cloud::scan(Cloud::Azure, &r, "", &|_| {}).unwrap();
    assert_eq!(inv.notes.len(), 1, "one listing is forbidden, the rest still arrive: {:?}", inv.notes);
    assert!(inv.notes[0].contains("Reader"));
    let p = cloud::to_page(&inv, "x", true);
    let by = |l: &str| p.nodes.iter().find(|n| n.label == l && !n.is_box()).unwrap();
    let vm = by("web");
    assert_eq!((vm.props["size"].as_str(), vm.props["private_ip"].as_str(), vm.props["os"].as_str()), ("Standard_D2s_v5", "10.1.1.4", "Linux"));
    assert_eq!(p.node(vm.parent.as_ref().unwrap()).unwrap().kind, "azure.subnet");
    assert!(p.edges.iter().any(|e| e.from == by("lb").id && e.to == vm.id));
    assert_eq!(by("kv").kind, "azure.key_vault");

    // Narrowing to a resource group, including names that need escaping.
    cloud::scan(Cloud::Azure, &r, "my rg/../x", &|_| {}).unwrap();
    assert!(seen.lock().unwrap().iter().any(|l| l.contains("/resourceGroups/my%20rg%2F..%2Fx/resources")));
    assert!(seen.lock().unwrap().iter().all(|l| l.starts_with("GET ") || l.contains("/oauth2/")), "only reads");

    let other = Arm { session, subscription: "sub-2".into() };
    assert!(other.run(&["vm", "list"]).unwrap_err().contains("unexpected address"));
    assert!(other.run(&["vm", "delete"]).unwrap_err().contains("not read-only"));
}

#[test]
fn refusals_and_cancel() {
    let hosts = || Hosts { login: "http://127.0.0.1:1".into(), arm: "http://127.0.0.1:1".into() };
    let denied = azure::sign_in(hosts(), "", "", &AtomicBool::new(false), |url| {
        let q = form(url.split_once('?').unwrap().1);
        std::thread::spawn(move || get(&format!("{}/?error=access_denied&error_description=x&state={}", q["redirect_uri"], q["state"])));
        Ok(())
    });
    assert!(denied.err().unwrap().contains("cancelled"));
    assert!(azure::sign_in(hosts(), "", "", &AtomicBool::new(true), |_| Ok(())).err().unwrap().contains("cancelled"));
    assert!(azure::sign_in(hosts(), "", "a/b?c", &AtomicBool::new(false), |_| panic!("must not open")).is_err());
}
