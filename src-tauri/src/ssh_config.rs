use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::models::{
    ConfigDiffPreview, ConfigSnapshot, ExtraDirective, ForwardKind, ForwardRule, SshHostEntry,
};

const MAX_BACKUPS: usize = 5;

#[derive(Debug, Clone)]
struct HostBlock {
    entry: SshHostEntry,
    raw_lines: Vec<String>,
}

#[derive(Debug, Clone)]
enum ConfigSection {
    Preamble(Vec<String>),
    Host(HostBlock),
    TrailingRaw(Vec<String>),
}

#[derive(Debug, Clone)]
struct ParsedConfig {
    sections: Vec<ConfigSection>,
}

/// Computes a deterministic 64-bit FNV-1a hash formatted as 16-char lowercase hex.
pub fn compute_hash(content: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in content.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Loads a `ConfigSnapshot` from the given SSH config path.
pub fn load_config_snapshot(path: &Path) -> Result<ConfigSnapshot, String> {
    let backups = list_backups(path);
    if !path.exists() {
        return Ok(ConfigSnapshot {
            config_path: path.display().to_string(),
            exists: false,
            hash: String::new(),
            hosts: Vec::new(),
            backups,
        });
    }

    let content = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read SSH config '{}': {e}", path.display()))?;
    let hash = compute_hash(&content);
    let parsed = parse_config(&content);
    let mut hosts: Vec<SshHostEntry> = parsed
        .sections
        .iter()
        .filter_map(|s| match s {
            ConfigSection::Host(b) => Some(b.entry.clone()),
            _ => None,
        })
        .collect();

    hosts.extend(load_included_hosts(path, &parsed));

    Ok(ConfigSnapshot {
        config_path: path.display().to_string(),
        exists: true,
        hash,
        hosts,
        backups,
    })
}

/// Computes the exact config content that `upsert_host` would produce without writing to disk.
pub fn preview_upsert_diff(
    path: &Path,
    original_host: Option<&str>,
    entry: &SshHostEntry,
) -> Result<ConfigDiffPreview, String> {
    let before = if path.exists() {
        fs::read_to_string(path)
            .map_err(|e| format!("Failed to read SSH config '{}': {e}", path.display()))?
    } else {
        String::new()
    };
    let existing = if path.exists() {
        Some(before.as_str())
    } else {
        None
    };

    let after = compute_upserted_content(path, existing, original_host, entry)?;
    let changed = before != after;
    Ok(ConfigDiffPreview {
        before,
        after,
        changed,
    })
}

/// Inserts or updates a Host block in the SSH config file, preserving untouched blocks,
/// preamble, and comments. Uses hash guard, backup rotation, and atomic write.
pub fn upsert_host(
    path: &Path,
    original_host: Option<&str>,
    expected_hash: Option<&str>,
    entry: &SshHostEntry,
) -> Result<ConfigSnapshot, String> {
    let existing_content = read_and_verify_hash(path, expected_hash)?;
    let new_content =
        compute_upserted_content(path, existing_content.as_deref(), original_host, entry)?;

    ensure_secure_parent_dir(path)?;
    if path.exists() {
        create_backup(path)?;
    }
    atomic_write_secure(path, new_content.as_bytes())?;

    load_config_snapshot(path)
}

fn compute_upserted_content(
    path: &Path,
    existing_content: Option<&str>,
    original_host: Option<&str>,
    entry: &SshHostEntry,
) -> Result<String, String> {
    if entry.source_file.is_some() {
        return Err("Hosts from Include files are read-only in this editor".to_string());
    }

    let target_host = entry.host.trim();
    if target_host.is_empty() {
        return Err("Host alias cannot be empty".to_string());
    }

    let mut normalized_entry = entry.clone();
    normalized_entry.host = target_host.to_string();
    normalized_entry.is_wildcard = is_wildcard_pattern(&normalized_entry.host);
    normalized_entry.source_file = None;

    let mut parsed = match existing_content {
        Some(content) => parse_config(content),
        None => ParsedConfig {
            sections: Vec::new(),
        },
    };

    let lookup_host = original_host
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(target_host);

    let mut updated = false;
    for section in &mut parsed.sections {
        if let ConfigSection::Host(block) = section
            && block.entry.host == lookup_host
        {
            let preserved_comments = extract_block_comments(&block.raw_lines);
            let trailing_blanks = count_trailing_blank_lines(&block.raw_lines);
            let mut new_lines = render_host_block(&normalized_entry, &preserved_comments);
            for _ in 0..trailing_blanks {
                new_lines.push(String::new());
            }
            block.entry = normalized_entry.clone();
            block.raw_lines = new_lines;
            updated = true;
            break;
        }
    }

    if !updated {
        if is_included_host(path, &parsed, lookup_host) {
            return Err("Hosts from Include files are read-only in this editor".to_string());
        }
        ensure_trailing_blank_line(&mut parsed.sections);
        let new_lines = render_host_block(&normalized_entry, &[]);
        parsed.sections.push(ConfigSection::Host(HostBlock {
            entry: normalized_entry,
            raw_lines: new_lines,
        }));
    }

    Ok(render_config(&parsed))
}

/// Deletes a Host block from the SSH config file with hash guard, backup, and atomic write.
pub fn delete_host(
    path: &Path,
    host: &str,
    expected_hash: Option<&str>,
) -> Result<ConfigSnapshot, String> {
    let target = host.trim();
    if target.is_empty() {
        return Err("Host alias cannot be empty".to_string());
    }

    let existing_content = read_and_verify_hash(path, expected_hash)?
        .ok_or_else(|| format!("SSH config '{}' does not exist", path.display()))?;

    let mut parsed = parse_config(&existing_content);
    let before_len = parsed.sections.len();
    parsed.sections.retain(|section| match section {
        ConfigSection::Host(block) => block.entry.host != target,
        _ => true,
    });

    if parsed.sections.len() == before_len {
        if is_included_host(path, &parsed, target) {
            return Err("Hosts from Include files are read-only in this editor".to_string());
        }
        return Err(format!("Host '{target}' not found in SSH config"));
    }

    let new_content = render_config(&parsed);
    ensure_secure_parent_dir(path)?;
    create_backup(path)?;
    atomic_write_secure(path, new_content.as_bytes())?;

    load_config_snapshot(path)
}

/// Lists backup filenames (newest first) in the same directory as `path`.
pub fn list_backups(path: &Path) -> Vec<String> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let prefix = format!("{file_name}.bak.");

    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };

    let mut backups: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let p = entry.path();
            if !p.is_file() {
                return None;
            }
            let name = entry.file_name().to_str()?.to_string();
            if name.starts_with(&prefix) {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    backups.sort_by(|a, b| b.cmp(a));
    backups
}

