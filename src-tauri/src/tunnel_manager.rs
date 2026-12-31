use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::models::{
    ForwardKind, PendingAuthPrompt, SshHostEntry, TunnelRuntime, TunnelStatusKind,
};

const MAX_LOG_LINES: usize = 150;
const PORT_PROBE_TIMEOUT_MS: u64 = 80;
const ASKPASS_TIMEOUT_SECS: u64 = 120;
const MAX_RECONNECT_ATTEMPTS: u32 = 5;

static PROMPT_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
struct AskPassServerInfo {
    port: u16,
    token: String,
}

type PendingSenderMap = Arc<Mutex<HashMap<String, (String, mpsc::Sender<Option<String>>)>>>;
type ActivePromptMap = Arc<Mutex<HashMap<String, PendingAuthPrompt>>>;

pub struct ManagedTunnel {
    pub child: Option<Child>,
    pub runtime: TunnelRuntime,
    pub log_buffer: Arc<Mutex<VecDeque<String>>>,
    last_stderr: Arc<Mutex<Option<String>>>,
    pub auto_reconnect: bool,
    pub manually_stopped: bool,
    pub next_retry_at: Option<u64>,
    pub cached_entry: Option<SshHostEntry>,
}

#[derive(Clone, Default)]
pub struct TunnelManager {
    tunnels: Arc<Mutex<HashMap<String, ManagedTunnel>>>,
    askpass_server: Arc<Mutex<Option<AskPassServerInfo>>>,
    pending_senders: PendingSenderMap,
    active_prompts: ActivePromptMap,
}

impl Drop for TunnelManager {
    fn drop(&mut self) {
        if Arc::strong_count(&self.tunnels) == 1 {
            self.stop_all();
        }
    }
}

