//! AWS sign-in and direct API reading, and hosting panels, against local stand-ins.
use infraloom::aws::{self, Api, Keys, Request};
use infraloom::cloud::{self, Cloud, Runner};
use infraloom::hosting::{self, Login, Panel};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

/// Tiny HTTP server: `f(method, path, headers, body) -> (status, body)`.
fn serve(f: impl Fn(&str, &str, &str, &str) -> (u16, String) + Send + 'static) -> (String, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let s2 = seen.clone();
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
                assert!(n > 0, "connection closed early");
            };
            let mut w = head.lines().next().unwrap().split(' ');
            let (m, p) = (w.next().unwrap().to_string(), w.next().unwrap().to_string());
            let low = head.to_lowercase();
            s2.lock().unwrap().push((m.clone(), p.clone(), body.clone()));
            let (st, t) = f(&m, &p, &low, &body);
            write!(c, "HTTP/1.1 {st} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{t}", t.len()).unwrap();
        }
    });
    (url, seen)
}

#[test]
fn signature_matches_the_published_example() {
    let k = Keys { id: "AKIDEXAMPLE".into(), secret: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(), token: String::new() };
    let r = Request { method: "GET", host: "iam.amazonaws.com", path: "/", query: "Action=ListUsers&Version=2010-05-08", headers: vec![("content-type".into(), "application/x-www-form-urlencoded; charset=utf-8".into())], body: "" };
    let a = aws::sign(&r, &k, "us-east-1", "iam", "20150830T123600Z");
    assert!(a.ends_with("Signature=5d672d79c15b13162d9279b0855cfba6789a8edb4c82c400e06b5924a6f2b5d7"), "{a}");
    assert_eq!(aws::stamp(1_440_938_160), "20150830T123600Z");
    assert_eq!(aws::stamp(1_709_210_096), "20240229T123456Z");
}

fn ec2(action: &str, page2: bool) -> String {
    let inner = match action {
        "DescribeVpcs" => "<vpcSet><item><vpcId>vpc-1</vpcId><cidrBlock>10.0.0.0/16</cidrBlock><isDefault>false</isDefault><tagSet><item><key>Name</key><value>prod</value></item></tagSet></item></vpcSet>".to_string(),
        "DescribeRouteTables" => "<routeTableSet><item><vpcId>vpc-1</vpcId><routeSet><item><destinationCidrBlock>0.0.0.0/0</destinationCidrBlock><gatewayId>igw-1</gatewayId></item></routeSet><associationSet><item><subnetId>sn-a</subnetId><main>false</main></item></associationSet></item></routeTableSet>".into(),
        "DescribeSubnets" => "<subnetSet><item><subnetId>sn-a</subnetId><vpcId>vpc-1</vpcId><availabilityZone>eu-west-1a</availabilityZone><cidrBlock>10.0.1.0/24</cidrBlock><tagSet/></item><item><subnetId>sn-b</subnetId><vpcId>vpc-1</vpcId><availabilityZone>eu-west-1b</availabilityZone><cidrBlock>10.0.2.0/24</cidrBlock></item></subnetSet>".into(),
        "DescribeInternetGateways" => "<internetGatewaySet><item><internetGatewayId>igw-1</internetGatewayId><attachmentSet><item><vpcId>vpc-1</vpcId><state>available</state></item></attachmentSet></item></internetGatewaySet>".into(),
        "DescribeInstances" => {
            let (id, name) = if page2 { ("i-2", "job") } else { ("i-1", "web") };
            format!("<reservationSet><item><groupSet/><instancesSet><item><instanceId>{id}</instanceId><instanceType>t3.small</instanceType><privateIpAddress>10.0.2.7</privateIpAddress><subnetId>sn-b</subnetId><instanceState><code>16</code><name>running</name></instanceState><groupSet><item><groupId>sg-web</groupId></item></groupSet><tagSet><item><key>Name</key><value>{name}</value></item></tagSet></item></instancesSet></item></reservationSet>{}", if page2 { "" } else { "<nextToken>p2</nextToken>" })
        }
        "DescribeSecurityGroups" => "<securityGroupInfo><item><groupId>sg-db</groupId><ipPermissions><item><ipProtocol>tcp</ipProtocol><fromPort>5432</fromPort><toPort>5432</toPort><groups><item><groupId>sg-web</groupId></item></groups></item></ipPermissions></item></securityGroupInfo>".into(),
        _ => String::new(),
    };
    format!("<?xml version=\"1.0\"?><{action}Response xmlns=\"http://ec2.amazonaws.com/doc/2016-11-15/\"><requestId>r</requestId>{inner}</{action}Response>")
}