/// Restores a named backup file into `path` after validating against path traversal.
pub fn restore_backup(path: &Path, backup_name: &str) -> Result<ConfigSnapshot, String> {
    validate_backup_name(path, backup_name)?;

    let parent = path
        .parent()
        .ok_or_else(|| "Invalid SSH config path: missing parent directory".to_string())?;
    let backup_path = parent.join(backup_name);
    if !backup_path.is_file() {
        return Err(format!("Backup '{backup_name}' does not exist"));
    }

    let backup_content = fs::read(&backup_path)
        .map_err(|e| format!("Failed to read backup '{backup_name}': {e}"))?;

    ensure_secure_parent_dir(path)?;
    if path.exists() {
        create_backup(path)?;
    }
    atomic_write_secure(path, &backup_content)?;

    load_config_snapshot(path)
}

/// Lists candidate private key file paths in `~/.ssh` (or custom `ssh_dir`).
pub fn list_ssh_keys(ssh_dir: &Path) -> Vec<String> {
    if !ssh_dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(ssh_dir) else {
        return Vec::new();
    };

    let mut keys: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let name = entry.file_name().to_str()?.to_string();
            if is_excluded_ssh_file(&name) {
                return None;
            }
            Some(path.display().to_string())
        })
        .collect();

    keys.sort();
    keys
}

fn is_excluded_ssh_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with('.') {
        return true;
    }
    if lower.ends_with(".pub") || lower.contains(".bak") {
        return true;
    }
    matches!(
        lower.as_str(),
        "config" | "known_hosts" | "known_hosts.old" | "authorized_keys" | "authorized_keys2"
    )
}

fn validate_backup_name(config_path: &Path, backup_name: &str) -> Result<(), String> {
    if backup_name.is_empty()
        || backup_name.contains('/')
        || backup_name.contains('\\')
        || backup_name.contains("..")
    {
        return Err("Invalid backup name".to_string());
    }

    let mut comps = Path::new(backup_name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return Err("Invalid backup name".to_string()),
    }

    let file_name = config_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid SSH config filename".to_string())?;
    let expected_prefix = format!("{file_name}.bak.");
    if !backup_name.starts_with(&expected_prefix) {
        return Err("Backup name does not match config prefix".to_string());
    }
    Ok(())
}

fn read_and_verify_hash(
    path: &Path,
    expected_hash: Option<&str>,
) -> Result<Option<String>, String> {
    if !path.exists() {
        if let Some(expected) = expected_hash
            && !expected.is_empty()
        {
            return Err(
                "SSH config was modified or deleted externally (expected file to exist)"
                    .to_string(),
            );
        }
        return Ok(None);
    }

    let content = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read SSH config '{}': {e}", path.display()))?;
    let current_hash = compute_hash(&content);
    if let Some(expected) = expected_hash
        && expected != current_hash
    {
        return Err(format!(
            "SSH config was modified externally (expected hash '{expected}', found '{current_hash}')"
        ));
    }
    Ok(Some(content))
}