impl TunnelManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start_tunnel(
        &self,
        entry: &SshHostEntry,
        auto_reconnect: bool,
    ) -> Result<TunnelRuntime, String> {
        if entry.is_wildcard {
            return Err(format!(
                "Cannot start tunnel for wildcard host '{}'",
                entry.host
            ));
        }

        let mut tunnels = self
            .tunnels
            .lock()
            .map_err(|_| "TunnelManager lock poisoned".to_string())?;

        if let Some(existing) = tunnels.get(&entry.host) {
            if matches!(
                existing.runtime.status,
                TunnelStatusKind::Connecting | TunnelStatusKind::Connected
            ) {
                return Err(format!(
                    "Tunnel for '{}' is already {:?}",
                    entry.host, existing.runtime.status
                ));
            }
        }

        // Pre-flight port conflict check for Local and Dynamic forwards.
        for rule in &entry.forwards {
            if matches!(rule.kind, ForwardKind::Local | ForwardKind::Dynamic) {
                let port = rule.local_port;
                match TcpListener::bind(("127.0.0.1", port)) {
                    Ok(listener) => drop(listener),
                    Err(_) => {
                        return Err(format!("Port {} is already in use locally", port));
                    }
                }
            }
        }

        let askpass = self.ensure_askpass_server()?;
        let log_buffer = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES)));
        let last_stderr = Arc::new(Mutex::new(None));
        let (child, command_str) =
            spawn_ssh_child(&entry.host, &askpass, &log_buffer, &last_stderr)?;

        let pid = Some(child.id());
        let started_at = Some(current_unix_secs());

        let runtime = TunnelRuntime {
            host: entry.host.clone(),
            status: TunnelStatusKind::Connecting,
            pid,
            started_at,
            last_error: None,
            logs: Vec::new(),
            command: Some(command_str),
            listening_ports: Vec::new(),
            pending_prompt: None,
            reconnect_attempts: 0,
        };

        tunnels.insert(
            entry.host.clone(),
            ManagedTunnel {
                child: Some(child),
                runtime: runtime.clone(),
                log_buffer,
                last_stderr,
                auto_reconnect,
                manually_stopped: false,
                next_retry_at: None,
                cached_entry: Some(entry.clone()),
            },
        );

        Ok(runtime)
    }

    pub fn set_auto_reconnect(&self, host: &str, enabled: bool) {
        if let Ok(mut tunnels) = self.tunnels.lock() {
            if let Some(managed) = tunnels.get_mut(host) {
                managed.auto_reconnect = enabled;
                if !enabled {
                    managed.next_retry_at = None;
                }
            }
        }
    }

    pub fn poll_status(&self, host: &str, entry: Option<&SshHostEntry>) -> TunnelRuntime {
        let mut tunnels = match self.tunnels.lock() {
            Ok(guard) => guard,
            Err(_) => return TunnelRuntime::disconnected(host),
        };

        let Some(managed) = tunnels.get_mut(host) else {
            return TunnelRuntime::disconnected(host);
        };

        self.refresh_managed_tunnel(managed, entry);
        managed.runtime.clone()
    }

    pub fn poll_all(&self, entries: &[SshHostEntry]) -> HashMap<String, TunnelRuntime> {
        let entry_map: HashMap<&str, &SshHostEntry> =
            entries.iter().map(|e| (e.host.as_str(), e)).collect();

        let mut tunnels = match self.tunnels.lock() {
            Ok(guard) => guard,
            Err(_) => return HashMap::new(),
        };

        let mut result = HashMap::with_capacity(tunnels.len());
        for (host, managed) in tunnels.iter_mut() {
            let entry = entry_map.get(host.as_str()).copied();
            self.refresh_managed_tunnel(managed, entry);
            result.insert(host.clone(), managed.runtime.clone());
        }

        result
    }

    pub fn submit_auth_prompt(
        &self,
        prompt_id: &str,
        secret: Option<String>,
    ) -> Result<(), String> {
        let removed = {
            let mut senders = self
                .pending_senders
                .lock()
                .map_err(|_| "Pending prompts lock poisoned".to_string())?;
            senders.remove(prompt_id)
        };

        if let Some((host, tx)) = removed {
            if let Ok(mut active) = self.active_prompts.lock() {
                if active.get(&host).is_some_and(|p| p.id == prompt_id) {
                    active.remove(&host);
                }
            }
            let _ = tx.send(secret);
            Ok(())
        } else {
            Err("Auth prompt already expired or handled".to_string())
        }
    }

    fn cancel_prompts_for_host(&self, host: &str) {
        if let Ok(mut active) = self.active_prompts.lock() {
            active.remove(host);
        }
        if let Ok(mut senders) = self.pending_senders.lock() {
            let ids: Vec<String> = senders
                .iter()
                .filter(|(_, (h, _))| h == host)
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                if let Some((_, tx)) = senders.remove(&id) {
                    let _ = tx.send(None);
                }
            }
        }
    }

    fn ensure_askpass_server(&self) -> Result<AskPassServerInfo, String> {
        let mut guard = self
            .askpass_server
            .lock()
            .map_err(|_| "AskPass server lock poisoned".to_string())?;
        if let Some(ref info) = *guard {
            return Ok(info.clone());
        }

        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("Failed to bind local askpass listener: {}", e))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Failed to read askpass listener port: {}", e))?
            .port();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let token = format!("{:x}-{:x}", std::process::id(), nanos);

        let info = AskPassServerInfo {
            port,
            token: token.clone(),
        };
        *guard = Some(info.clone());

        let pending_senders = Arc::clone(&self.pending_senders);
        let active_prompts = Arc::clone(&self.active_prompts);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let token_clone = token.clone();
                let senders_clone = Arc::clone(&pending_senders);
                let active_clone = Arc::clone(&active_prompts);
                thread::spawn(move || {
                    handle_askpass_connection(stream, &token_clone, &senders_clone, &active_clone);
                });
            }
        });

        Ok(info)
    }

    pub fn stop_tunnel(&self, host: &str) -> Result<TunnelRuntime, String> {
        self.cancel_prompts_for_host(host);

        let mut tunnels = self
            .tunnels
            .lock()
            .map_err(|_| "TunnelManager lock poisoned".to_string())?;

        let Some(managed) = tunnels.get_mut(host) else {
            return Ok(TunnelRuntime::disconnected(host));
        };

        managed.manually_stopped = true;
        managed.next_retry_at = None;

        if let Some(mut child) = managed.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }

        managed.runtime.status = TunnelStatusKind::Disconnected;
        managed.runtime.pid = None;
        managed.runtime.listening_ports.clear();
        managed.runtime.pending_prompt = None;
        sync_logs_and_error(managed);

        Ok(managed.runtime.clone())
    }

    pub fn stop_all(&self) {
        if let Ok(mut active) = self.active_prompts.lock() {
            active.clear();
        }
        if let Ok(mut senders) = self.pending_senders.lock() {
            for (_, (_, tx)) in senders.drain() {
                let _ = tx.send(None);
            }
        }
        if let Ok(mut tunnels) = self.tunnels.lock() {
            for managed in tunnels.values_mut() {
                managed.manually_stopped = true;
                managed.next_retry_at = None;
                if let Some(mut child) = managed.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                managed.runtime.status = TunnelStatusKind::Disconnected;
                managed.runtime.pid = None;
                managed.runtime.listening_ports.clear();
                managed.runtime.pending_prompt = None;
                sync_logs_and_error(managed);
            }
        }
    }

    fn refresh_managed_tunnel(&self, managed: &mut ManagedTunnel, entry: Option<&SshHostEntry>) {
        sync_logs_and_error(managed);

        if let Some(e) = entry {
            managed.cached_entry = Some(e.clone());
        }

        if let Ok(active) = self.active_prompts.lock() {
            managed.runtime.pending_prompt = active.get(&managed.runtime.host).cloned();
        }

        let effective_entry = entry.or(managed.cached_entry.as_ref());

        if let Some(child) = managed.child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    managed.child = None;
                    managed.runtime.pid = None;
                    managed.runtime.listening_ports.clear();

                    if status.success() {
                        managed.runtime.status = TunnelStatusKind::Disconnected;
                    } else {
                        managed.runtime.status = TunnelStatusKind::Error;
                        if managed.runtime.last_error.is_none() {
                            managed.runtime.last_error =
                                Some(format!("SSH process exited with status: {}", status));
                        }
                    }
                }
                Ok(None) => {
                    let forward_ports = collect_local_dynamic_ports(effective_entry);
                    let listening_ports: Vec<u16> = forward_ports
                        .iter()
                        .copied()
                        .filter(|&port| is_local_port_listening(port))
                        .collect();

                    managed.runtime.listening_ports = listening_ports;

                    if managed.runtime.status == TunnelStatusKind::Connecting {
                        let connected = if !forward_ports.is_empty() {
                            !managed.runtime.listening_ports.is_empty()
                        } else if let Some(started_at) = managed.runtime.started_at {
                            current_unix_secs().saturating_sub(started_at) > 1
                        } else {
                            false
                        };

                        if connected {
                            managed.runtime.status = TunnelStatusKind::Connected;
                            managed.runtime.reconnect_attempts = 0;
                            managed.next_retry_at = None;
                        }
                    }
                    return;
                }
                Err(err) => {
                    managed.child = None;
                    managed.runtime.pid = None;
                    managed.runtime.listening_ports.clear();
                    managed.runtime.status = TunnelStatusKind::Error;
                    managed.runtime.last_error =
                        Some(format!("Failed to poll SSH process status: {}", err));
                }
            }
        }

        if managed.child.is_none() && managed.auto_reconnect && !managed.manually_stopped {
            let now = current_unix_secs();

            if let Some(retry_at) = managed.next_retry_at {
                if now >= retry_at {
                    managed.next_retry_at = None;
                    managed.runtime.reconnect_attempts += 1;
                    let attempt = managed.runtime.reconnect_attempts;
                    push_log_line(
                        &managed.log_buffer,
                        format!(
                            "[auto-reconnect] Attempt #{} for '{}'...",
                            attempt, managed.runtime.host
                        ),
                    );
                    managed.runtime.status = TunnelStatusKind::Connecting;
                    managed.runtime.last_error = None;
                    if let Ok(mut err_guard) = managed.last_stderr.lock() {
                        *err_guard = None;
                    }

                    let host = managed
                        .cached_entry
                        .as_ref()
                        .map(|e| e.host.clone())
                        .unwrap_or_else(|| managed.runtime.host.clone());

                    match self.ensure_askpass_server().and_then(|askpass| {
                        spawn_ssh_child(&host, &askpass, &managed.log_buffer, &managed.last_stderr)
                    }) {
                        Ok((child, command_str)) => {
                            managed.runtime.pid = Some(child.id());
                            managed.runtime.started_at = Some(now);
                            managed.runtime.command = Some(command_str);
                            managed.child = Some(child);
                        }
                        Err(err) => {
                            managed.runtime.status = TunnelStatusKind::Error;
                            managed.runtime.last_error = Some(err);
                        }
                    }
                    sync_logs_and_error(managed);
                }
            } else if matches!(
                managed.runtime.status,
                TunnelStatusKind::Error | TunnelStatusKind::Disconnected
            ) && !is_non_retryable_error(managed.runtime.last_error.as_deref())
                && managed.runtime.reconnect_attempts < MAX_RECONNECT_ATTEMPTS
            {
                let backoff_secs = compute_backoff_secs(managed.runtime.reconnect_attempts);
                managed.next_retry_at = Some(now + backoff_secs);
            }
        }
    }
}

