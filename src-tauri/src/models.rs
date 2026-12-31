use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ForwardKind {
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ForwardRule {
    pub kind: ForwardKind,
    pub bind_address: Option<String>,
    pub local_port: u16,
    pub remote_host: Option<String>,
    pub remote_port: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtraDirective {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshHostEntry {
    pub host: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
    pub server_alive_interval: Option<u32>,
    pub server_alive_count_max: Option<u32>,
    pub forwards: Vec<ForwardRule>,
    pub extra_directives: Vec<ExtraDirective>,
    pub is_wildcard: bool,
    pub source_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostMetadata {
    pub alias: Option<String>,
    pub group: Option<String>,
    pub favorite: bool,
    pub auto_reconnect: bool,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TunnelStatusKind {
    Disconnected,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PendingAuthPrompt {
    pub id: String,
    pub host: String,
    pub prompt: String,
    pub is_secret: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TunnelRuntime {
    pub host: String,
    pub status: TunnelStatusKind,
    pub pid: Option<u32>,
    pub started_at: Option<u64>,
    pub last_error: Option<String>,
    pub logs: Vec<String>,
    pub command: Option<String>,
    pub listening_ports: Vec<u16>,
    pub pending_prompt: Option<PendingAuthPrompt>,
    pub reconnect_attempts: u32,
}

impl TunnelRuntime {
    pub fn disconnected(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            status: TunnelStatusKind::Disconnected,
            pid: None,
            started_at: None,
            last_error: None,
            logs: Vec::new(),
            command: None,
            listening_ports: Vec::new(),
            pending_prompt: None,
            reconnect_attempts: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSnapshot {
    pub config_path: String,
    pub exists: bool,
    pub hash: String,
    pub hosts: Vec<SshHostEntry>,
    pub backups: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortRecommendation {
    pub port: u16,
    pub available: bool,
    pub label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostDashboardItem {
    pub entry: SshHostEntry,
    pub metadata: HostMetadata,
    pub runtime: TunnelRuntime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveHostPayload {
    pub original_host: Option<String>,
    pub expected_hash: Option<String>,
    pub entry: SshHostEntry,
    pub metadata: HostMetadata,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigDiffPreview {
    pub before: String,
    pub after: String,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortOwnerInfo {
    pub port: u16,
    pub pid: u32,
    pub process_name: String,
    pub user: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyInfo {
    pub path: String,
    pub name: String,
    pub has_public_key: bool,
    pub in_agent: bool,
    pub fingerprint: Option<String>,
}
