//! First-run setup: is a key the right shape, and where it is kept. A key typed in the setup
//! window is checked against its own service, written to Updraft's own `.env` file (readable by
//! this user only), and never logged or sent anywhere else.

use std::io::Write;
use std::path::Path;

use crate::config::key_env;

/// The one harmless request (list the models) that tells a good key from a refused one, and the
/// header the key travels in: never in the address.
pub fn check_request(vendor: &str, key: &str) -> Option<(&'static str, &'static str, String)> {
    match vendor {
        "openai" => Some(("https://api.openai.com/v1/models", "Authorization", format!("Bearer {key}"))),
        "gemini" => Some(("https://generativelanguage.googleapis.com/v1beta/models?pageSize=1", "x-goog-api-key", key.to_string())),
        _ => None,
    }
}

pub fn looks_like_key(key: &str) -> bool {
    key.len() >= 12 && !key.chars().any(char::is_whitespace)
}

/// What a service's answer to the check says: ("ok" | "refused" | "unreachable", why).
pub fn verdict(service: &str, status: u16) -> (&'static str, String) {
    match status {
        200 => ("ok", String::new()),
        400 | 401 | 403 => ("refused", format!("{service} refused it ({status})")),
        _ => ("unreachable", format!("{service} answered {status}")),
    }
}

/// Keep the key in `home/.env`, replacing an earlier one of the same name, readable by this user only.
pub fn save_key(vendor: &str, key: &str, home: &Path) -> std::io::Result<()> {
    let name = key_env(vendor).ok_or_else(|| std::io::Error::other("unknown service"))?;
    let file = home.join(".env");
    let earlier = std::fs::read_to_string(&file).unwrap_or_else(|_| "# Read by Updraft. Keep this file to yourself.\n".into());
    let mut lines: Vec<&str> = earlier
        .lines()
        .filter(|line| {
            let line = line.trim();
            line.strip_prefix("export ").unwrap_or(line).split('=').next().unwrap_or_default().trim() != name
        })
        .collect();
    let added = format!("{name}={}", key.trim());
    lines.push(&added);
    std::fs::create_dir_all(home)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&file)?;
    out.write_all((lines.join("\n") + "\n").as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::read_env_file;

    #[test]
    fn a_saved_key_replaces_the_old_one_and_only_the_owner_can_read_it() {
        let home = std::env::temp_dir().join(format!("updraft-setup-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".env"), "# note\nexport OPENAI_API_KEY=old-one\nGEMINI_API_KEY=keep-me\n").unwrap();
        save_key("openai", "  new-test-value-123  ", &home).unwrap();
        let kept = read_env_file(&home.join(".env"));
        assert_eq!(kept.get("OPENAI_API_KEY").map(String::as_str), Some("new-test-value-123"));
        assert_eq!(kept.get("GEMINI_API_KEY").map(String::as_str), Some("keep-me"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(home.join(".env")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(save_key("nobody", "x", &home).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn key_shape_and_verdicts() {
        assert!(!looks_like_key("short"));
        assert!(!looks_like_key("has a space in it"));
        assert!(looks_like_key("abcdefghijkl"));
        assert_eq!(verdict("OpenAI", 200).0, "ok");
        assert_eq!(verdict("OpenAI", 401), ("refused", "OpenAI refused it (401)".to_string()));
        assert_eq!(verdict("OpenAI", 503).0, "unreachable");
        let (address, _, value) = check_request("openai", "k").unwrap();
        assert!(!address.contains('k') || !address.contains("=k"));
        assert_eq!(value, "Bearer k");
    }
}