fn spawn_ssh_child(
    host: &str,
    askpass: &AskPassServerInfo,
    log_buffer: &Arc<Mutex<VecDeque<String>>>,
    last_stderr: &Arc<Mutex<Option<String>>>,
) -> Result<(Child, String), String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("Failed to resolve current executable path: {}", e))?;

    let command_str = format!("ssh -N -o ExitOnForwardFailure=yes {}", host);

    let mut child = Command::new("ssh")
        .arg("-N")
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg(host)
        .env("SSH_ASKPASS", exe_path)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("DISPLAY", "ssh-tunnel:0")
        .env("SSH_TUNNEL_ASKPASS_PORT", askpass.port.to_string())
        .env("SSH_TUNNEL_ASKPASS_TOKEN", &askpass.token)
        .env("SSH_TUNNEL_HOST", host)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn ssh for '{}': {}", host, e))?;

    if let Some(stdout) = child.stdout.take() {
        let buf_clone = Arc::clone(log_buffer);
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                push_log_line(&buf_clone, format!("[stdout] {}", line));
            }
        });
    }

    if let Some(stderr) = child.stderr.take() {
        let buf_clone = Arc::clone(log_buffer);
        let err_clone = Arc::clone(last_stderr);
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim().to_string();
                if !trimmed.is_empty() {
                    if let Ok(mut err_guard) = err_clone.lock() {
                        *err_guard = Some(trimmed);
                    }
                }
                push_log_line(&buf_clone, format!("[stderr] {}", line));
            }
        });
    }

    Ok((child, command_str))
}

