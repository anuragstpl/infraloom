# InfraLoom

A desktop editor for cloud, network and software architecture diagrams, written in Rust. Think draw.io, but it knows
what a VPC is: it uses the official AWS, Azure and Kubernetes icons, checks your design as you draw, compares the
diagram with your live account, and lets you talk to it.

![A diagram compared with a live account: running, different and missing components are marked](docs/evaluate.png)

*Sample data: the account and the assistant's reply in this picture are simulated.*

## Why

Architecture diagrams go out of date soon after they are drawn. A general drawing tool cannot tell you that two subnets
overlap, that the database in the picture was never made Multi-AZ, or that several running resources were never drawn at
all. Someone has to compare the picture with the cloud console by hand. InfraLoom does that comparison for you and shows
the result on the diagram.

## Run it

- **Windows:** download the zip from [Releases](https://github.com/anuragstpl/infraloom/releases), unpack it and start
  `infraloom.exe`. The build is unsigned, so SmartScreen may ask you to confirm the first time.
- **Linux (x86-64):** download the tar.gz from the same page, unpack it and run `./infraloom`. It needs glibc 2.39 or
  newer (Ubuntu 24.04), and `xdg-desktop-portal` for the file dialogs.
- **With Cargo** (once it is on crates.io): `cargo install infraloom`
- **From source** (Windows, macOS, Linux): install Rust 1.88 or newer, then

  ```
  git clone https://github.com/anuragstpl/infraloom
  cd infraloom
  cargo run --release
  ```

  On Linux, building also needs `libdbus-1-dev` and `pkg-config`.

## Status

Version 0.3.1 is an early release. The automated tests use simulated cloud accounts, panels and AI replies. Signing in to a
real Azure account has worked; importing from real Azure, AWS, cPanel and Plesk accounts still needs wider testing. Please
[open an issue](https://github.com/anuragstpl/infraloom/issues) with the error text if something fails, and leave out account
numbers, keys and resource ids.

## What it does

| | |
|---|---|
| **Component library** | 438 components with fitting settings (CIDR, instance type, SKU...) for AWS, Azure, Google Cloud, Kubernetes, on-prem networks, Oracle and others, plus every other icon in the vendor packs. Drag, double-click, or press `/` and type. |
| **Diagram types** | Cloud and network architecture, flowchart, BPMN, sequence, UML class, state, use case and deployment, ER, data flow, C4, swimlanes. 15 templates to start from. |
| **Canvas** | Nested containers, automatic connector routing, auto-layout, alignment guides, collapsible containers and a minimap for large systems, multiple pages, undo, autosave and recovery. |
| **Assistant** | Ollama, Claude, OpenAI, or any OpenAI-compatible server. It answers questions about the page and proposes edits that you approve first. |
| **Cloud** | Sign in to AWS, Azure, cPanel or Plesk to import what is running, or compare a page with the live account: missing, extra, moved and changed resources. |
| **Checks** | Offline rules for overlapping or invalid address ranges, exposed databases, single points of failure, missing WAF or encryption, and credentials left in text. |
| **Formats** | Opens draw.io files. Exports PNG, SVG, draw.io, Mermaid, a Terraform starting point, and its own diagram-as-code. |

| Light | Dark |
|---|---|
| ![The editor with an Azure hub and spoke template](docs/editor.png) | ![The same page in the dark theme](docs/dark.png) |

| AWS three-tier template | Kubernetes template |
|---|---|
| ![AWS three-tier web app](docs/aws-three-tier.png) | ![Kubernetes application](docs/kubernetes.png) |

## Assistant setup

File > Settings. For Ollama, run `ollama pull <model>` and press *Test and list*. Keys for Claude and OpenAI are kept in
the operating system's credential store (Windows Credential Manager, macOS Keychain, Linux keyring), or read from
`ANTHROPIC_API_KEY` / `OPENAI_API_KEY`. The current page is sent with each message; cloud resource ids and text that looks
like a credential are left out, and you can also withhold component settings.

## Connecting an account

Open the **Cloud** tab and sign in there. No command-line tools are needed.

- **Azure:** *Sign in with Microsoft* opens Microsoft's page in your browser. The Reader role is enough.
- **AWS:** *Company sign-in (SSO)* uses IAM Identity Center in your browser, or enter an access key for an IAM user with
  the ViewOnlyAccess policy.
- **cPanel and Plesk:** the panel's address with a password, or a cPanel API token / Plesk API key. Plesk needs an
  administrator account. Connections are https only, and the server's certificate must be valid.

InfraLoom only makes listing calls. Browser sign-ins are kept in memory and forgotten on exit. Keys and panel passwords are
stored only if you tick *Remember*, in the operating system's credential store. Listings you have no permission for are
skipped and reported. The AWS and Azure CLIs still work as an alternative, under *Sign-in options*.

Before giving InfraLoom to other people, register your own public client application in Microsoft Entra ID (platform
"Mobile and desktop", redirect address `http://localhost`, delegated permission *Azure Service Management /
user_impersonation*) and enter its ID under *Sign-in options*, or change `DEFAULT_CLIENT` in `src/azure.rs`. Until then sign-in
uses Microsoft's shared developer client, which Microsoft does not recommend for production, and its page shows the name
"Microsoft Azure CLI".

- **AWS:** VPCs, subnets, route tables, internet, NAT and transit gateways, peering, EC2, load balancers and targets, RDS,
  ElastiCache, Lambda, SQS, SNS, DynamoDB, ECS, EKS, API Gateway, S3, CloudFront. Security-group references become connectors.
- **Azure:** resource groups, virtual networks, subnets, peerings, VMs, application gateways, load balancers, private
  endpoints, and about 50 further resource types.
- **cPanel:** domains, subdomains, aliases, databases, mailbox counts, Passenger apps.
- **Plesk:** domains and their databases.

## Drawing and evaluating with the assistant

With an account connected and a model set up, the Cloud and Assistant tabs offer two buttons:

- **Draw my network with AI** scans the account and proposes a diagram of the parts that matter. The model only chooses among
  scanned resources; InfraLoom draws them with their real settings and connections.
- **Evaluate this page with AI** links your components to what is running, then marks each one: green running, amber
  different, red dashed not found, grey not covered by the scan. The assistant's remarks appear in the Checks tab.

You approve every change to the page. The model receives resource names, types and (if allowed in Settings) sizes and
addresses, but not account numbers or resource ids.

## Diagram as code

The Code tab shows the page as text. It works well in git, and you can paste it straight onto the canvas.

```
direction right
aws.vpc vpc "Production" cidr=10.0.0.0/16 {
  aws.private_subnet app "App" cidr=10.0.1.0/24 {
    aws.ec2 web "Web server" instance_type=t3.medium
  }
}
aws.s3 files "Uploads"
web -> files "HTTPS"
```

Connectors: `->` `-->` (dashed) `<->` `--` (no arrow) `..` `-|>` (inheritance) `*->` (composition) `-<` (one to many).
Lines starting with `|` after a component add table columns, class members or notes.

## Icons

The AWS and Kubernetes icons are built in, as unmodified copies. The Azure icons are not: Microsoft offers them for
architecture diagrams, training material and documentation, and asks each person to accept its terms. Open the Azure library
and press *Accept and download* once; until then Azure components use neutral icons.

`assets/vendor/NOTICE.txt` lists sources and licences, which are separate from InfraLoom's own. Icons > Import accepts any zip
or folder of SVGs. Google Cloud and Oracle components use neutral icons until you import those vendors' packs.

## Code map

`model` document and undo · `catalog` component library · `route`, `layout` connectors and auto-layout · `scene` drawing,
shared by screen and exports · `checks` design rules · `cloud` import and drift · `azure`, `aws`, `hosting` sign-in and reading · `llm`, `ops` assistant and its edits ·
`dsl`, `drawio`, `export`, `terraform` formats · `canvas`, `panels`, `app` user interface.
Add a component by adding a line to `assets/catalog.txt`. Run the tests with `cargo test`.