fn aws_server() -> (String, Seen) {
    serve(|_, path, head, body| {
        assert!(head.contains("authorization: aws4-hmac-sha256 credential="), "every request is signed");
        assert!(!head.contains("topsecret") && !body.contains("topsecret"), "the secret itself is never sent");
        let service = head.lines().find_map(|l| l.strip_prefix("x-test-service: ")).unwrap().trim().to_string();
        let action = body.split('&').find_map(|p| p.strip_prefix("Action=")).unwrap_or("").to_string();
        let ok = |s: &str| (200, s.to_string());
        match (service.as_str(), action.as_str()) {
            ("sts", _) => ok("<GetCallerIdentityResponse xmlns='https://sts.amazonaws.com/doc/2011-06-15/'><GetCallerIdentityResult><Arn>arn:aws:iam::123456789012:user/ana</Arn><Account>123456789012</Account></GetCallerIdentityResult></GetCallerIdentityResponse>"),
            ("ec2", a) => ok(&ec2(a, body.contains("NextToken=p2"))),
            ("rds", _) => ok("<R><DescribeDBInstancesResult><DBInstances><DBInstance><DBInstanceIdentifier>orders</DBInstanceIdentifier><DBInstanceArn>arn:db</DBInstanceArn><Engine>postgres</Engine><EngineVersion>16.4</EngineVersion><DBInstanceClass>db.t4g.medium</DBInstanceClass><MultiAZ>false</MultiAZ><StorageEncrypted>true</StorageEncrypted><DBSubnetGroup><VpcId>vpc-1</VpcId><Subnets><Subnet><SubnetIdentifier>sn-a</SubnetIdentifier></Subnet></Subnets></DBSubnetGroup><VpcSecurityGroups><VpcSecurityGroupMembership><VpcSecurityGroupId>sg-db</VpcSecurityGroupId></VpcSecurityGroupMembership></VpcSecurityGroups></DBInstance></DBInstances></DescribeDBInstancesResult></R>"),
            ("elasticloadbalancing", "DescribeLoadBalancers") => ok("<R><DescribeLoadBalancersResult><LoadBalancers><member><LoadBalancerArn>arn:lb</LoadBalancerArn><LoadBalancerName>front</LoadBalancerName><Type>application</Type><Scheme>internet-facing</Scheme><VpcId>vpc-1</VpcId><DNSName>front.elb</DNSName><SecurityGroups><member>sg-lb</member></SecurityGroups></member></LoadBalancers></DescribeLoadBalancersResult></R>"),
            ("elasticloadbalancing", "DescribeTargetGroups") => ok("<R><DescribeTargetGroupsResult><TargetGroups><member><TargetGroupArn>arn:tg/1</TargetGroupArn><Protocol>HTTP</Protocol><LoadBalancerArns><member>arn:lb</member></LoadBalancerArns></member></TargetGroups></DescribeTargetGroupsResult></R>"),
            ("elasticloadbalancing", _) => {
                assert!(body.contains("TargetGroupArn=arn%3Atg%2F1"));
                ok("<R><DescribeTargetHealthResult><TargetHealthDescriptions><member><Target><Id>i-1</Id><Port>8080</Port></Target></member></TargetHealthDescriptions></DescribeTargetHealthResult></R>")
            }
            ("elasticache", _) => (403, "<ErrorResponse><Error><Code>AccessDenied</Code><Message>not authorized</Message></Error></ErrorResponse>".into()),
            ("s3", _) => ok("<ListAllMyBucketsResult xmlns='http://s3.amazonaws.com/doc/2006-03-01/'><Owner><ID>x</ID></Owner><Buckets><Bucket><Name>assets</Name></Bucket></Buckets></ListAllMyBucketsResult>"),
            ("cloudfront", _) => ok("<DistributionList xmlns='http://cloudfront.amazonaws.com/doc/2020-05-31/'><IsTruncated>false</IsTruncated><Quantity>1</Quantity><Items><DistributionSummary><ARN>arn:cf</ARN><DomainName>d1.cloudfront.net</DomainName><Aliases><Quantity>1</Quantity><Items><CNAME>www.example.com</CNAME></Items></Aliases><Origins><Quantity>1</Quantity><Items><Origin><DomainName>assets.s3.eu-west-1.amazonaws.com</DomainName></Origin></Items></Origins></DistributionSummary></Items></DistributionList>"),
            ("sns", _) => ok("<R><ListTopicsResult><Topics/></ListTopicsResult></R>"),
            ("sqs", _) => {
                assert!(head.contains("x-amz-target: amazonsqs.listqueues"));
                ok(r#"{"QueueUrls":["https://sqs.eu-west-1.amazonaws.com/123456789012/mail"]}"#)
            }
            ("dynamodb", _) => ok(if body.contains("ExclusiveStartTableName") { r#"{"TableNames":["t2"]}"# } else { r#"{"TableNames":["t1"],"LastEvaluatedTableName":"t1"}"# }),
            ("ecs", _) => ok(r#"{"clusterArns":["arn:aws:ecs:eu-west-1:1:cluster/jobs"]}"#),
            ("lambda", _) if path.contains("event-source") => ok(r#"{"EventSourceMappings":[{"EventSourceArn":"arn:aws:sqs:eu-west-1:123456789012:mail","FunctionArn":"arn:fn"}]}"#),
            ("lambda", _) => ok(r#"{"Functions":[{"FunctionArn":"arn:fn","FunctionName":"mailer","Runtime":"python3.13","MemorySize":256}],"NextMarker":null}"#),
            ("eks", _) if path == "/clusters" => ok(r#"{"clusters":["shop"]}"#),
            ("eks", _) => ok(r#"{"cluster":{"version":"1.34","resourcesVpcConfig":{"vpcId":"vpc-1"}}}"#),
            ("apigateway", _) if path == "/restapis" => ok(r#"{"item":[{"id":"r1","name":"legacy"}]}"#),
            ("apigateway", _) => ok(r#"{"items":[{"apiId":"h1","name":"orders","protocolType":"HTTP"}]}"#),
            x => panic!("unexpected {x:?}"),
        }
    })
}

fn check_import(session: aws::Session, role: usize) {
    let api = Api { session: Arc::new(session), region: "eu-west-1".into(), role };
    let inv = cloud::scan(Cloud::Aws, &api, "eu-west-1", &|_| {}).unwrap();
    assert_eq!(inv.notes.len(), 1, "{:?}", inv.notes);
    assert!(inv.notes[0].contains("AccessDenied"));
    let p = cloud::to_page(&inv, "x", true);
    let by = |l: &str| p.nodes.iter().find(|n| n.label == l).unwrap_or_else(|| panic!("{l} missing from {:?}", p.nodes.iter().map(|n| &n.label).collect::<Vec<_>>()));
    let link = |a: &str, b: &str| p.edges.iter().find(|e| e.from == by(a).id && e.to == by(b).id).map(|e| e.label.clone());
    assert_eq!((by("sn-a").kind.as_str(), by("sn-b").kind.as_str()), ("aws.public_subnet", "aws.private_subnet"));
    assert_eq!(p.node(by("web").parent.as_ref().unwrap()).unwrap().label, "sn-b");
    for l in ["job", "t1", "t2", "jobs", "shop", "legacy", "orders"] {
        by(l);
    }
    assert_eq!(by("shop").props["version"], "1.34");
    assert_eq!(link("front", "web").as_deref(), Some("HTTP 8080"));
    assert_eq!(link("Internet Gateway", "front").as_deref(), Some(""));
    assert_eq!(link("mail", "mailer").as_deref(), Some("trigger"));
    assert_eq!(link("www.example.com", "assets").as_deref(), Some("origin"));
    assert!(p.edges.iter().any(|e| e.label == "TCP 5432"));
    let db = p.nodes.iter().find(|n| n.kind == "aws.rds").unwrap();
    assert_eq!((db.props["multi_az"].as_str(), db.props["encrypted"].as_str()), ("false", "true"));
    assert!(api.run(&["ec2", "terminate-instances"]).unwrap_err().contains("not read-only"));
}

#[test]
fn access_key_sign_in_and_import() {
    let (url, seen) = aws_server();
    let k = Keys { id: " AKIAEXAMPLE ".into(), secret: "topsecret".into(), token: String::new() };
    let s = aws::with_keys(k, "eu-west-1", Some(url)).unwrap();
    assert_eq!(s.user, "123456789012:user/ana");
    check_import(s, 0);
    // Every action name that left the program is a listing.
    for (_, _, b) in seen.lock().unwrap().iter() {
        if let Some(a) = b.split('&').find_map(|p| p.strip_prefix("Action=")) {
            assert!(["Describe", "List", "Get"].iter().any(|p| a.starts_with(p)), "{a}");
        }
    }
    let bad = |id: &str, s: &str| aws::with_keys(Keys { id: id.into(), secret: s.into(), token: String::new() }, "eu-west-1", Some("http://127.0.0.1:1".into())).err().unwrap();
    assert!(bad("", "x").contains("both"));
    assert!(bad("A\r\nX: y", "x").contains("do not belong"));
    assert!(aws::with_keys(Keys { id: "a".into(), secret: "b".into(), token: String::new() }, "evil.com/#", None).err().unwrap().contains("region"));
}

#[test]
fn company_sign_in_and_import() {
    let (api, _) = aws_server();
    let polls = Arc::new(Mutex::new(0));
    let p2 = polls.clone();
    let (url, _) = serve(move |m, path, head, body| {
        // The same stand-in plays the sign-in service, the portal and the APIs.
        if head.contains("authorization: aws4") {
            assert!(head.contains("x-amz-security-token: session"));
            let url = format!("{api}{path}");
            let a = ureq::agent();
            let h = |n: &str| head.lines().find_map(|l| l.strip_prefix(&format!("{n}: "))).unwrap_or("").trim().to_string();
            let mut v = vec![("x-test-service", h("x-test-service")), ("authorization", h("authorization"))];
            if !h("x-amz-target").is_empty() {
                v.push(("x-amz-target", h("x-amz-target")));
            }
            let r = if m == "GET" { v.iter().fold(a.get(&url).config().http_status_as_error(false).build(), |r, h| r.header(h.0, &h.1)).call() } else { v.iter().fold(a.post(&url).config().http_status_as_error(false).build(), |r, h| r.header(h.0, &h.1)).send(body) };
            let mut r = r.unwrap();
            return (r.status().as_u16(), r.body_mut().read_to_string().unwrap());
        }
        let ok = |v: serde_json::Value| (200, v.to_string());
        match path {
            "/client/register" => ok(json!({"clientId": "c", "clientSecret": "s"})),
            "/device_authorization" => {
                assert!(body.contains("https://acme.awsapps.com/start"));
                ok(json!({"deviceCode": "d", "userCode": "ABCD-EFGH", "verificationUriComplete": "https://device.sso.us-east-1.amazonaws.com/?user_code=ABCD-EFGH", "interval": 1, "expiresIn": 60}))
            }
            "/token" => {
                let mut n = p2.lock().unwrap();
                *n += 1;
                if *n == 1 { (400, json!({"error": "authorization_pending"}).to_string()) } else { ok(json!({"accessToken": "sso-token"})) }
            }
            p => {
                assert!(head.contains("x-amz-sso_bearer_token: sso-token"));
                if p.starts_with("/assignment/accounts?") {
                    ok(if p.contains("next_token=") { json!({"accountList": [{"accountId": "222", "accountName": "Dev"}]}) } else { json!({"accountList": [{"accountId": "111", "accountName": "Prod"}], "nextToken": "n"}) })
                } else if p.starts_with("/assignment/roles?account_id=") {
                    ok(json!({"roleList": [{"roleName": "Admin"}, {"roleName": "ViewOnlyAccess"}]}))
                } else if p == "/federation/credentials?role_name=ViewOnlyAccess&account_id=222" {
                    ok(json!({"roleCredentials": {"accessKeyId": "ASIA", "secretAccessKey": "topsecret", "sessionToken": "session", "expiration": 4102444800000u64}}))
                } else {
                    panic!("unexpected {p}")
                }
            }
        }
    });
    let s = aws::with_sso("https://acme.awsapps.com/start", "us-east-1", &AtomicBool::new(false), Some(url), |page, code| {
        assert!(page.starts_with("https://device.sso") && code == "ABCD-EFGH");
        Ok(())
    })
    .unwrap();
    assert_eq!(*polls.lock().unwrap(), 2);
    assert_eq!(s.roles.iter().map(aws::label).collect::<Vec<_>>(), ["Dev / Admin", "Dev / ViewOnlyAccess", "Prod / Admin", "Prod / ViewOnlyAccess"]);
    let role = s.suggested();
    assert_eq!(s.roles[role].role, "ViewOnlyAccess", "read-only role is preselected");
    check_import(s, role);
    assert!(aws::with_sso("acme", "us-east-1", &AtomicBool::new(false), None, |_, _| Ok(())).err().unwrap().contains("https://"));
}

#[test]
fn cpanel_import() {
    let (url, _) = serve(|m, path, head, _| {
        assert_eq!(m, "GET");
        if !head.contains("authorization: cpanel ana:tok3n") {
            return (401, "{}".into());
        }
        let ok = |d: serde_json::Value| (200, json!({"status": 1, "errors": null, "data": d}).to_string());
        match path {
            "/execute/DomainInfo/list_domains" => ok(json!({"main_domain": "shop.com"})),
            "/execute/DomainInfo/domains_data?format=hash" => ok(json!({"main_domain": {"domain": "shop.com", "documentroot": "/home/ana/public_html", "ip": "203.0.113.7", "phpversion": "ea-php83"},
                "addon_domains": [{"domain": "blog.net", "documentroot": "/home/ana/blog"}], "sub_domains": [{"domain": "api.shop.com", "documentroot": "/home/ana/api"}], "parked_domains": ["shop.org"]})),
            "/execute/Mysql/list_databases" => ok(json!([{"database": "ana_wp", "disk_usage": 1, "users": ["ana_u"]}])),
            "/execute/Email/list_pops" => ok(json!([{"email": "ana"}, {"email": "hi@shop.com"}, {"email": "ops@shop.com"}])),
            "/execute/PassengerApps/list_applications" => ok(json!({"api": {"name": "api", "domain": "api.shop.com", "base_uri": "/", "path": "/home/ana/api"}})),
            _ => (200, json!({"status": 0, "errors": ["not available on this plan"]}).to_string()),
        }
    });
    let l = Login { server: String::new(), user: "ana".into(), secret: "tok3n".into(), token: true };
    let s = hosting::sign_in(Panel::Cpanel, &l, Some(url.clone())).unwrap();
    let inv = s.scan(&|_| {}).unwrap();
    assert!(inv.notes.is_empty(), "{:?}", inv.notes);
    let p = cloud::to_page(&inv, "x", true);
    let by = |l: &str| p.nodes.iter().find(|n| n.label == l).unwrap_or_else(|| panic!("{l} missing"));
    assert_eq!(by("shop.com").props["php"], "ea-php83");
    assert_eq!(by("Mail for shop.com").props["mailboxes"], "2");
    assert_eq!(by("ana_wp").kind, "host.database");
    assert!(p.edges.iter().any(|e| e.from == by("api.shop.com").id && e.to == by("api").id));
    assert!(p.edges.iter().any(|e| e.label == "alias"));
    let all = serde_json::to_string(&p).unwrap();
    assert!(!all.contains("hi@shop.com") && !all.contains("tok3n"), "addresses and secrets stay off the diagram");
    assert!(cloud::compare(&p, &inv, Cloud::Cpanel).drift.is_empty());
    let e = hosting::sign_in(Panel::Cpanel, &Login { secret: "no".into(), ..l }, Some(url)).err().unwrap();
    assert!(e.contains("two-factor"));
}

#[test]
fn plesk_import() {
    let (url, _) = serve(|_, path, head, _| {
        assert!(head.contains("x-api-key: key-1"));
        (200, match path {
            "/api/v2/server" => json!({"hostname": "srv.example.com", "panel_version": "18.0.70", "platform": "Unix"}),
            "/api/v2/domains" => json!([{"id": 1, "name": "one.com", "hosting_type": "virtual", "www_root": "/var/www/one"}, {"id": 2, "name": "two.com", "hosting_type": "none"}]),
            "/api/v2/databases?domain=one.com" => json!([{"id": 9, "name": "one_db", "type": "mysql"}]),
            "/api/v2/databases?domain=two.com" => json!([]),
            p => panic!("unexpected {p}"),
        }.to_string())
    });
    let s = hosting::sign_in(Panel::Plesk, &Login { secret: "key-1".into(), token: true, ..Default::default() }, Some(url)).unwrap();
    assert_eq!(s.server, "srv.example.com");
    let p = cloud::to_page(&s.scan(&|_| {}).unwrap(), "x", true);
    assert_eq!((p.nodes.len(), p.edges.len()), (4, 1));
    assert!(p.nodes.iter().any(|n| n.label == "one_db" && n.props["engine"] == "MySQL"));
}

#[test]
fn panel_addresses() {
    let a = |s| hosting::address(Panel::Cpanel, s);
    assert_eq!(a("shop.com").unwrap(), "https://shop.com:2083");
    assert_eq!(a(" https://shop.com:2083/cpsess1/x ").unwrap(), "https://shop.com:2083");
    assert_eq!(hosting::address(Panel::Plesk, "1.2.3.4").unwrap(), "https://1.2.3.4:8443");
    assert!(a("http://shop.com").unwrap_err().contains("https"));
    assert!(a("shop.com@evil.com").is_err() && a("").is_err());
}