fn is_non_retryable_error(last_error: Option<&str>) -> bool {
    let Some(err) = last_error else {
        return false;
    };
    err.contains("Permission denied")
        || err.contains("Authentication failed")
        || err.contains("Host key verification failed")
}

fn compute_backoff_secs(attempts: u32) -> u64 {
    2u64.pow((attempts + 1).min(4))
}

pub fn try_handle_askpass_cli() -> Option<i32> {
    let port_str = std::env::var("SSH_TUNNEL_ASKPASS_PORT").ok()?;
    let token = std::env::var("SSH_TUNNEL_ASKPASS_TOKEN").ok()?;
    let host = std::env::var("SSH_TUNNEL_HOST").ok()?;
    let port: u16 = port_str.parse().ok()?;

    let prompt = std::env::args()
        .nth(1)
        .unwrap_or_else(|| format!("Password/passphrase for {}:", host));
    let prompt_single_line = prompt.replace(['\r', '\n'], " ");

    let mut stream = match TcpStream::connect(("127.0.0.1", port)) {
        Ok(s) => s,
        Err(_) => return Some(1),
    };

    let payload = format!("{}\n{}\n{}\n", token, host, prompt_single_line);
    if stream.write_all(payload.as_bytes()).is_err() || stream.flush().is_err() {
        return Some(1);
    }

    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    if reader.read_line(&mut response).is_err() {
        return Some(1);
    }

    let trimmed = response.trim_end_matches(['\r', '\n']);
    if let Some(secret) = trimmed.strip_prefix("OK:") {
        println!("{}", secret);
        Some(0)
    } else {
        Some(1)
    }
}

