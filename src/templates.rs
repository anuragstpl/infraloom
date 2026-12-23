//! Ready-made starting diagrams, stored as diagram-as-code text.
use crate::dsl;
use crate::model::Page;

pub struct Template {
    pub name: &'static str,
    pub group: &'static str,
    pub about: &'static str,
    pub text: &'static str,
}

macro_rules! templates {
    ($($f:literal),* $(,)?) => { &[$(include_str!(concat!("../assets/templates/", $f, ".txt"))),*] };
}
const SOURCES: &[&str] = templates![
    "01-aws-three-tier",
    "02-aws-serverless",
    "03-aws-multi-region",
    "04-azure-hub-spoke",
    "05-azure-aks",
    "06-gcp-data-platform",
    "07-hybrid-network",
    "08-kubernetes",
    "09-cicd",
    "10-incident-flow",
    "11-sequence-oidc",
    "12-er",
    "13-c4-container",
    "14-uml-class",
    "15-bpmn",
];

pub fn all() -> impl Iterator<Item = Template> {
    SOURCES.iter().map(|s| {
        let mut h = s.lines().next().unwrap().trim_start_matches("# ").splitn(3, '|');
        Template { name: h.next().unwrap(), group: h.next().unwrap(), about: h.next().unwrap(), text: s }
    })
}

impl Template {
    pub fn page(&self) -> Page {
        dsl::build(self.name, self.text).expect("built-in template")
    }
}
