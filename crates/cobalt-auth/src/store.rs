//! Local token persistence behind the `TokenStore` trait so OS keychain
//! (`keyring`) integration can drop in cleanly without altering callers.

use std::path::PathBuf;

use anyhow::{Context, Result};
use cobalt_protocol::AuthSession;

/// Persistence abstraction for the user's active Cobalt `AuthSession`.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<AuthSession>>;
    fn save(&self, session: &AuthSession) -> Result<()>;
    fn clear(&self) -> Result<()>;
}

/// File-backed `TokenStore` (`~/.cobalt/auth.json`) with restrictive permissions on Unix.
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    path: PathBuf,
}

impl FileTokenStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Resolves the default user-scoped path (`$HOME/.cobalt/auth.json` or `%USERPROFILE%\.cobalt\auth.json`).
    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join(".cobalt").join("auth.json")
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl TokenStore for FileTokenStore {
    fn load(&self) -> Result<Option<AuthSession>> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(&self.path)
            .with_context(|| format!("failed to read auth session from {}", self.path.display()))?;
        let session: AuthSession = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse auth session at {}", self.path.display()))?;
        Ok(Some(session))
    }

    fn save(&self, session: &AuthSession) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create auth directory {}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(session)?;
        std::fs::write(&self.path, json)
            .with_context(|| format!("failed to write auth session to {}", self.path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            let _ = std::fs::set_permissions(&self.path, perms);
        }

        Ok(())
    }

    fn clear(&self) -> Result<()> {
        if self.path.exists() {
            std::fs::remove_file(&self.path).with_context(|| {
                format!("failed to remove auth session at {}", self.path.display())
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use cobalt_protocol::{AuthenticatedUser, OAuthProvider, SessionMode};
    use tempfile::tempdir;
    use uuid::Uuid;

    #[test]
    fn file_token_store_saves_loads_and_clears() {
        let dir = tempdir().unwrap();
        let store = FileTokenStore::new(dir.path().join("nested").join("auth.json"));
        assert!(store.load().unwrap().is_none());

        let session = AuthSession {
            access_token: "access-123".into(),
            refresh_token: Some("refresh-456".into()),
            expires_at: Utc::now() + Duration::hours(8),
            user: AuthenticatedUser {
                id: Uuid::new_v4(),
                email: "engineer@cobalt.dev".into(),
                display_name: "Engineer".into(),
                provider: Some(OAuthProvider::Google),
            },
            mode: SessionMode::B2cPractice,
            invite_id: None,
        };

        store.save(&session).unwrap();
        let loaded = store.load().unwrap().expect("session should be persisted");
        assert_eq!(loaded, session);

        store.clear().unwrap();
        assert!(store.load().unwrap().is_none());
    }
}