fn handle_askpass_connection(
    mut stream: TcpStream,
    expected_token: &str,
    pending_senders: &PendingSenderMap,
    active_prompts: &ActivePromptMap,
) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });

    let mut token_line = String::new();
    let mut host_line = String::new();
    let mut prompt_line = String::new();

    if reader.read_line(&mut token_line).is_err()
        || reader.read_line(&mut host_line).is_err()
        || reader.read_line(&mut prompt_line).is_err()
    {
        return;
    }

    if token_line.trim() != expected_token {
        let _ = stream.write_all(b"CANCEL\n");
        return;
    }

    let host = host_line.trim().to_string();
    let prompt = prompt_line.trim().to_string();
    let is_secret = !prompt.to_lowercase().contains("(yes/no");
    let seq = PROMPT_SEQ.fetch_add(1, Ordering::Relaxed);
    let prompt_id = format!("askpass-{}-{}", host, seq);

    let (tx, rx) = mpsc::channel::<Option<String>>();

    if let Ok(mut senders) = pending_senders.lock() {
        senders.insert(prompt_id.clone(), (host.clone(), tx));
    }
    if let Ok(mut active) = active_prompts.lock() {
        active.insert(
            host.clone(),
            PendingAuthPrompt {
                id: prompt_id.clone(),
                host: host.clone(),
                prompt,
                is_secret,
            },
        );
    }

    let reply = match rx.recv_timeout(Duration::from_secs(ASKPASS_TIMEOUT_SECS)) {
        Ok(Some(secret)) => format!("OK:{}\n", secret.replace(['\r', '\n'], "")),
        _ => "CANCEL\n".to_string(),
    };

    if let Ok(mut senders) = pending_senders.lock() {
        senders.remove(&prompt_id);
    }
    if let Ok(mut active) = active_prompts.lock() {
        if active.get(&host).is_some_and(|p| p.id == prompt_id) {
            active.remove(&host);
        }
    }

    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.flush();
}

fn sync_logs_and_error(managed: &mut ManagedTunnel) {
    if let Ok(buf) = managed.log_buffer.lock() {
        managed.runtime.logs = buf.iter().cloned().collect();
    }
    if let Ok(err_guard) = managed.last_stderr.lock() {
        if let Some(ref err_msg) = *err_guard {
            managed.runtime.last_error = Some(err_msg.clone());
        }
    }
}

fn push_log_line(buffer: &Arc<Mutex<VecDeque<String>>>, line: String) {
    if let Ok(mut buf) = buffer.lock() {
        while buf.len() >= MAX_LOG_LINES {
            buf.pop_front();
        }
        buf.push_back(line);
    }
}

fn collect_local_dynamic_ports(entry: Option<&SshHostEntry>) -> Vec<u16> {
    let Some(entry) = entry else {
        return Vec::new();
    };
    let mut ports = Vec::new();
    for rule in &entry.forwards {
        if matches!(rule.kind, ForwardKind::Local | ForwardKind::Dynamic)
            && !ports.contains(&rule.local_port)
        {
            ports.push(rule.local_port);
        }
    }
    ports
}

