//! Preferences on disk; API keys go to the operating system's credential store.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    #[default]
    Ollama,
    Anthropic,
    OpenAi,
    /// Any server that speaks the OpenAI chat API (LM Studio, vLLM, OpenRouter, gateways).
    Compatible,
}

impl Provider {
    pub const ALL: [Provider; 4] = [Provider::Ollama, Provider::Anthropic, Provider::OpenAi, Provider::Compatible];
    pub fn label(self) -> &'static str {
        match self {
            Provider::Ollama => "Ollama (local)",
            Provider::Anthropic => "Claude (Anthropic)",
            Provider::OpenAi => "OpenAI",
            Provider::Compatible => "OpenAI-compatible",
        }
    }
    pub fn default_url(self) -> &'static str {
        match self {
            Provider::Ollama => "http://localhost:11434",
            Provider::Anthropic => "https://api.anthropic.com",
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::Compatible => "http://localhost:1234/v1",
        }
    }
    pub fn needs_key(self) -> bool {
        matches!(self, Provider::Anthropic | Provider::OpenAi)
    }
    fn slot(self) -> &'static str {
        match self {
            Provider::Ollama => "ollama",
            Provider::Anthropic => "anthropic",
            Provider::OpenAi => "openai",
            Provider::Compatible => "compatible",
        }
    }
    fn env(self) -> &'static str {
        match self {
            Provider::Anthropic => "ANTHROPIC_API_KEY",
            Provider::OpenAi => "OPENAI_API_KEY",
            _ => "INFRALOOM_API_KEY",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Endpoint {
    pub url: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: Provider,
    pub endpoints: [Endpoint; 4],
    pub share_props: bool,
    pub dark: bool,
    pub snap: bool,
    pub grid: bool,
    pub minimap: bool,
    pub recent: Vec<String>,
    /// Read Azure through the `az` command instead of signing in here.
    pub azure_cli: bool,
    pub azure_tenant: String,
    pub azure_client: String,
    /// Read AWS through the `aws` command instead of signing in here.
    pub aws_cli: bool,
    pub aws_region: String,
    pub aws_sso_url: String,
    pub aws_sso_region: String,
}

impl Default for Settings {
    fn default() -> Self {
        let e = |p: Provider, m: &str| Endpoint { url: p.default_url().into(), model: m.into() };
        Settings {
            provider: Provider::Ollama,
            endpoints: [e(Provider::Ollama, ""), e(Provider::Anthropic, "claude-sonnet-5-6"), e(Provider::OpenAi, ""), e(Provider::Compatible, "")],
            share_props: true,
            dark: false,
            snap: true,
            grid: true,
            minimap: true,
            recent: vec![],
            azure_cli: false,
            azure_tenant: String::new(),
            azure_client: String::new(),
            aws_cli: false,
            aws_region: "us-east-1".into(),
            aws_sso_url: String::new(),
            aws_sso_region: "us-east-1".into(),
        }
    }
}

impl Settings {
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoints[self.provider as usize]
    }
    pub fn endpoint_mut(&mut self) -> &mut Endpoint {
        &mut self.endpoints[self.provider as usize]
    }
    pub fn load() -> Self {
        std::fs::read_to_string(config_dir().join("settings.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let d = config_dir();
        let _ = std::fs::create_dir_all(&d);
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(d.join("settings.json"), s);
        }
    }
    pub fn remember(&mut self, path: &str) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.into());
        self.recent.truncate(8);
        self.save();
    }
}

/// `INFRALOOM_CONFIG` overrides the per-user configuration folder.
pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("INFRALOOM_CONFIG") {
        return d.into();
    }
    directories::ProjectDirs::from("dev", "infraloom", "InfraLoom").map(|d| d.config_dir().to_path_buf()).unwrap_or_else(|| ".infraloom".into())
}

fn entry(p: Provider) -> Result<keyring::Entry, String> {
    keyring::Entry::new("InfraLoom", p.slot()).map_err(|e| e.to_string())
}

/// Stored key, falling back to the provider's usual environment variable.
pub fn api_key(p: Provider) -> Option<String> {
    entry(p).ok().and_then(|e| e.get_password().ok()).or_else(|| std::env::var(p.env()).ok()).map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}
pub fn set_api_key(p: Provider, key: &str) -> Result<(), String> {
    let e = entry(p)?;
    if key.trim().is_empty() {
        let _ = e.delete_credential();
        return Ok(());
    }
    e.set_password(key.trim()).map_err(|e| format!("The system credential store refused the key ({e}). Set {} in the environment instead.", p.env()))
}

/// Sign-in details the user asked to keep, stored as one entry in the system credential store.
pub fn saved_login<T: serde::de::DeserializeOwned>(slot: &str) -> Option<T> {
    let e = keyring::Entry::new("InfraLoom", slot).ok()?;
    serde_json::from_str(&e.get_password().ok()?).ok()
}
pub fn save_login<T: Serialize>(slot: &str, v: Option<&T>) -> Result<(), String> {
    let e = keyring::Entry::new("InfraLoom", slot).map_err(|e| e.to_string())?;
    match v {
        Some(v) => e.set_password(&serde_json::to_string(v).map_err(|e| e.to_string())?).map_err(|e| format!("The system credential store could not keep the sign-in: {e}")),
        None => {
            let _ = e.delete_credential();
            Ok(())
        }
    }
}