fn ensure_secure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory '{}': {e}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o700);
            fs::set_permissions(parent, perms)
                .map_err(|e| format!("Failed to set permissions on '{}': {e}", parent.display()))?;
        }
    }
    Ok(())
}

fn create_backup(path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Invalid config path: missing parent".to_string())?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Invalid config filename".to_string())?;

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut backup_path = parent.join(format!("{file_name}.bak.{secs}"));
    if backup_path.exists() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        backup_path = parent.join(format!("{file_name}.bak.{secs}_{nanos:09}"));
        let mut counter = 1u32;
        while backup_path.exists() {
            backup_path = parent.join(format!("{file_name}.bak.{secs}_{nanos:09}_{counter}"));
            counter += 1;
        }
    }

    let content = fs::read(path)
        .map_err(|e| format!("Failed to read config for backup '{}': {e}", path.display()))?;
    atomic_write_secure(&backup_path, &content)?;

    // Prune older backups, keeping only MAX_BACKUPS newest
    let backups = list_backups(path);
    for old_name in backups.into_iter().skip(MAX_BACKUPS) {
        let _ = fs::remove_file(parent.join(old_name));
    }

    Ok(())
}

fn atomic_write_secure(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");

    let tmp_path = unique_temp_path(parent, file_name);
    {
        let mut file = fs::File::create(&tmp_path)
            .map_err(|e| format!("Failed to create temp file '{}': {e}", tmp_path.display()))?;
        file.write_all(bytes)
            .map_err(|e| format!("Failed to write temp file '{}': {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("Failed to sync temp file '{}': {e}", tmp_path.display()))?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o600);
        if let Err(e) = fs::set_permissions(&tmp_path, perms) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!(
                "Failed to set permissions on '{}': {e}",
                tmp_path.display()
            ));
        }
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to rename '{}' to '{}': {e}",
            tmp_path.display(),
            path.display()
        ));
    }

    Ok(())
}

fn unique_temp_path(parent: &Path, base_name: &str) -> PathBuf {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut candidate = parent.join(format!(".{base_name}.tmp.{pid}.{nanos}"));
    let mut seq = 0u32;
    while candidate.exists() {
        seq += 1;
        candidate = parent.join(format!(".{base_name}.tmp.{pid}.{nanos}.{seq}"));
    }
    candidate
}

fn parse_config(content: &str) -> ParsedConfig {
    let mut sections: Vec<ConfigSection> = Vec::new();
    let mut preamble: Vec<String> = Vec::new();
    let mut current_host: Option<HostBlock> = None;
    let mut trailing_raw: Option<Vec<String>> = None;

    for raw_line in content.lines() {
        let line = raw_line.to_string();

        if let Some(raw_vec) = trailing_raw.as_mut() {
            if let Some((key, val)) = parse_directive_line(&line)
                && key.eq_ignore_ascii_case("host")
            {
                let finished = trailing_raw.take().unwrap_or_default();
                sections.push(ConfigSection::TrailingRaw(finished));
                current_host = Some(new_host_block(val, line));
                continue;
            }
            raw_vec.push(line);
            continue;
        }

        if let Some((key, val)) = parse_directive_line(&line) {
            if key.eq_ignore_ascii_case("host") {
                if let Some(block) = current_host.take() {
                    sections.push(ConfigSection::Host(block));
                } else if !preamble.is_empty() {
                    sections.push(ConfigSection::Preamble(std::mem::take(&mut preamble)));
                }
                current_host = Some(new_host_block(val, line));
                continue;
            }

            if key.eq_ignore_ascii_case("match") {
                if let Some(block) = current_host.take() {
                    sections.push(ConfigSection::Host(block));
                } else if !preamble.is_empty() {
                    sections.push(ConfigSection::Preamble(std::mem::take(&mut preamble)));
                }
                trailing_raw = Some(vec![line]);
                continue;
            }

            if let Some(block) = current_host.as_mut() {
                apply_directive(&mut block.entry, &key, &val);
                block.raw_lines.push(line);
                continue;
            }
        }

        if let Some(block) = current_host.as_mut() {
            block.raw_lines.push(line);
        } else {
            preamble.push(line);
        }
    }

    if let Some(raw_vec) = trailing_raw {
        sections.push(ConfigSection::TrailingRaw(raw_vec));
    } else if let Some(block) = current_host {
        sections.push(ConfigSection::Host(block));
    } else if !preamble.is_empty() {
        sections.push(ConfigSection::Preamble(preamble));
    }

    ParsedConfig { sections }
}

