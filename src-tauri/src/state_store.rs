use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::models::HostMetadata;

/// Loads all host metadata from a JSON state file.
/// Returns an empty map if the file does not exist or is empty.
pub fn load_all(path: &Path) -> Result<HashMap<String, HostMetadata>, String> {
    if !path.exists() {
        return Ok(HashMap::new());
    }

    let content = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read state store '{}': {e}", path.display()))?;
    if content.trim().is_empty() {
        return Ok(HashMap::new());
    }

    serde_json::from_str::<HashMap<String, HostMetadata>>(&content)
        .map_err(|e| format!("Failed to parse state store '{}': {e}", path.display()))
}

/// Persists the entire host metadata map to disk atomically.
pub fn save_all(path: &Path, data: &HashMap<String, HostMetadata>) -> Result<(), String> {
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

    let json = serde_json::to_string_pretty(data)
        .map_err(|e| format!("Failed to serialize state store: {e}"))?;
    atomic_write(path, json.as_bytes())
}

/// Inserts or updates metadata for a given host alias and persists to disk.
pub fn upsert_metadata(
    path: &Path,
    host: &str,
    metadata: HostMetadata,
) -> Result<HashMap<String, HostMetadata>, String> {
    let key = host.trim();
    if key.is_empty() {
        return Err("Host alias cannot be empty".to_string());
    }

    let mut map = load_all(path)?;
    map.insert(key.to_string(), metadata);
    save_all(path, &map)?;
    Ok(map)
}

/// Deletes metadata for a given host alias and persists to disk.
pub fn delete_metadata(path: &Path, host: &str) -> Result<HashMap<String, HostMetadata>, String> {
    let mut map = load_all(path)?;
    if map.remove(host.trim()).is_some() {
        save_all(path, &map)?;
    }
    Ok(map)
}

/// Moves metadata from `old_host` to `new_host` (if present) and persists to disk.
pub fn rename_metadata(
    path: &Path,
    old_host: &str,
    new_host: &str,
) -> Result<HashMap<String, HostMetadata>, String> {
    let old_key = old_host.trim();
    let new_key = new_host.trim();
    if new_key.is_empty() {
        return Err("New host alias cannot be empty".to_string());
    }

    let mut map = load_all(path)?;
    if old_key != new_key
        && let Some(meta) = map.remove(old_key)
    {
        map.insert(new_key.to_string(), meta);
        save_all(path, &map)?;
    }
    Ok(map)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("state.json");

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
                "state_store_test_{prefix}_{}_{}_{}",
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

    #[test]
    fn load_missing_returns_empty_and_upsert_persists() {
        let dir = TempDirGuard::new("upsert");
        let state_path = dir.path.join("state.json");

        assert!(load_all(&state_path).unwrap().is_empty());

        let meta = HostMetadata {
            alias: Some("Production DB".to_string()),
            group: Some("prod".to_string()),
            favorite: true,
            auto_reconnect: true,
            notes: Some("Primary read replica".to_string()),
        };

        let map = upsert_metadata(&state_path, "prod-db", meta.clone()).unwrap();
        assert_eq!(map.get("prod-db"), Some(&meta));

        let reloaded = load_all(&state_path).unwrap();
        assert_eq!(reloaded.get("prod-db"), Some(&meta));
    }

    #[test]
    fn rename_and_delete_metadata_work() {
        let dir = TempDirGuard::new("rename_delete");
        let state_path = dir.path.join("state.json");

        let meta = HostMetadata {
            alias: Some("Staging".to_string()),
            group: None,
            favorite: false,
            auto_reconnect: false,
            notes: None,
        };
        upsert_metadata(&state_path, "old-host", meta.clone()).unwrap();

        let renamed = rename_metadata(&state_path, "old-host", "new-host").unwrap();
        assert!(!renamed.contains_key("old-host"));
        assert_eq!(renamed.get("new-host"), Some(&meta));

        let after_del = delete_metadata(&state_path, "new-host").unwrap();
        assert!(after_del.is_empty());
        assert!(load_all(&state_path).unwrap().is_empty());
    }
}
