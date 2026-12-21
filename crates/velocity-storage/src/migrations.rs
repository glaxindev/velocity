use crate::{Result, StorageError};
use rusqlite::Connection;

/// Each entry moves the schema from version `i` to `i + 1`. Never edit a shipped
/// migration; append a new one.
const MIGRATIONS: &[&str] = &[
    // 1: initial schema
    r#"
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );

    CREATE TABLE workspaces (
        id       TEXT PRIMARY KEY,
        name     TEXT NOT NULL,
        icon     TEXT,
        accent   TEXT NOT NULL,
        position INTEGER NOT NULL,
        active_tab TEXT
    );

    CREATE TABLE tabs (
        id           TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        kind         TEXT NOT NULL,
        url          TEXT,
        home_url     TEXT,
        title        TEXT NOT NULL,
        grp          TEXT,
        muted        INTEGER NOT NULL DEFAULT 0,
        position     INTEGER NOT NULL
    );
    CREATE INDEX tabs_by_workspace ON tabs(workspace_id, position);

    CREATE TABLE history (
        id         INTEGER PRIMARY KEY,
        url        TEXT NOT NULL,
        title      TEXT NOT NULL,
        visited_at INTEGER NOT NULL
    );
    CREATE INDEX history_by_time ON history(visited_at DESC);
    CREATE INDEX history_by_url ON history(url);

    CREATE TABLE bookmarks (
        id        INTEGER PRIMARY KEY,
        parent_id INTEGER REFERENCES bookmarks(id) ON DELETE CASCADE,
        is_folder INTEGER NOT NULL,
        title     TEXT NOT NULL,
        url       TEXT,
        position  INTEGER NOT NULL,
        added_at  INTEGER NOT NULL
    );
    CREATE INDEX bookmarks_by_parent ON bookmarks(parent_id, position);
    CREATE INDEX bookmarks_by_url ON bookmarks(url);

    CREATE TABLE downloads (
        id          INTEGER PRIMARY KEY,
        url         TEXT NOT NULL,
        path        TEXT NOT NULL,
        state       TEXT NOT NULL,
        total_bytes INTEGER,
        received    INTEGER NOT NULL DEFAULT 0,
        started_at  INTEGER NOT NULL,
        finished_at INTEGER
    );

    CREATE TABLE permissions (
        origin   TEXT NOT NULL,
        kind     TEXT NOT NULL,
        decision TEXT NOT NULL,
        PRIMARY KEY (origin, kind)
    );
    "#,
];

pub const LATEST: i64 = MIGRATIONS.len() as i64;

pub fn run(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > LATEST {
        return Err(StorageError::TooNew {
            found: current,
            supported: LATEST,
        });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
        tracing::info!(version = i + 1, "applied database migration");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_newer_schema() {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", LATEST + 1).unwrap();
        assert!(matches!(run(&mut c), Err(StorageError::TooNew { .. })));
    }

    #[test]
    fn running_twice_is_a_no_op() {
        let mut c = Connection::open_in_memory().unwrap();
        run(&mut c).unwrap();
        run(&mut c).unwrap();
    }
}