fn is_local_port_listening(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    if TcpStream::connect_timeout(&addr, Duration::from_millis(PORT_PROBE_TIMEOUT_MS)).is_ok() {
        return true;
    }
    matches!(
        TcpListener::bind(addr),
        Err(ref e) if e.kind() == std::io::ErrorKind::AddrInUse
    )
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ForwardRule;

    fn sample_entry(host: &str, is_wildcard: bool, ports: Vec<u16>) -> SshHostEntry {
        SshHostEntry {
            host: host.to_string(),
            host_name: Some("127.0.0.1".to_string()),
            user: Some("tester".to_string()),
            port: Some(22),
            identity_file: None,
            proxy_jump: None,
            server_alive_interval: None,
            server_alive_count_max: None,
            forwards: ports
                .into_iter()
                .map(|p| ForwardRule {
                    kind: ForwardKind::Local,
                    bind_address: None,
                    local_port: p,
                    remote_host: Some("127.0.0.1".to_string()),
                    remote_port: Some(5432),
                })
                .collect(),
            extra_directives: Vec::new(),
            is_wildcard,
            source_file: None,
        }
    }

    #[test]
    fn log_buffer_caps_at_150_lines() {
        let buffer = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_LINES)));
        for i in 0..200 {
            push_log_line(&buffer, format!("line-{}", i));
        }
        let guard = buffer.lock().unwrap();
        assert_eq!(guard.len(), 150);
        assert_eq!(guard.front().unwrap(), "line-50");
        assert_eq!(guard.back().unwrap(), "line-199");
    }

    #[test]
    fn start_tunnel_rejects_wildcard_and_port_conflict() {
        let manager = TunnelManager::new();
        let wildcard = sample_entry("*.example.com", true, vec![]);
        let err = manager.start_tunnel(&wildcard, false).unwrap_err();
        assert!(err.contains("wildcard"));

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let occupied_port = listener.local_addr().unwrap().port();
        let conflict_entry = sample_entry("db-tunnel", false, vec![occupied_port]);
        let err = manager.start_tunnel(&conflict_entry, false).unwrap_err();
        assert_eq!(
            err,
            format!("Port {} is already in use locally", occupied_port)
        );
    }

    #[test]
    fn state_transition_connecting_to_connected_and_stop() {
        let manager = TunnelManager::new();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let entry = sample_entry("test-host", false, vec![port]);

        // Spawn a long-lived dummy child process to test state transitions without real ssh.
        let child = Command::new("sleep")
            .arg("5")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();

        {
            let mut tunnels = manager.tunnels.lock().unwrap();
            tunnels.insert(
                entry.host.clone(),
                ManagedTunnel {
                    child: Some(child),
                    runtime: TunnelRuntime {
                        host: entry.host.clone(),
                        status: TunnelStatusKind::Connecting,
                        pid: Some(pid),
                        started_at: Some(current_unix_secs()),
                        last_error: None,
                        logs: Vec::new(),
                        command: Some("sleep 5".to_string()),
                        listening_ports: Vec::new(),
                        pending_prompt: None,
                        reconnect_attempts: 0,
                    },
                    log_buffer: Arc::new(Mutex::new(VecDeque::new())),
                    last_stderr: Arc::new(Mutex::new(None)),
                    auto_reconnect: false,
                    manually_stopped: false,
                    next_retry_at: None,
                    cached_entry: Some(entry.clone()),
                },
            );
        }

        let polled = manager.poll_status(&entry.host, Some(&entry));
        assert_eq!(polled.status, TunnelStatusKind::Connected);
        assert_eq!(polled.listening_ports, vec![port]);

        let stopped = manager.stop_tunnel(&entry.host).unwrap();
        assert_eq!(stopped.status, TunnelStatusKind::Disconnected);
        assert_eq!(stopped.pid, None);
        assert!(stopped.listening_ports.is_empty());
    }

    #[test]
    fn state_transition_exited_nonzero_sets_error() {
        let manager = TunnelManager::new();
        let child = Command::new("sh")
            .arg("-c")
            .arg("exit 1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let last_stderr = Arc::new(Mutex::new(Some("Permission denied".to_string())));
        {
            let mut tunnels = manager.tunnels.lock().unwrap();
            tunnels.insert(
                "fail-host".to_string(),
                ManagedTunnel {
                    child: Some(child),
                    runtime: TunnelRuntime {
                        host: "fail-host".to_string(),
                        status: TunnelStatusKind::Connecting,
                        pid: None,
                        started_at: Some(current_unix_secs()),
                        last_error: None,
                        logs: Vec::new(),
                        command: Some("sh -c exit 1".to_string()),
                        listening_ports: Vec::new(),
                        pending_prompt: None,
                        reconnect_attempts: 0,
                    },
                    log_buffer: Arc::new(Mutex::new(VecDeque::new())),
                    last_stderr,
                    auto_reconnect: false,
                    manually_stopped: false,
                    next_retry_at: None,
                    cached_entry: None,
                },
            );
        }

        thread::sleep(Duration::from_millis(100));
        let polled = manager.poll_status("fail-host", None);
        assert_eq!(polled.status, TunnelStatusKind::Error);
        assert_eq!(polled.last_error.as_deref(), Some("Permission denied"));
        assert_eq!(polled.pid, None);
    }

    #[test]
    fn auto_reconnect_schedules_exponential_backoff_and_respects_manually_stopped() {
        assert_eq!(compute_backoff_secs(0), 2);
        assert_eq!(compute_backoff_secs(1), 4);
        assert_eq!(compute_backoff_secs(2), 8);
        assert_eq!(compute_backoff_secs(3), 16);
        assert_eq!(compute_backoff_secs(4), 16);

        let manager = TunnelManager::new();
        let child = Command::new("sh")
            .arg("-c")
            .arg("exit 1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let last_stderr = Arc::new(Mutex::new(Some("Connection reset by peer".to_string())));
        {
            let mut tunnels = manager.tunnels.lock().unwrap();
            tunnels.insert(
                "retry-host".to_string(),
                ManagedTunnel {
                    child: Some(child),
                    runtime: TunnelRuntime {
                        host: "retry-host".to_string(),
                        status: TunnelStatusKind::Connecting,
                        pid: None,
                        started_at: Some(current_unix_secs()),
                        last_error: None,
                        logs: Vec::new(),
                        command: Some("sh -c exit 1".to_string()),
                        listening_ports: Vec::new(),
                        pending_prompt: None,
                        reconnect_attempts: 0,
                    },
                    log_buffer: Arc::new(Mutex::new(VecDeque::new())),
                    last_stderr,
                    auto_reconnect: true,
                    manually_stopped: false,
                    next_retry_at: None,
                    cached_entry: None,
                },
            );
        }

        thread::sleep(Duration::from_millis(100));
        let before_poll = current_unix_secs();
        let polled = manager.poll_status("retry-host", None);
        assert_eq!(polled.status, TunnelStatusKind::Error);

        {
            let tunnels = manager.tunnels.lock().unwrap();
            let managed = tunnels.get("retry-host").unwrap();
            let retry_at = managed
                .next_retry_at
                .expect("next_retry_at should be scheduled");
            assert!(retry_at >= before_poll + 2);
            assert!(!managed.manually_stopped);
        }

        let stopped = manager.stop_tunnel("retry-host").unwrap();
        assert_eq!(stopped.status, TunnelStatusKind::Disconnected);

        let polled_after_stop = manager.poll_status("retry-host", None);
        assert_eq!(polled_after_stop.status, TunnelStatusKind::Disconnected);
        assert_eq!(polled_after_stop.reconnect_attempts, 0);

        let tunnels = manager.tunnels.lock().unwrap();
        let managed = tunnels.get("retry-host").unwrap();
        assert!(managed.manually_stopped);
        assert_eq!(managed.next_retry_at, None);
    }
}