fn new_host_block(host_value: String, raw_line: String) -> HostBlock {
    let host = host_value.trim().to_string();
    let is_wildcard = is_wildcard_pattern(&host);
    HostBlock {
        entry: SshHostEntry {
            host,
            host_name: None,
            user: None,
            port: None,
            identity_file: None,
            proxy_jump: None,
            server_alive_interval: None,
            server_alive_count_max: None,
            forwards: Vec::new(),
            extra_directives: Vec::new(),
            is_wildcard,
            source_file: None,
        },
        raw_lines: vec![raw_line],
    }
}

fn is_included_host(main_path: &Path, parsed: &ParsedConfig, host: &str) -> bool {
    load_included_hosts(main_path, parsed)
        .into_iter()
        .any(|entry| entry.host == host)
}

fn load_included_hosts(main_path: &Path, parsed: &ParsedConfig) -> Vec<SshHostEntry> {
    let base_dir = main_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let mut visited: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = fs::canonicalize(main_path) {
        visited.insert(canon);
    }

    let mut included_hosts = Vec::new();
    for section in &parsed.sections {
        let ConfigSection::Preamble(lines) = section else {
            continue;
        };
        for line in lines {
            let Some((key, val)) = parse_directive_line(line) else {
                continue;
            };
            if !key.eq_ignore_ascii_case("include") {
                continue;
            }
            for pattern in val.split_whitespace() {
                for inc_path in resolve_include_pattern(base_dir, pattern) {
                    let Ok(canon) = fs::canonicalize(&inc_path) else {
                        continue;
                    };
                    if !visited.insert(canon) {
                        continue;
                    }
                    let Ok(inc_content) = fs::read_to_string(&inc_path) else {
                        continue;
                    };
                    let inc_parsed = parse_config(&inc_content);
                    let source_str = inc_path.display().to_string();
                    for inc_section in inc_parsed.sections {
                        if let ConfigSection::Host(mut block) = inc_section {
                            block.entry.source_file = Some(source_str.clone());
                            included_hosts.push(block.entry);
                        }
                    }
                }
            }
        }
    }

    included_hosts
}

fn resolve_include_pattern(base_dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let expanded = expand_tilde_path(pattern);
    let resolved = if expanded.is_absolute() {
        expanded
    } else {
        base_dir.join(expanded)
    };

    let Some(file_name) = resolved.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };

    if !file_name.contains('*') {
        return if resolved.is_file() {
            vec![resolved]
        } else {
            Vec::new()
        };
    }

    let dir = resolved
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(base_dir);
    if !dir.is_dir() {
        return Vec::new();
    }

    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut matches: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let p = entry.path();
            if !p.is_file() {
                return None;
            }
            let name = entry.file_name().to_str()?.to_string();
            if wildcard_match(file_name, &name) {
                Some(p)
            } else {
                None
            }
        })
        .collect();

    matches.sort();
    matches
}

