use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::time::Duration;

use crate::models::{PortOwnerInfo, PortRecommendation};

const PROBE_TIMEOUT_MS: u64 = 50;

pub fn is_port_available(port: u16) -> bool {
    if port == 0 {
        return false;
    }

    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => drop(listener),
        Err(_) => return false,
    }

    let timeout = Duration::from_millis(PROBE_TIMEOUT_MS);
    let ipv4_addr = SocketAddr::from(([127, 0, 0, 1], port));
    if TcpStream::connect_timeout(&ipv4_addr, timeout).is_ok() {
        return false;
    }

    let ipv6_addr = SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port));
    if TcpStream::connect_timeout(&ipv6_addr, timeout).is_ok() {
        return false;
    }

    true
}

pub fn inspect_port_owner(port: u16) -> Option<PortOwnerInfo> {
    if port == 0 {
        return None;
    }

    let output = Command::new("lsof")
        .args([
            "-nP",
            &format!("-iTCP:{}", port),
            "-sTCP:LISTEN",
            "-F",
            "pcu",
        ])
        .output()
        .ok()?;

    if !output.status.success() && output.stdout.is_empty() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_lsof_pcu(port, &stdout)
}

fn parse_lsof_pcu(port: u16, stdout: &str) -> Option<PortOwnerInfo> {
    let mut pid: Option<u32> = None;
    let mut process_name: Option<String> = None;
    let mut user: Option<String> = None;

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix('p') {
            if let (Some(found_pid), Some(found_name)) = (pid, process_name.as_ref()) {
                return Some(PortOwnerInfo {
                    port,
                    pid: found_pid,
                    process_name: found_name.clone(),
                    user: user.unwrap_or_else(|| "unknown".to_string()),
                });
            }
            pid = rest.trim().parse::<u32>().ok();
            process_name = None;
            user = None;
        } else if let Some(rest) = line.strip_prefix('c') {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                process_name = Some(trimmed.to_string());
            }
        } else if let Some(rest) = line.strip_prefix('u').or_else(|| line.strip_prefix('L')) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                user = Some(trimmed.to_string());
            }
        }
    }

    match (pid, process_name) {
        (Some(found_pid), Some(found_name)) => Some(PortOwnerInfo {
            port,
            pid: found_pid,
            process_name: found_name,
            user: user.unwrap_or_else(|| "unknown".to_string()),
        }),
        _ => None,
    }
}

pub fn recommend_ports(
    preset: Option<&str>,
    used_in_config: &[u16],
    count: usize,
) -> Vec<PortRecommendation> {
    if count == 0 {
        return Vec::new();
    }

    let (label_prefix, candidates) = preset_candidates(preset);
    let mut available_recs = Vec::new();
    let mut unavailable_recs = Vec::new();

    for port in candidates {
        if used_in_config.contains(&port) {
            continue;
        }

        let available = is_port_available(port);
        let rec = PortRecommendation {
            port,
            available,
            label: format!("{} :{}", label_prefix, port),
            reason: if available {
                "Kosong & tidak bentrok di ~/.ssh/config".to_string()
            } else {
                "Port sedang dipakai proses lain".to_string()
            },
        };

        if available {
            available_recs.push(rec);
        } else {
            unavailable_recs.push(rec);
        }
    }

    available_recs.extend(unavailable_recs);
    available_recs.truncate(count);
    available_recs
}

fn preset_candidates(preset: Option<&str>) -> (&'static str, Vec<u16>) {
    let normalized = preset.map(|s| s.trim().to_ascii_lowercase());
    match normalized.as_deref() {
        Some("postgres") => {
            let mut ports = vec![5432, 15432, 25432];
            ports.extend(5433..=5440);
            ("PostgreSQL", ports)
        }
        Some("mysql") => {
            let mut ports = vec![3306, 13306, 23306];
            ports.extend(3307..=3315);
            ("MySQL", ports)
        }
        Some("redis") => {
            let mut ports = vec![6379, 16379, 26379];
            ports.extend(6380..=6388);
            ("Redis", ports)
        }
        Some("mongo") => ("MongoDB", vec![27017, 27018, 27019, 37017]),
        Some("http") => ("HTTP", vec![8080, 8081, 8000, 3000, 3001, 8888, 9000]),
        Some("socks") => ("SOCKS5", vec![1080, 1081, 9050, 10808, 10809]),
        _ => {
            let mut ports = vec![15432, 13306, 16379, 18080, 10808, 18888];
            ports.extend(10000..=10100);
            ("Custom", ports)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_port_available_detects_bound_and_freed_port() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();

        assert!(!is_port_available(port));
        drop(listener);
        assert!(is_port_available(port));
    }

    #[test]
    fn recommend_ports_excludes_used_in_config() {
        let used = vec![5432, 15432, 5433];
        let recs = recommend_ports(Some("POSTGRES"), &used, 6);

        assert!(!recs.is_empty());
        assert!(recs.len() <= 6);
        for rec in &recs {
            assert!(!used.contains(&rec.port));
        }
    }

    #[test]
    fn parse_lsof_pcu_extracts_owner_info() {
        let sample = "p448\ncControlCenter\nu501\nf10\np457\ncrapportd\nu501\n";
        let owner = parse_lsof_pcu(5432, sample).expect("should parse lsof output");
        assert_eq!(owner.port, 5432);
        assert_eq!(owner.pid, 448);
        assert_eq!(owner.process_name, "ControlCenter");
        assert_eq!(owner.user, "501");

        assert!(parse_lsof_pcu(5432, "").is_none());
        assert!(parse_lsof_pcu(5432, "f10\n").is_none());
    }
}
