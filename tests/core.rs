use infraloom::model::*;
use infraloom::settings::{Endpoint, Provider};
use infraloom::{catalog, checks, cloud, drawio, dsl, export, icons, layout, llm, ops, panels, route, scene, templates, terraform};
use std::collections::HashSet;

fn page(text: &str) -> Page {
    dsl::build("t", text).unwrap()
}
fn titles(p: &Page) -> Vec<String> {
    checks::run(p).into_iter().map(|i| i.title).collect()
}

#[test]
fn catalog_is_complete() {
    assert!(catalog::all().len() > 400);
    for k in catalog::all() {
        assert!(catalog::LIBRARIES.iter().any(|l| l.0 == k.library), "{}", k.id);
        assert!(k.glyph.is_empty() || icons::has_glyph(k.glyph), "{} has unknown glyph {}", k.id, k.glyph);
        assert!(k.shape == catalog::Shape::Vector || !k.glyph.is_empty(), "{}", k.id);
    }
    for (said, id) in [("ec2", "aws.ec2"), ("azure.virtual_machine", "azure.vm"), ("Azure Key Vault", "azure.key_vault"), ("aws.rds", "aws.rds"), ("Amazon S3", "aws.s3"), ("flow.decision", "flow.decision"), ("aws.nat_gateway", "aws.nat")] {
        assert_eq!(catalog::resolve(said).map(|k| k.id), Some(id), "{said}");
    }
    assert!(catalog::resolve("zzz nonsense").is_none());
}

#[test]
fn vendor_icons_are_used_and_render() {
    let p = icons::Packs::bundled();
    for k in ["aws.ec2", "aws.vpc", "aws.nat", "aws.igw", "aws.alb", "aws.s3", "aws.lambda", "k8s.pod"] {
        assert!(p.key_for(k).is_some(), "{k} has no vendor icon");
    }
    assert!(p.icons[p.key_for("aws.ec2").unwrap()].svg.contains("Arch_Amazon-EC2_64"));
    let (mut bad, mut n) = (vec![], 0);
    for (k, i) in &p.icons {
        n += 1;
        if !icons::rasterize(&i.svg, 24).is_some_and(|b| b.iter().any(|x| *x > 0)) {
            bad.push(k);
        }
    }
    assert!(!p.has("azure"), "Microsoft's icons must not ship with the app");
    assert!(n > 700 && bad.is_empty(), "{n} icons, unreadable: {bad:?}");
}