fn expand_tilde_path(pattern: &str) -> PathBuf {
    let home_dir = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if pattern == "~" {
        if let Some(home) = home_dir {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = pattern.strip_prefix("~/")
        && let Some(home) = home_dir
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(pattern)
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

fn is_wildcard_pattern(host: &str) -> bool {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.contains('*') || trimmed.contains('?') || trimmed.split_whitespace().count() > 1
}

/// Parses a non-comment SSH config line into `(key, value)`.
/// Supports `Key Value` and `Key = Value` / `Key=Value`.
fn parse_directive_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    let key_end = trimmed
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(trimmed.len());
    let key = trimmed[..key_end].trim();
    if key.is_empty() {
        return None;
    }

    let mut rest = trimmed[key_end..].trim_start();
    if let Some(after_eq) = rest.strip_prefix('=') {
        rest = after_eq.trim_start();
    }
    let value = strip_outer_quotes(rest.trim());
    Some((key.to_string(), value))
}

fn strip_outer_quotes(s: &str) -> String {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        return s[1..s.len() - 1].to_string();
    }
    s.to_string()
}

fn apply_directive(entry: &mut SshHostEntry, key: &str, val: &str) {
    match key.to_ascii_lowercase().as_str() {
        "hostname" => {
            if entry.host_name.is_none() {
                entry.host_name = non_empty(val);
            }
        }
        "user" => {
            if entry.user.is_none() {
                entry.user = non_empty(val);
            }
        }
        "port" => {
            if entry.port.is_none() {
                entry.port = val.trim().parse::<u16>().ok();
            }
        }
        "identityfile" => {
            if entry.identity_file.is_none() {
                entry.identity_file = non_empty(val);
            }
        }
        "proxyjump" => {
            if entry.proxy_jump.is_none() {
                entry.proxy_jump = non_empty(val);
            }
        }
        "serveraliveinterval" => {
            if entry.server_alive_interval.is_none() {
                entry.server_alive_interval = val.trim().parse::<u32>().ok();
            }
        }
        "serveralivecountmax" => {
            if entry.server_alive_count_max.is_none() {
                entry.server_alive_count_max = val.trim().parse::<u32>().ok();
            }
        }
        "localforward" => {
            if let Some(rule) = parse_two_arg_forward(ForwardKind::Local, val) {
                entry.forwards.push(rule);
            }
        }
        "remoteforward" => {
            if let Some(rule) = parse_two_arg_forward(ForwardKind::Remote, val) {
                entry.forwards.push(rule);
            }
        }
        "dynamicforward" => {
            if let Some(rule) = parse_dynamic_forward(val) {
                entry.forwards.push(rule);
            }
        }
        _ => {
            entry.extra_directives.push(ExtraDirective {
                key: key.to_string(),
                value: val.to_string(),
            });
        }
    }
}

fn non_empty(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn parse_two_arg_forward(kind: ForwardKind, val: &str) -> Option<ForwardRule> {
    let parts: Vec<&str> = val.split_whitespace().collect();
    if parts.len() < 2 {
        return None;
    }

    let (bind_address, local_port) = parse_bind_port(parts[0])?;
    let (remote_host, remote_port) = parse_host_port(parts[1])?;

    Some(ForwardRule {
        kind,
        bind_address,
        local_port,
        remote_host: Some(remote_host),
        remote_port: Some(remote_port),
    })
}

fn parse_dynamic_forward(val: &str) -> Option<ForwardRule> {
    let token = val.split_whitespace().next()?;
    let (bind_address, local_port) = parse_bind_port(token)?;
    Some(ForwardRule {
        kind: ForwardKind::Dynamic,
        bind_address,
        local_port,
        remote_host: None,
        remote_port: None,
    })
}

fn parse_bind_port(spec: &str) -> Option<(Option<String>, u16)> {
    let s = spec.trim();
    if let Ok(port) = s.parse::<u16>() {
        return Some((None, port));
    }

    if let Some(rest) = s.strip_prefix('[') {
        let close = rest.find(']')?;
        let addr = rest[..close].trim();
        let after = rest[close + 1..].strip_prefix(':')?;
        let port = after.trim().parse::<u16>().ok()?;
        let bind = if addr.is_empty() {
            None
        } else {
            Some(addr.to_string())
        };
        return Some((bind, port));
    }

    let idx = s.rfind(':')?;
    let addr = s[..idx].trim();
    let port = s[idx + 1..].trim().parse::<u16>().ok()?;
    let bind = if addr.is_empty() {
        None
    } else {
        Some(addr.to_string())
    };
    Some((bind, port))
}

fn parse_host_port(spec: &str) -> Option<(String, u16)> {
    let s = spec.trim();
    if let Some(rest) = s.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = rest[..close].trim();
        let after = rest[close + 1..].strip_prefix(':')?;
        let port = after.trim().parse::<u16>().ok()?;
        if host.is_empty() {
            return None;
        }
        return Some((host.to_string(), port));
    }

    let idx = s.rfind(':')?;
    let host = s[..idx].trim();
    let port = s[idx + 1..].trim().parse::<u16>().ok()?;
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port))
}

fn extract_block_comments(raw_lines: &[String]) -> Vec<String> {
    raw_lines
        .iter()
        .filter(|line| line.trim_start().starts_with('#'))
        .cloned()
        .collect()
}

fn count_trailing_blank_lines(raw_lines: &[String]) -> usize {
    raw_lines
        .iter()
        .rev()
        .take_while(|line| line.trim().is_empty())
        .count()
}

fn ensure_trailing_blank_line(sections: &mut [ConfigSection]) {
    let Some(last) = sections.last_mut() else {
        return;
    };
    let lines = match last {
        ConfigSection::Preamble(l) | ConfigSection::TrailingRaw(l) => l,
        ConfigSection::Host(b) => &mut b.raw_lines,
    };
    if let Some(last_line) = lines.last()
        && !last_line.trim().is_empty()
    {
        lines.push(String::new());
    }
}

fn format_bind_port(bind: Option<&str>, port: u16) -> String {
    match bind.map(str::trim).filter(|s| !s.is_empty()) {
        Some(addr) => {
            if addr.contains(':') && !addr.starts_with('[') {
                format!("[{addr}]:{port}")
            } else {
                format!("{addr}:{port}")
            }
        }
        None => port.to_string(),
    }
}

fn format_host_port(host: &str, port: u16) -> String {
    let h = host.trim();
    if h.contains(':') && !h.starts_with('[') {
        format!("[{h}]:{port}")
    } else {
        format!("{h}:{port}")
    }
}

