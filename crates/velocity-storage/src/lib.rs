//! SQLite persistence. One database per profile (`profiles/<name>/database/velocity.db`);
//! private windows use [`Store::open_in_memory`] so nothing reaches disk.
//!
//! All calls are synchronous and quick; the app runs them off the UI thread
//! where they could block (history search over large tables).

mod bookmarks;
mod history;
mod migrations;
mod session;
mod settings;

pub use bookmarks::{Bookmark, BookmarkId, BookmarkNode};
pub use history::{HistoryEntry, HistoryQuery};
pub use session::{SessionSnapshot, SessionTab, SessionWorkspace};

use rusqlite::Connection;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored data is malformed: {0}")]
    Json(#[from] serde_json::Error),
    #[error(
        "database schema version {found} is newer than this Velocity understands ({supported})"
    )]
    TooNew { found: i64, supported: i64 },
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, StorageError>;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(conn)
    }

    /// A store that lives only as long as this value (private browsing, tests).
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        let mut store = Self { conn };
        migrations::run(&mut store.conn)?;
        Ok(store)
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_database_is_at_latest_schema() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.schema_version().unwrap(), migrations::LATEST);
    }

    #[test]
    fn reopening_a_file_keeps_data_and_schema() {
        let dir = std::env::temp_dir().join(format!("velocity-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("velocity.db");
        {
            let s = Store::open(&path).unwrap();
            s.set_setting("k", "v").unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.get_setting("k").unwrap().as_deref(), Some("v"));
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }
}
