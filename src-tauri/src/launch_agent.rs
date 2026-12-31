use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const LAUNCH_AGENT_LABEL: &str = "com.pallakadev.ssh-tunnel";
const LAUNCH_AGENT_FILENAME: &str = "com.pallakadev.ssh-tunnel.plist";

fn launch_agent_plist_path() -> Result<PathBuf, String> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME environment variable is not set".to_string())?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(LAUNCH_AGENT_FILENAME))
}

fn escape_xml(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn build_launch_agent_plist(exe_path: &Path) -> String {
    let exe_str = escape_xml(&exe_path.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LAUNCH_AGENT_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe_str}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
    )
}

fn is_launch_at_login_enabled_at(plist_path: &Path) -> bool {
    plist_path.exists()
}

fn set_launch_at_login_at(
    plist_path: &Path,
    exe_path: &Path,
    enabled: bool,
) -> Result<bool, String> {
    if !enabled {
        if plist_path.exists() {
            fs::remove_file(plist_path)
                .map_err(|err| format!("Failed to remove LaunchAgent plist: {err}"))?;
        }
        return Ok(false);
    }

    if let Some(parent) = plist_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed to create LaunchAgents directory: {err}"))?;
    }

    let plist_xml = build_launch_agent_plist(exe_path);
    fs::write(plist_path, plist_xml)
        .map_err(|err| format!("Failed to write LaunchAgent plist: {err}"))?;

    Ok(true)
}

/// Returns `true` if the macOS LaunchAgent plist exists at
/// `~/Library/LaunchAgents/com.pallakadev.ssh-tunnel.plist`.
pub fn is_launch_at_login_enabled() -> bool {
    #[cfg(target_os = "macos")]
    {
        launch_agent_plist_path()
            .map(|path| is_launch_at_login_enabled_at(&path))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Enables or disables launch-at-login by creating or removing the macOS
/// LaunchAgent plist file.
pub fn set_launch_at_login(enabled: bool) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        let plist_path = launch_agent_plist_path()?;
        if !enabled {
            return set_launch_at_login_at(&plist_path, Path::new(""), false);
        }

        let exe_path = env::current_exe()
            .map_err(|err| format!("Failed to resolve current executable: {err}"))?;
        set_launch_at_login_at(&plist_path, &exe_path, true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = enabled;
        Err("Launch at login is currently supported on macOS only".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_plist_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after unix epoch")
            .as_nanos();
        env::temp_dir()
            .join(format!("ssh-tunnel-launch-agent-{tag}-{nanos}"))
            .join(LAUNCH_AGENT_FILENAME)
    }

    #[test]
    fn generates_valid_plist_xml_with_escaped_path() {
        let exe = Path::new("/Applications/SSH & Tunnel/Contents/MacOS/ssh-tunnel");
        let xml = build_launch_agent_plist(exe);

        assert!(xml.contains("<key>Label</key>"));
        assert!(xml.contains("<string>com.pallakadev.ssh-tunnel</string>"));
        assert!(xml.contains("<key>ProgramArguments</key>"));
        assert!(
            xml.contains(
                "<string>/Applications/SSH &amp; Tunnel/Contents/MacOS/ssh-tunnel</string>"
            )
        );
        assert!(xml.contains("<key>RunAtLoad</key>"));
        assert!(xml.contains("<true/>"));
    }

    #[test]
    fn toggles_plist_file_on_and_off() {
        let plist_path = temp_plist_path("toggle");
        let parent = plist_path
            .parent()
            .expect("temp plist has parent")
            .to_path_buf();
        let exe = Path::new("/Applications/ssh-tunnel.app/Contents/MacOS/ssh-tunnel");

        assert!(!is_launch_at_login_enabled_at(&plist_path));

        let enabled = set_launch_at_login_at(&plist_path, exe, true).expect("enable should work");
        assert!(enabled);
        assert!(is_launch_at_login_enabled_at(&plist_path));

        let contents = fs::read_to_string(&plist_path).expect("plist should be readable");
        assert!(contents.contains(LAUNCH_AGENT_LABEL));
        assert!(contents.contains(&exe.to_string_lossy().into_owned()));

        let disabled =
            set_launch_at_login_at(&plist_path, exe, false).expect("disable should work");
        assert!(!disabled);
        assert!(!is_launch_at_login_enabled_at(&plist_path));

        // Disabling again when already absent should succeed cleanly.
        let disabled_again =
            set_launch_at_login_at(&plist_path, exe, false).expect("idempotent disable");
        assert!(!disabled_again);

        let _ = fs::remove_dir_all(parent);
    }
}