fn render_host_block(entry: &SshHostEntry, comments: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("Host {}", entry.host));

    for comment in comments {
        lines.push(comment.clone());
    }

    if let Some(v) = &entry.host_name {
        lines.push(format!("    HostName {v}"));
    }
    if let Some(v) = &entry.user {
        lines.push(format!("    User {v}"));
    }
    if let Some(v) = entry.port {
        lines.push(format!("    Port {v}"));
    }
    if let Some(v) = &entry.identity_file {
        lines.push(format!("    IdentityFile {v}"));
    }
    if let Some(v) = &entry.proxy_jump {
        lines.push(format!("    ProxyJump {v}"));
    }
    if let Some(v) = entry.server_alive_interval {
        lines.push(format!("    ServerAliveInterval {v}"));
    }
    if let Some(v) = entry.server_alive_count_max {
        lines.push(format!("    ServerAliveCountMax {v}"));
    }

    for rule in &entry.forwards {
        match rule.kind {
            ForwardKind::Local => {
                let left = format_bind_port(rule.bind_address.as_deref(), rule.local_port);
                if let (Some(rh), Some(rp)) = (&rule.remote_host, rule.remote_port) {
                    let right = format_host_port(rh, rp);
                    lines.push(format!("    LocalForward {left} {right}"));
                }
            }
            ForwardKind::Remote => {
                let left = format_bind_port(rule.bind_address.as_deref(), rule.local_port);
                if let (Some(rh), Some(rp)) = (&rule.remote_host, rule.remote_port) {
                    let right = format_host_port(rh, rp);
                    lines.push(format!("    RemoteForward {left} {right}"));
                }
            }
            ForwardKind::Dynamic => {
                let spec = format_bind_port(rule.bind_address.as_deref(), rule.local_port);
                lines.push(format!("    DynamicForward {spec}"));
            }
        }
    }

    for extra in &entry.extra_directives {
        lines.push(format!("    {} {}", extra.key, extra.value));
    }

    lines
}

