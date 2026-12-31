use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::models::SshKeyInfo;

const EXCLUDED_NAMES: &[&str] = &["config", "known_hosts", "authorized_keys"];

/// Returns `true` if the given filename is a candidate SSH private key.
fn is_private_key_candidate(path: &Path, name: &str) -> bool {
    if !path.is_file() {
        return false;
    }
    if name.starts_with('.') {
        return false;
    }
    if name.ends_with(".pub") {
        return false;
    }
    if EXCLUDED_NAMES.contains(&name) {
        return false;
    }
    if name.contains(".bak") {
        return false;
    }
    true
}

/// Parses `SHA256:...` fingerprints from `ssh-add -l` output.
fn parse_ssh_add_fingerprints(output: &str) -> HashSet<String> {
    output
        .lines()
        .filter_map(|line| {
            line.split_whitespace()
                .find(|token| token.starts_with("SHA256:"))
                .map(ToOwned::to_owned)
        })
        .collect()
}

/// Parses the `SHA256:...` fingerprint from `ssh-keygen -lf <path>` output.
fn parse_ssh_keygen_fingerprint(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        line.split_whitespace()
            .find(|token| token.starts_with("SHA256:"))
            .map(ToOwned::to_owned)
    })
}

fn loaded_agent_fingerprints() -> HashSet<String> {
    let Ok(output) = Command::new("ssh-add")
        .arg("-l")
        .stdin(Stdio::null())
        .output()
    else {
        return HashSet::new();
    };

    if !output.status.success() {
        return HashSet::new();
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_ssh_add_fingerprints(&stdout)
}

fn public_key_path(key_path: &Path) -> PathBuf {
    let mut os: OsString = key_path.as_os_str().to_os_string();
    os.push(".pub");
    PathBuf::from(os)
}

fn key_fingerprint(target_path: &Path) -> Option<String> {
    let output = Command::new("ssh-keygen")
        .arg("-lf")
        .arg(target_path)
        .stdin(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_ssh_keygen_fingerprint(&stdout)
}

/// Scans `ssh_dir` for private key candidates and checks whether each key is
/// currently loaded in `ssh-agent`.
pub fn list_ssh_keys_with_status(ssh_dir: &Path) -> Vec<SshKeyInfo> {
    let Ok(entries) = fs::read_dir(ssh_dir) else {
        return Vec::new();
    };

    let loaded_fingerprints = loaded_agent_fingerprints();
    let mut keys = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();

        if !is_private_key_candidate(&path, &name) {
            continue;
        }

        let pub_path = public_key_path(&path);
        let has_public_key = pub_path.is_file();
        let fingerprint_target = if has_public_key {
            pub_path.as_path()
        } else {
            path.as_path()
        };
        let fingerprint = key_fingerprint(fingerprint_target);
        let in_agent = fingerprint
            .as_ref()
            .is_some_and(|fp| loaded_fingerprints.contains(fp));

        keys.push(SshKeyInfo {
            path: path.to_string_lossy().into_owned(),
            name,
            has_public_key,
            in_agent,
            fingerprint,
        });
    }

    keys.sort_by(|a, b| a.name.cmp(&b.name));
    keys
}

/// Adds the SSH private key at `key_path` to the running `ssh-agent`.
pub fn add_ssh_key(key_path: &Path) -> Result<String, String> {
    let mut cmd = Command::new("ssh-add");
    cmd.env_remove("SSH_ASKPASS_REQUIRE");

    #[cfg(target_os = "macos")]
    cmd.arg("--apple-use-keychain");

    cmd.arg(key_path);

    let output = cmd
        .output()
        .map_err(|err| format!("Failed to execute ssh-add: {err}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if output.status.success() {
        let message = match (stdout.is_empty(), stderr.is_empty()) {
            (false, false) => format!("{stdout}\n{stderr}"),
            (false, true) => stdout,
            (true, false) => stderr,
            (true, true) => format!("Added SSH key: {}", key_path.display()),
        };
        Ok(message)
    } else {
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("ssh-add exited with status {}", output.status)
        };
        Err(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ssh_add_fingerprints() {
        let output = "\
256 SHA256:AbCdEf1234567890+/= user@macbook (ED25519)
3072 SHA256:XyZ9876543210abcdef /Users/test/.ssh/id_rsa (RSA)
1024 MD5:aa:bb:cc:dd legacy (DSA)
";
        let fps = parse_ssh_add_fingerprints(output);
        assert_eq!(fps.len(), 2);
        assert!(fps.contains("SHA256:AbCdEf1234567890+/="));
        assert!(fps.contains("SHA256:XyZ9876543210abcdef"));
    }

    #[test]
    fn parses_ssh_add_empty_agent_output() {
        let output = "The agent has no identities.\n";
        let fps = parse_ssh_add_fingerprints(output);
        assert!(fps.is_empty());
    }

    #[test]
    fn parses_ssh_keygen_fingerprint() {
        let output = "256 SHA256:KeyGenFp1234567890 user@host (ED25519)\n";
        assert_eq!(
            parse_ssh_keygen_fingerprint(output),
            Some("SHA256:KeyGenFp1234567890".to_string())
        );
    }

    #[test]
    fn returns_none_when_ssh_keygen_has_no_sha256_token() {
        let output = "id_missing is not a key file.\n";
        assert_eq!(parse_ssh_keygen_fingerprint(output), None);
    }
}