#[test]
fn icon_pack_import() {
    let d = std::env::temp_dir().join(format!("il-icons-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let zip = d.join("Icon-package_07312026.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    let svg = |c: &str| format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><rect width='8' height='8' fill='{c}'/></svg>");
    use std::io::Write;
    for (n, c) in [("Architecture-Service-Icons/Arch_Compute/16/Arch_Amazon-EC2_16.svg", "red"), ("Architecture-Service-Icons/Arch_Compute/64/Arch_Amazon-EC2_64.svg", "blue"), ("Resource-Icons/Res_Networking/Res_Amazon-VPC_NAT-Gateway_48.svg", "green"), ("__MACOSX/x.svg", "black"), ("Arch_Compute/64/Arch_AWS-Brand-New_64.svg", "white")] {
        z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(svg(c).as_bytes()).unwrap();
    }
    z.start_file("../../evil.svg", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"not svg").unwrap();
    z.finish().unwrap();
    let mut p = icons::Packs::bundled();
    let before = p.icons.len();
    let (n, m) = p.import(&zip, &d.join("store")).unwrap();
    assert_eq!(n, 3);
    assert!(m > 100, "bundled icons stay available for the rest");
    assert!(p.icons[p.key_for("aws.ec2").unwrap()].svg.contains("blue"), "largest size wins");
    assert!(p.icons[p.key_for("aws.nat").unwrap()].svg.contains("green"));
    assert_eq!(p.icons.len(), before + 1);
    assert!(icons::Packs::load(&d.join("store")).icons[p.key_for("aws.ec2").unwrap()].svg.contains("blue"), "kept for next start");
    let _ = std::fs::remove_dir_all(d);
}

/// Same layout and file names as Microsoft's download.
#[test]
fn azure_icons_are_installed_on_request() {
    use std::io::Write;
    let d = std::env::temp_dir().join(format!("il-azure-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let zip = d.join("infraloom-azure-1.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    for n in ["compute/10021-icon-service-Virtual-Machine", "networking/10061-icon-service-Virtual-Networks", "security/10245-icon-service-Key-Vaults", "networking/10084-icon-service-Firewalls", "containers/10023-icon-service-Kubernetes-Services"] {
        z.start_file(format!("Azure_Public_Service_Icons/Icons/{n}.svg"), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 18 18'><rect width='18' height='18' fill='blue'/></svg>").unwrap();
    }
    z.finish().unwrap();
    let mut p = icons::Packs::bundled();
    p.import(&zip, &d.join("store")).unwrap();
    for k in ["azure.vm", "azure.vnet", "azure.key_vault", "azure.firewall", "azure.aks"] {
        assert!(p.key_for(k).is_some(), "{k} is not matched");
    }
    assert!(icons::Packs::load(&d.join("store")).has("azure"), "kept for next start");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn finds_vendor_download_links() {
    let h = r#"<a href="https://d1.awsstatic.com/x/Microsoft-PPTx-toolkits_1.zip">a</a><a href="https://d1.awsstatic.com/x/Icon-package_0731.58.zip">b</a>"#;
    assert_eq!(panels::icon_link(h, "https://d1.awsstatic.com/", "icon-package").unwrap(), "https://d1.awsstatic.com/x/Icon-package_0731.58.zip");
    assert!(panels::icon_link(h, "https://arch-center.azureedge.net/", "icons").is_none());
    let m = r#"<a href="https://arch-center.azureedge.net/icons/Azure_Public_Service_Icons_V25.zip" data-linktype="external">Download SVG icons</a>"#;
    assert_eq!(panels::icon_link(m, "https://arch-center.azureedge.net/", "icons").unwrap(), "https://arch-center.azureedge.net/icons/Azure_Public_Service_Icons_V25.zip");
}

#[test]
fn templates_round_trip_everywhere() {
    for t in templates::all() {
        let p = t.page();
        assert!(p.nodes.len() > 4);
        // Contents stay inside containers, siblings do not overlap.
        for n in &p.nodes {
            if let Some(b) = n.parent.as_ref().and_then(|b| p.node(b)) {
                assert!(b.rect().expand(1.0).contains_rect(n.outer()), "{}: {} leaves {}", t.name, n.id, b.id);
            }
            for o in p.nodes.iter().filter(|o| o.id > n.id && o.parent == n.parent) {
                assert!(!n.outer().shrink(1.0).intersects(o.outer().shrink(1.0)), "{}: {} overlaps {}", t.name, n.id, o.id);
            }
        }
        // Text form
        let again = dsl::apply(&p, &dsl::write(&p)).unwrap();
        assert_eq!(again, p, "{}", t.name);
        // Own format
        let d = Document { pages: vec![p.clone()], ..Default::default() };
        assert_eq!(Document::from_json(&d.to_json()).unwrap(), d);
        // draw.io
        let packs = icons::Packs::bundled();
        let back = drawio::read(&drawio::write(&d, &packs)).unwrap().pages.remove(0);
        assert_eq!(back.nodes.len(), p.nodes.len());
        assert_eq!(back.edges.len(), p.edges.len());
        for n in &p.nodes {
            let m = back.node(&n.id).unwrap_or_else(|| panic!("{} lost {}", t.name, n.id));
            assert_eq!((&m.kind, &m.label, &m.parent, &m.props, &m.body), (&n.kind, &n.label, &n.parent, &n.props, &n.body));
            assert!((m.x - n.x).abs() < 1.5 && (m.y - n.y).abs() < 1.5);
        }
        // Images
        let svg = export::svg(&p, scene::Theme::light(), &packs, true).unwrap();
        roxmltree::Document::parse(&svg).unwrap();
        assert!(export::png(&p, scene::Theme::dark(), &packs, false, 1.0).unwrap().starts_with(b"\x89PNG"));
        assert!(!export::mermaid(&p).is_empty());
        // The templates themselves should be good examples.
        let errs: Vec<_> = checks::run(&p).into_iter().filter(|i| i.level != checks::Level::Tip).collect();
        assert!(errs.is_empty(), "{}: {errs:?}", t.name);
    }
}

#[test]
fn dsl_errors_name_the_line() {
    for (t, e) in [("aws.ec2 a \"x", "Line 1"), ("\nnope.thing a", "Line 2: unknown"), ("aws.ec2 a\naws.ec2 a", "used twice"), ("aws.vpc v {", "closing"), ("}", "unexpected"), ("aws.ec2 a\na -> b", "not defined"), ("aws.ec2 a {\n}", "cannot contain")] {
        let r = dsl::parse(t).unwrap_err();
        assert!(r.contains(e), "{t:?} gave {r}");
    }
    let p = page("aws.ec2 a \"say \\\"hi\\\" \\\\ # not a comment\" note=\"two words\" # comment");
    assert_eq!(p.nodes[0].label, "say \"hi\" \\ # not a comment");
    assert_eq!(p.nodes[0].props["note"], "two words");
    assert_eq!(dsl::apply(&p, &dsl::write(&p)).unwrap(), p);
}

#[test]
fn model_operations() {
    let mut p = page("aws.vpc v \"V\" {\n aws.private_subnet s \"S\" {\n aws.ec2 a\n aws.ec2 b\n}\n}\na -> b");
    let d = p.descendants("v");
    assert_eq!(d.len(), 3);
    let at = p.node("a").unwrap().rect().min;
    p.translate(&HashSet::from(["v".into(), "a".into()]), eframe::egui::vec2(10.0, 5.0));
    assert_eq!(p.node("a").unwrap().rect().min, at + eframe::egui::vec2(10.0, 5.0), "moved once, not twice");
    let clip = p.extract(&HashSet::from(["s".to_string()]));
    let new = p.insert(&clip, eframe::egui::vec2(900.0, 0.0));
    assert_eq!((new.len(), p.nodes.len(), p.edges.len()), (1, 7, 2));
    p.node_mut("v").unwrap().collapsed = true;
    assert_eq!(p.stand_ins()["a"], "v");
    assert_eq!(route::route_page(&p, false).len(), 1, "connectors inside a collapsed container are hidden");
    p.delete(&HashSet::from(["v".to_string()]));
    assert_eq!((p.nodes.len(), p.edges.len()), (3, 1));

    // Damaged files are repaired, not trusted.
    let mut bad = Page::new("x");
    for (id, par) in [("a", "b"), ("b", "a"), ("a", "b"), ("c", "ghost")] {
        let mut n = Node::new(id, "shape.group", id, eframe::egui::pos2(f32::NAN, 0.0));
        n.parent = Some(par.into());
        bad.nodes.push(n);
    }
    bad.edges.push(Edge::new("", "a", "nobody", ""));
    bad.repair();
    assert_eq!((bad.nodes.len(), bad.edges.len()), (3, 0));
    route::route_page(&bad, false);
    layout::layout(&mut bad, Default::default());
}

#[test]
fn undo_redo() {
    let mut d = Document::default();
    let mut h = History::new(&d);
    d.pages[0].nodes.push(Node::new("a", "aws.ec2", "A", Default::default()));
    assert!(h.commit(&d) && !h.commit(&d));
    let one = d.clone();
    d.pages[0].name = "x".into();
    assert!(h.undo(&mut d));
    assert_eq!(d, one);
    assert!(h.redo(&mut d) && d.pages[0].name == "x" && !h.redo(&mut d));
    h.undo(&mut d);
    h.undo(&mut d);
    assert!(d.pages[0].nodes.is_empty() && !h.undo(&mut d));
}

#[test]
fn design_checks_find_real_mistakes() {
    let t = titles(&page(
        r#"
net.internet net "Internet"
aws.vpc v "Main" cidr=10.0.0.0/16 {
  aws.public_subnet p "Pub" cidr=10.0.1.0/24 zone=a {
    aws.rds db "Orders" multi_az=false encrypted=false
  }
  aws.private_subnet q "Priv" cidr=10.0.1.128/25 zone=a {
    aws.nat nat "NAT"
  }
  aws.private_subnet r "Off" cidr=10.9.0.0/24 zone=a
  aws.private_subnet s "Odd" cidr=10.0.5.7/24 zone=a
  aws.private_subnet w "Bad" cidr=hello zone=a
}
aws.vpc o "Other" cidr=10.0.128.0/17 {
}
aws.private_subnet lost "Lost" cidr=10.0.0.0/24
aws.alb lb "Front"
aws.ec2 key "AKIAIOSFODNN7EXAMPLE"
net -> db
v <-> o
"#,
    ));
    for want in ["Orders sits in a public subnet", "Orders is reachable from Internet", "Priv overlaps Pub", "Off is outside the range", "Odd: 10.0.5.7/24 has host bits", "“hello” is not a valid", "NAT is in a private subnet", "Main and Other are connected but overlap", "Lost is not inside", "Front has no web application firewall", "no internet gateway", "not Multi-AZ", "not encrypted", "single availability zone", "contain a credential"] {
        assert!(t.iter().any(|x| x.contains(want)), "missing {want:?} in {t:#?}");
    }
    let az = titles(&page("azure.vnet v \"v\" cidr=10.0.0.0/16 {\n azure.subnet f \"AzureFirewallSubnet\" cidr=10.0.0.0/27\n azure.subnet t \"tiny\" cidr=10.0.1.0/30\n}"));
    assert!(az.iter().any(|t| t.contains("needs at least a /26")) && az.iter().any(|t| t.contains("/30 is outside")));
}

#[test]
fn llm_replies_become_reviewable_edits() {
    let mut p = page("aws.vpc v \"V\" cidr=10.0.0.0/16 {\n aws.ec2 web \"Web\"\n}");
    let reply = r#"I'll add a database.
```json
{"ops":[{"op":"add_node","id":"data net","kind":"aws.private_subnet","label":"Data","parent":"v","props":{"cidr":"10.0.2.0/24"}},
{"op":"add_node","id":"db","kind":"aws.rds","label":"Orders","parent":"data_net","props":{"multi_az":true}},
{"op":"add_edge","from":"web","to":"db","label":"TCP 5432"},
{"op":"update_node","id":"web","props":{"instance_type":"t3.small"}},
{"op":"add_edge","from":"web","to":"ghost"},
{"op":"explode"}]}
```
Done."#;
    let (prose, o, bad) = llm::extract(reply);
    assert_eq!((prose.contains("json"), o.len(), bad.len()), (false, 5, 1));
    assert!(ops::describe(&o[0], &p, None).contains("Add Private Subnet “Data” in V"));
    let (touched, errs) = ops::apply(&mut p, &o);
    assert_eq!(errs.len(), 1);
    assert!(touched.contains("db"));
    assert_eq!(p.node("db").unwrap().parent.as_deref(), Some("data_net"));
    assert_eq!(p.node("db").unwrap().props["multi_az"], "true");
    let (v, s, d) = (p.node("v").unwrap().rect(), p.node("data_net").unwrap().rect(), p.node("db").unwrap().rect());
    assert!(v.contains_rect(s) && s.contains_rect(d));
    // A container cannot be moved into itself.
    let (_, errs) = ops::apply(&mut p, &llm::extract(r#"{"ops":[{"op":"update_node","id":"v","parent":"data_net"}]}"#).1);
    assert_eq!(errs.len(), 1);
    assert!(llm::extract("```json\n{\"ops\":[{\"op\": broken\n```").2[0].contains("not valid JSON"));
    assert_eq!(llm::extract("Just an answer with ```\ncode\n``` in it.").1.len(), 0);
}

#[test]
fn additions_do_not_disturb_the_drawing() {
    let t = templates::all().next().unwrap();
    let mut p = t.page();
    let o = llm::extract(r#"{"ops":[{"op":"add_node","id":"replica","kind":"aws.rds","label":"Replica","parent":"data_b"},{"op":"add_node","id":"alerts","kind":"aws.sns","label":"Alerts","parent":"region"},
      {"op":"add_node","id":"n1","kind":"aws.ec2","label":"N1","parent":"app_a"},{"op":"add_node","id":"n2","kind":"aws.ec2","label":"N2","parent":"app_a"},{"op":"add_node","id":"n3","kind":"aws.ec2","label":"N3","parent":"pub_a"}]}"#).1;
    let area = p.bounds().unwrap().area();
    ops::apply(&mut p, &o);
    assert!(p.bounds().unwrap().area() < area * 1.6, "containers must not balloon");
    for n in &p.nodes {
        if let Some(b) = n.parent.as_ref().and_then(|b| p.node(b)) {
            assert!(b.rect().expand(1.0).contains_rect(n.outer()), "{} leaves {}", n.id, b.id);
        }
        for o in p.nodes.iter().filter(|o| o.id > n.id && o.parent == n.parent) {
            assert!(!n.outer().shrink(1.0).intersects(o.outer().shrink(1.0)), "{} overlaps {}", n.id, o.id);
        }
    }
}

#[test]
fn prompt_leaves_out_ids_and_secrets() {
    let mut p = page("aws.ec2 a \"A\" private_ip=10.0.0.4");
    p.nodes[0].props.insert("cloud_id".into(), "i-0secret".into());
    p.nodes[0].props.insert("k".into(), "AKIAIOSFODNN7EXAMPLE".into());
    let s = llm::system_prompt(&p, &HashSet::new(), &[], true, None);
    assert!(s.contains("10.0.0.4") && !s.contains("i-0secret") && !s.contains("AKIAIOS"));
    assert!(!llm::system_prompt(&p, &HashSet::new(), &[], false, None).contains("10.0.0.4"));
}

/// One-shot HTTP server: returns the raw request and answers with `body`.
fn serve(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let r = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let h = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut b = vec![];
        let mut k = [0; 4096];
        loop {
            let n = s.read(&mut k).unwrap();
            b.extend_from_slice(&k[..n]);
            let t = String::from_utf8_lossy(&b).to_string();
            if let Some((h, rest)) = t.split_once("\r\n\r\n") {
                let len: usize = h.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|x| x.parse().unwrap())).unwrap_or(0);
                if rest.len() >= len {
                    break;
                }
            }
        }
        s.write_all(r.as_bytes()).unwrap();
        String::from_utf8_lossy(&b).to_string()
    });
    (url, h)
}

#[test]
fn talks_to_each_provider() {
    let msgs = [llm::Msg { user: true, text: "hello".into() }];
    for (p, body, path, header) in [
        (Provider::Ollama, r#"{"message":{"role":"assistant","content":"<think>hm</think>hi"},"done_reason":"stop"}"#, "POST /api/chat", "num_ctx"),
        (Provider::Anthropic, r#"{"content":[{"type":"thinking","thinking":"x"},{"type":"text","text":"hi"}],"stop_reason":"end_turn"}"#, "POST /v1/messages", "x-api-key: k1"),
        (Provider::OpenAi, r#"{"choices":[{"message":{"content":"hi"},"finish_reason":"stop"}]}"#, "POST /chat/completions", "authorization: Bearer k1"),
    ] {
        let (url, h) = serve("200 OK", body);
        let ep = Endpoint { url, model: "m".into() };
        assert_eq!(llm::chat(p, &ep, Some("k1".into()), "sys", &msgs).unwrap(), "hi");
        let req = h.join().unwrap();
        assert!(req.starts_with(path), "{req}");
        assert!(req.to_lowercase().contains(&header.to_lowercase()), "{req}");
        assert!(req.contains("sys") && req.contains("hello"));
    }
    let (url, _h) = serve("401 Unauthorized", r#"{"error":{"message":"bad key"}}"#);
    let e = llm::chat(Provider::OpenAi, &Endpoint { url, model: "m".into() }, Some("k".into()), "", &msgs).unwrap_err();
    assert!(e.contains("401") && e.contains("bad key"));
    let (url, _h) = serve("200 OK", r#"{"models":[{"name":"b"},{"name":"a"}]}"#);
    assert_eq!(llm::models(Provider::Ollama, &Endpoint { url, model: String::new() }, None).unwrap(), ["a", "b"]);
    // Keys never travel over plain http to another machine.
    for u in ["http://example.com", "http://localhost:1@evil.com", "http://localhost.evil.com"] {
        let e = llm::chat(Provider::OpenAi, &Endpoint { url: u.into(), model: "m".into() }, Some("k".into()), "", &msgs).unwrap_err();
        assert!(e.contains("https"), "{u}: {e}");
    }
}

#[cfg(unix)]
fn fake(c: cloud::Cloud) -> cloud::Cli {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fakecli");
    let path = std::env::var("PATH").unwrap();
    if !path.starts_with(dir) {
        std::env::set_var("PATH", format!("{dir}:{path}"));
    }
    cloud::Cli { cloud: c, account: String::new(), region: "ap-southeast-1".into() }
}

#[test]
#[cfg(unix)]
fn aws_import_and_drift() {
    let inv = cloud::scan(cloud::Cloud::Aws, &fake(cloud::Cloud::Aws), "", &|_| {}).unwrap();
    assert!(inv.notes.iter().any(|n| n.contains("ElastiCache") && n.contains("not authorized")), "{:?}", inv.notes);
    let p = cloud::to_page(&inv, "live", true);
    let by = |l: &str| p.nodes.iter().find(|n| n.label == l).unwrap_or_else(|| panic!("{l} missing"));
    assert_eq!(by("public-a").kind, "aws.public_subnet");
    assert_eq!(by("app-a").kind, "aws.private_subnet", "falls back to the VPC's main route table");
    assert_eq!(p.node(by("web-1").parent.as_ref().unwrap()).unwrap().label, "app-a");
    assert!(!p.nodes.iter().any(|n| n.label == "vpc-0b2"), "empty default VPC left out");
    assert!(!p.nodes.iter().any(|n| n.label == "i-dead"));
    let link = |a: &str, b: &str| p.edges.iter().find(|e| e.from == by(a).id && e.to == by(b).id).map(|e| e.label.clone());
    assert_eq!(link("shop-alb", "web-1").as_deref(), Some("HTTP 8080"));
    assert_eq!(link("web-2", "orders").as_deref(), Some("TCP 5432"));
    assert_eq!(link("mail", "mailer").as_deref(), Some("trigger"));
    assert!(link("shop.example.com", "shop-assets").is_some() && link("shop.example.com", "shop-alb").is_some());

    // Straight after an import there is no drift apart from what was left out on purpose.
    let rep = cloud::compare(&p, &inv, cloud::Cloud::Aws);
    assert!(rep.drift.iter().all(|d| matches!(d, cloud::Drift::Extra { item } if inv.items[*item].key == "vpc-0b2" || inv.items[*item].key == "subnet-def")), "{:?}", rep.drift);

    // A hand-drawn page without cloud ids.
    let mut hand = page(
        r#"
aws.vpc v "prod" cidr=10.0.0.0/16 {
  aws.private_subnet s1 "app-a" cidr=10.0.10.0/24 {
    aws.ec2 w1 "web-1" instance_type=t3.micro
    aws.ec2 w2 "web-2"
  }
  aws.private_subnet s2 "app-b" cidr=10.0.11.0/24
  aws.rds db "orders" engine=postgres multi_az=true
  aws.elasticache c "cache"
}
aws.lambda gone "old-job"
aws.step_functions sf "flow"
"#,
    );
    let mut rep = cloud::compare(&hand, &inv, cloud::Cloud::Aws);
    let has = |d: &cloud::Drift| rep.drift.contains(d);
    assert!(has(&cloud::Drift::Missing { node: "gone".into() }));
    assert!(!has(&cloud::Drift::Missing { node: "c".into() }), "ElastiCache could not be listed, so it is not reported missing");
    assert!(rep.unchecked.contains(&"c".to_string()) && rep.unchecked.contains(&"sf".to_string()));
    assert!(has(&cloud::Drift::Changed { node: "w1".into(), diffs: vec![("instance_type".into(), "t3.micro".into(), "t3.large".into())] }));
    assert!(has(&cloud::Drift::Changed { node: "db".into(), diffs: vec![("multi_az".into(), "true".into(), "false".into())] }), "engine=postgres matches postgres 16.4");
    assert!(has(&cloud::Drift::Moved { node: "w2".into(), drawn: "app-a".into(), live: "app-b".into() }));
    let alb = inv.items.iter().position(|i| i.name == "shop-alb").unwrap();
    let id = cloud::adopt(&mut hand, &inv, &mut rep, alb);
    assert_eq!(hand.node(&id).unwrap().parent.as_deref(), Some("v"));
    assert!(hand.edges.iter().any(|e| e.from == id && e.to == "w1"));
}

#[test]
#[cfg(unix)]
fn assistant_works_from_the_live_account() {
    let inv = cloud::scan(cloud::Cloud::Aws, &fake(cloud::Cloud::Aws), "", &|_| {}).unwrap();
    let at = |n: &str| inv.items.iter().position(|i| i.name == n).unwrap();
    let blank = Page::new("p");
    let seen = cloud::describe_live(&inv, &cloud::compare(&blank, &inv, cloud::Cloud::Aws), true);
    assert!(seen.contains(&format!("L{} aws.ec2 \"web-1\"", at("web-1"))) && seen.contains("instance_type=t3.large"));
    assert!(!seen.contains("i-web1") && !seen.contains("123456789012") && !seen.contains("vpc-0a1"), "cloud ids stay here: {seen}");
    assert!(!cloud::describe_live(&inv, &cloud::compare(&blank, &inv, cloud::Cloud::Aws), false).contains("t3.large"));

    // Drawing on a blank page: real resources with their networks, plus one connector by reference.
    let mut p = blank;
    let say = |s: String| llm::extract(&s).1;
    let o = say(format!(r#"{{"ops":[{{"op":"add_live","items":["L{}","L{}","L999"]}},{{"op":"add_node","id":"user","kind":"net.users","label":"Users"}},{{"op":"add_edge","from":"user","to":"L{}","label":"HTTPS"}}]}}"#, at("web-1"), at("orders"), at("web-1")));
    assert!(ops::describe(&o[0], &p, Some(&inv)).contains("web-1, orders"));
    let (_, bad) = ops::apply_live(&mut p, &o, Some(&inv));
    assert_eq!(bad.len(), 1, "{bad:?}");
    let web = p.nodes.iter().find(|n| n.label == "web-1").unwrap();
    assert_eq!(p.node(web.parent.as_ref().unwrap()).unwrap().label, "app-a");
    assert!(p.nodes.iter().any(|n| n.label == "prod") && !p.nodes.iter().any(|n| n.label == "web-2"));
    assert!(p.edges.iter().any(|e| e.from == "user" && e.to == web.id));
    assert!(p.edges.iter().any(|e| e.label == "TCP 5432"));

    // Evaluating a hand-made page: linking by evidence turns "missing" into "running".
    let mut hand = page("aws.vpc v \"Main network\" cidr=10.0.0.0/16 {\n aws.ec2 fe \"Front end\"\n aws.nlb later \"Planned balancer\"\n}\napp.web gen \"Shop\"");
    let miss = |p: &Page| cloud::compare(p, &inv, cloud::Cloud::Aws).drift.iter().filter(|d| matches!(d, cloud::Drift::Missing { .. })).count();
    assert_eq!(miss(&hand), 2);
    let o = say(format!(r#"{{"ops":[{{"op":"match","id":"fe","live":"L{}"}},{{"op":"match","id":"gen","live":"L{}"}},{{"op":"match","id":"nope","live":"L1"}},{{"op":"finding","id":"later","level":"warning","title":"Not built yet"}}]}}"#, at("web-1"), at("web-2")));
    assert!(matches!(&o[3], ops::Op::Finding { level: checks::Level::Warning, .. }));
    let (_, bad) = ops::apply_live(&mut hand, &o, Some(&inv));
    assert_eq!((bad.len(), miss(&hand)), (1, 1));
    assert!(cloud::compare(&hand, &inv, cloud::Cloud::Aws).matched.contains_key("gen"), "generic shapes can stand for real resources");
    assert!(ops::apply(&mut hand, &say(r#"{"ops":[{"op":"add_live","items":"all"}]}"#.into())).1[0].contains("Cloud tab"));
    let prompt = llm::system_prompt(&hand, &HashSet::new(), &[], true, Some(&seen));
    assert!(prompt.contains("add_live") && !llm::system_prompt(&hand, &HashSet::new(), &[], true, None).contains("add_live"));
}

#[test]
#[cfg(unix)]
fn azure_import() {
    let inv = cloud::scan(cloud::Cloud::Azure, &fake(cloud::Cloud::Azure), "", &|_| {}).unwrap();
    assert!(inv.notes.is_empty(), "{:?}", inv.notes);
    let p = cloud::to_page(&inv, "live", true);
    let by = |l: &str| p.nodes.iter().find(|n| n.label == l).unwrap_or_else(|| panic!("{l} missing"));
    let up = |l: &str| p.node(by(l).parent.as_ref().unwrap()).unwrap().label.clone();
    assert_eq!((up("web").as_str(), up("snet-web").as_str(), up("vnet-shop").as_str(), up("rg-shop").as_str()), ("snet-web", "vnet-shop", "rg-shop", "Contoso Prod"));
    assert_eq!(by("shop-fn").kind, "azure.function_app");
    assert_eq!(by("snet-web").props["nsg"], "nsg-web");
    assert_eq!(p.nodes.iter().filter(|n| n.label == "web").count(), 1, "same VM reported with different letter case");
    assert!(!p.nodes.iter().any(|n| n.label == "master"));
    let link = |a: &str, b: &str| p.edges.iter().any(|e| e.from == by(a).id && e.to == by(b).id);
    assert!(link("agw", "web") && link("pe-sql", "shop-sql") && link("vnet-hub", "vnet-shop") && !link("vnet-shop", "vnet-hub"));
    assert!(cloud::compare(&p, &inv, cloud::Cloud::Azure).drift.is_empty());
}

#[test]
fn only_reads_from_the_cloud() {
    for ok in [&["ec2", "describe-vpcs"][..], &["sts", "get-caller-identity"], &["network", "vnet", "list", "--resource-group", "x"], &["account", "show"]] {
        assert!(cloud::read_only(ok));
    }
    for no in [&["ec2", "terminate-instances", "--instance-ids", "describe-x"][..], &["group", "delete", "--name", "list"], &["vm", "start"], &["s3", "rm"], &[]] {
        assert!(!cloud::read_only(no), "{no:?}");
    }
    use cloud::Runner;
    let c = cloud::Cli { cloud: cloud::Cloud::Aws, account: String::new(), region: String::new() };
    assert!(c.run(&["ec2", "delete-vpc"]).unwrap_err().contains("not read-only"));
}

#[test]
fn reads_plain_and_compressed_drawio() {
    let model = r##"<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>
<mxCell id="g" value="VPC" style="points=[];shape=mxgraph.aws4.group;grIcon=mxgraph.aws4.group_vpc2;container=1" vertex="1" parent="1"><mxGeometry x="100" y="50" width="400" height="300" as="geometry"/></mxCell>
<mxCell id="a" value="&lt;b&gt;Web&lt;/b&gt;&lt;br&gt;tier" style="shape=mxgraph.aws4.resourceIcon;resIcon=mxgraph.aws4.ec2" vertex="1" parent="g"><mxGeometry x="20" y="40" width="48" height="48" as="geometry"/></mxCell>
<mxCell id="b" value="VM" style="image;aspect=fixed;image=img/lib/azure2/compute/Virtual_Machine.svg;" vertex="1" parent="1"><mxGeometry x="700" y="80" width="68" height="64" as="geometry"/></mxCell>
<mxCell id="e" value="" style="edgeStyle=orthogonalEdgeStyle;dashed=1" edge="1" parent="1" source="a" target="b"><mxGeometry relative="1" as="geometry"/></mxCell>
<mxCell id="el" value="HTTPS" style="edgeLabel;html=1" vertex="1" connectable="0" parent="e"><mxGeometry relative="1" as="geometry"/></mxCell>
</root></mxGraphModel>"##;
    let packed = {
        use std::io::Write;
        let mut z = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::default());
        let pct: String = model.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        z.write_all(pct.as_bytes()).unwrap();
        export::base64(&z.finish().unwrap())
    };
    for x in [format!("<mxfile><diagram name=\"P\">{model}</diagram></mxfile>"), format!("<mxfile><diagram name=\"P\">{packed}</diagram></mxfile>"), model.to_string()] {
        let p = drawio::read(&x).unwrap().pages.remove(0);
        let web = p.nodes.iter().find(|n| n.kind == "aws.ec2").unwrap();
        assert_eq!((web.label.as_str(), web.x, web.y), ("Web\ntier", 120.0, 90.0));
        assert_eq!(p.node(web.parent.as_ref().unwrap()).unwrap().kind, "aws.vpc");
        assert!(p.nodes.iter().any(|n| n.kind == "azure.vm"));
        assert_eq!((p.edges.len(), p.edges[0].label.as_str(), p.edges[0].style.dashed), (1, "HTTPS", true));
    }
    assert!(drawio::read("<html/>").is_err() && drawio::read("nope").is_err());
}

#[test]
fn text_cannot_break_out_of_exports() {
    let mut p = page("aws.s3 a \"x\"\naws.ec2 b \"y\"\na -> b \"z\"");
    p.nodes[0].label = "<script>\"&${path.module}\n\u{1}".into();
    let packs = icons::Packs::default();
    let s = export::svg(&p, scene::Theme::light(), &packs, true).unwrap();
    assert!(!s.contains("<script>"));
    roxmltree::Document::parse(&s).unwrap();
    drawio::read(&drawio::write(&Document { pages: vec![p.clone()], ..Default::default() }, &packs)).unwrap();
    assert!(!terraform::write(&p).contains(" ${path"));
}

#[test]
fn large_pages_stay_fast() {
    let mut t = String::new();
    for v in 0..10 {
        t += &format!("aws.vpc v{v} \"V{v}\" {{\n");
        for s in 0..10 {
            t += &format!("aws.private_subnet s{v}_{s} \"S\" {{\n");
            for n in 0..10 {
                t += &format!("aws.ec2 n{v}_{s}_{n} \"N{n}\"\n");
            }
            t += "}\n";
        }
        t += "}\n";
    }
    for v in 0..10 {
        for s in 0..9 {
            for n in 0..8 {
                t += &format!("n{v}_{s}_{n} -> n{v}_{}_{}\n", s + 1, (n * 3) % 10);
            }
        }
    }
    let p = page(&t);
    assert_eq!((p.nodes.len(), p.edges.len()), (1110, 720));
    let time = |f: &dyn Fn()| {
        let t = std::time::Instant::now();
        f();
        t.elapsed().as_millis()
    };
    let full = time(&|| {
        route::route_page(&p, false);
    });
    let quick = time(&|| {
        route::route_page(&p, true);
    });
    println!("1,110 components, 720 connectors: route {full} ms, while dragging {quick} ms, checks {} ms", time(&|| {
        checks::run(&p);
    }));
    assert!(full < 4000 && quick < 200);
}