fn render_config(parsed: &ParsedConfig) -> String {
    let mut all_lines: Vec<String> = Vec::new();
    for section in &parsed.sections {
        match section {
            ConfigSection::Preamble(lines) | ConfigSection::TrailingRaw(lines) => {
                all_lines.extend(lines.iter().cloned());
            }
            ConfigSection::Host(block) => {
                all_lines.extend(block.raw_lines.iter().cloned());
            }
        }
    }

    if all_lines.is_empty() {
        return String::new();
    }

    let mut out = all_lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(1);

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir().join(format!(
                "ssh_tunnel_test_{prefix}_{}_{}_{}",
                std::process::id(),
                nanos,
                id
            ));
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self { path: dir }
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn sample_entry(host: &str) -> SshHostEntry {
        SshHostEntry {
            host: host.to_string(),
            host_name: Some("10.0.0.10".to_string()),
            user: Some("ubuntu".to_string()),
            port: Some(2222),
            identity_file: Some("~/.ssh/id_ed25519".to_string()),
            proxy_jump: Some("bastion".to_string()),
            server_alive_interval: Some(30),
            server_alive_count_max: Some(3),
            forwards: vec![
                ForwardRule {
                    kind: ForwardKind::Local,
                    bind_address: Some("127.0.0.1".to_string()),
                    local_port: 5432,
                    remote_host: Some("db.internal".to_string()),
                    remote_port: Some(5432),
                },
                ForwardRule {
                    kind: ForwardKind::Dynamic,
                    bind_address: None,
                    local_port: 1080,
                    remote_host: None,
                    remote_port: None,
                },
            ],
            extra_directives: vec![ExtraDirective {
                key: "Compression".to_string(),
                value: "yes".to_string(),
            }],
            is_wildcard: false,
            source_file: None,
        }
    }

    #[test]
    fn parses_directives_comments_and_forwards() {
        let dir = TempDirGuard::new("parse");
        let cfg = dir.path.join("config");
        let raw = "\
# Global preamble comment
ServerAliveInterval 60

Host prod-db
    # DB tunnel comment
    hostname 192.168.1.50
    USER deploy
    port 2200
    IdentityFile ~/.ssh/prod_key
    ProxyJump jumpbox
    ServerAliveInterval 15
    ServerAliveCountMax 4
    LocalForward 5432 127.0.0.1:5432
    RemoteForward [::1]:8080 localhost:3000
    DynamicForward 127.0.0.1:1080
    ForwardAgent yes

Host *.internal
    User admin
";
        fs::write(&cfg, raw).unwrap();

        let snap = load_config_snapshot(&cfg).unwrap();
        assert!(snap.exists);
        assert_eq!(snap.hash, compute_hash(raw));
        assert_eq!(snap.hosts.len(), 2);

        let prod = &snap.hosts[0];
        assert_eq!(prod.host, "prod-db");
        assert!(!prod.is_wildcard);
        assert_eq!(prod.host_name.as_deref(), Some("192.168.1.50"));
        assert_eq!(prod.user.as_deref(), Some("deploy"));
        assert_eq!(prod.port, Some(2200));
        assert_eq!(prod.identity_file.as_deref(), Some("~/.ssh/prod_key"));
        assert_eq!(prod.proxy_jump.as_deref(), Some("jumpbox"));
        assert_eq!(prod.server_alive_interval, Some(15));
        assert_eq!(prod.server_alive_count_max, Some(4));
        assert_eq!(prod.forwards.len(), 3);
        assert_eq!(prod.forwards[0].kind, ForwardKind::Local);
        assert_eq!(prod.forwards[0].bind_address, None);
        assert_eq!(prod.forwards[0].local_port, 5432);
        assert_eq!(prod.forwards[0].remote_host.as_deref(), Some("127.0.0.1"));
        assert_eq!(prod.forwards[0].remote_port, Some(5432));

        assert_eq!(prod.forwards[1].kind, ForwardKind::Remote);
        assert_eq!(prod.forwards[1].bind_address.as_deref(), Some("::1"));
        assert_eq!(prod.forwards[1].local_port, 8080);
        assert_eq!(prod.forwards[1].remote_host.as_deref(), Some("localhost"));
        assert_eq!(prod.forwards[1].remote_port, Some(3000));

        assert_eq!(prod.forwards[2].kind, ForwardKind::Dynamic);
        assert_eq!(prod.forwards[2].bind_address.as_deref(), Some("127.0.0.1"));
        assert_eq!(prod.forwards[2].local_port, 1080);

        assert_eq!(
            prod.extra_directives,
            vec![ExtraDirective {
                key: "ForwardAgent".to_string(),
                value: "yes".to_string(),
            }]
        );

        let wildcard = &snap.hosts[1];
        assert_eq!(wildcard.host, "*.internal");
        assert!(wildcard.is_wildcard);
    }

    #[test]
    fn preserves_untouched_blocks_and_comments_on_upsert() {
        let dir = TempDirGuard::new("preserve");
        let cfg = dir.path.join("config");
        let raw = "\
# Top preamble
AddKeysToAgent yes

# Untouched host
Host alpha
  HostName 1.1.1.1
  User alice
  # Inline alpha comment
  TCPKeepAlive yes

Host beta
    # Beta comment
    HostName 2.2.2.2
    User bob
";
        fs::write(&cfg, raw).unwrap();
        let initial = load_config_snapshot(&cfg).unwrap();

        let mut updated_beta = sample_entry("beta");
        updated_beta.host_name = Some("2.2.2.99".to_string());

        let snap = upsert_host(&cfg, Some("beta"), Some(&initial.hash), &updated_beta).unwrap();
        assert_eq!(snap.hosts.len(), 2);

        let after_raw = fs::read_to_string(&cfg).unwrap();
        assert!(after_raw.contains("# Top preamble\nAddKeysToAgent yes"));
        assert!(after_raw.contains("Host alpha\n  HostName 1.1.1.1\n  User alice\n  # Inline alpha comment\n  TCPKeepAlive yes"));
        assert!(after_raw.contains("# Beta comment"));
        assert!(after_raw.contains("HostName 2.2.2.99"));
        assert!(after_raw.contains("LocalForward 127.0.0.1:5432 db.internal:5432"));
        assert!(after_raw.contains("DynamicForward 1080"));
    }

    #[test]
    fn rejects_upsert_on_hash_mismatch() {
        let dir = TempDirGuard::new("hash_guard");
        let cfg = dir.path.join("config");
        fs::write(&cfg, "Host one\n    HostName 1.2.3.4\n").unwrap();

        let entry = sample_entry("two");
        let err = upsert_host(&cfg, None, Some("deadbeef00000000"), &entry).unwrap_err();
        assert!(err.contains("modified externally"));
    }

    #[test]
    fn creates_backups_with_retention_and_restores_safely() {
        let dir = TempDirGuard::new("backup");
        let cfg = dir.path.join("config");

        let mut snap = upsert_host(&cfg, None, None, &sample_entry("h1")).unwrap();
        let first_hash = snap.hash.clone();

        for i in 2..=8 {
            let name = format!("h{i}");
            snap = upsert_host(&cfg, None, Some(&snap.hash), &sample_entry(&name)).unwrap();
        }

        let backups = list_backups(&cfg);
        assert_eq!(backups.len(), MAX_BACKUPS);

        // Path traversal must be rejected
        assert!(restore_backup(&cfg, "../evil").is_err());
        assert!(restore_backup(&cfg, "sub/config.bak.1").is_err());

        // Restore oldest remaining backup and verify host count drops
        let oldest_kept = backups.last().unwrap().clone();
        let restored = restore_backup(&cfg, &oldest_kept).unwrap();
        assert!(restored.hosts.len() < 8);
        assert_ne!(restored.hash, first_hash);
    }

    #[test]
    fn deletes_host_and_lists_ssh_keys() {
        let dir = TempDirGuard::new("delete_keys");
        let cfg = dir.path.join("config");
        fs::write(
            &cfg,
            "Host a\n    HostName 1.1.1.1\n\nHost b\n    HostName 2.2.2.2\n",
        )
        .unwrap();
        fs::write(dir.path.join("id_ed25519"), "PRIVATE").unwrap();
        fs::write(dir.path.join("id_ed25519.pub"), "PUBLIC").unwrap();
        fs::write(dir.path.join("known_hosts"), "KH").unwrap();
        fs::write(dir.path.join("authorized_keys"), "AK").unwrap();
        fs::write(dir.path.join("config.bak.123"), "BAK").unwrap();

        let keys = list_ssh_keys(&dir.path);
        assert_eq!(keys.len(), 1);
        assert!(keys[0].ends_with("id_ed25519"));

        let snap = load_config_snapshot(&cfg).unwrap();
        let after_del = delete_host(&cfg, "a", Some(&snap.hash)).unwrap();
        assert_eq!(after_del.hosts.len(), 1);
        assert_eq!(after_del.hosts[0].host, "b");
    }

    #[test]
    fn preview_upsert_diff_returns_before_and_after_without_touching_disk() {
        let dir = TempDirGuard::new("preview_diff");
        let cfg = dir.path.join("config");
        let missing_preview = preview_upsert_diff(&cfg, None, &sample_entry("new-host")).unwrap();
        assert_eq!(missing_preview.before, "");
        assert!(missing_preview.after.contains("Host new-host"));
        assert!(missing_preview.changed);
        assert!(!cfg.exists());
        assert!(list_backups(&cfg).is_empty());

        let initial = "Host alpha\n    HostName 1.1.1.1\n";
        fs::write(&cfg, initial).unwrap();

        let mut updated = sample_entry("alpha");
        updated.host_name = Some("9.9.9.9".to_string());
        let edit_preview = preview_upsert_diff(&cfg, Some("alpha"), &updated).unwrap();
        assert_eq!(edit_preview.before, initial);
        assert!(edit_preview.after.contains("HostName 9.9.9.9"));
        assert!(edit_preview.changed);
        assert_eq!(fs::read_to_string(&cfg).unwrap(), initial);
        assert!(list_backups(&cfg).is_empty());

        let same_preview = preview_upsert_diff(&cfg, Some("alpha"), &updated).unwrap();
        assert_ne!(same_preview.before, same_preview.after);

        let snap = upsert_host(&cfg, Some("alpha"), None, &updated).unwrap();
        let current_text = fs::read_to_string(&cfg).unwrap();
        let noop_preview = preview_upsert_diff(&cfg, Some("alpha"), &snap.hosts[0]).unwrap();
        assert_eq!(noop_preview.before, current_text);
        assert_eq!(noop_preview.after, current_text);
        assert!(!noop_preview.changed);
    }

    #[test]
    fn loads_include_glob_hosts_with_source_file_and_blocks_writes() {
        let dir = TempDirGuard::new("include");
        let cfg = dir.path.join("config");
        let conf_d = dir.path.join("config.d");
        fs::create_dir_all(&conf_d).unwrap();

        let inc_a = conf_d.join("01-work.conf");
        let inc_ignored = conf_d.join("notes.txt");
        fs::write(
            &inc_a,
            "Host work-bastion\n    HostName 10.20.30.40\n    User ops\n",
        )
        .unwrap();
        fs::write(&inc_ignored, "Host ignored\n    HostName 1.2.3.4\n").unwrap();

        fs::write(
            &cfg,
            "include config.d/*.conf\n\nHost main-box\n    HostName 127.0.0.1\n",
        )
        .unwrap();

        let snap = load_config_snapshot(&cfg).unwrap();
        assert_eq!(snap.hosts.len(), 2);

        let main_host = snap.hosts.iter().find(|h| h.host == "main-box").unwrap();
        assert_eq!(main_host.source_file, None);

        let inc_host = snap
            .hosts
            .iter()
            .find(|h| h.host == "work-bastion")
            .unwrap();
        assert_eq!(
            inc_host.source_file.as_deref(),
            Some(inc_a.display().to_string().as_str())
        );
        assert_eq!(inc_host.host_name.as_deref(), Some("10.20.30.40"));
        assert_eq!(inc_host.user.as_deref(), Some("ops"));

        let err_edit = upsert_host(&cfg, Some("work-bastion"), None, inc_host).unwrap_err();
        assert_eq!(
            err_edit,
            "Hosts from Include files are read-only in this editor"
        );

        let mut spoofed_none = inc_host.clone();
        spoofed_none.source_file = None;
        let err_edit_by_name =
            upsert_host(&cfg, Some("work-bastion"), None, &spoofed_none).unwrap_err();
        assert_eq!(
            err_edit_by_name,
            "Hosts from Include files are read-only in this editor"
        );

        let err_del = delete_host(&cfg, "work-bastion", None).unwrap_err();
        assert_eq!(
            err_del,
            "Hosts from Include files are read-only in this editor"
        );
    }
}
