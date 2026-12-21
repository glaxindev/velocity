use crate::{Result, Store, now_ms};
use rusqlite::params;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    /// Milliseconds since the Unix epoch.
    pub visited_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct HistoryQuery {
    /// Words that must all appear in the title or URL.
    pub text: Option<String>,
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub limit: usize,
}

/// URLs never recorded in history.
fn is_recordable(url: &str) -> bool {
    !(url.starts_with("about:") || url.starts_with("velocity:") || url.starts_with("data:"))
}

impl Store {
    /// Record a visit. A reload of the same URL within a minute updates the
    /// title of the existing entry instead of adding one.
    pub fn record_visit(&self, url: &str, title: &str) -> Result<Option<i64>> {
        if !is_recordable(url) {
            return Ok(None);
        }
        let now = now_ms();
        let updated = self.conn.execute(
            "UPDATE history SET title = ?2 WHERE id = (
                SELECT id FROM history WHERE url = ?1 AND visited_at > ?3 ORDER BY visited_at DESC LIMIT 1)",
            params![url, title, now - 60_000],
        )?;
        if updated > 0 {
            return Ok(None);
        }
        self.conn.execute(
            "INSERT INTO history(url, title, visited_at) VALUES(?1, ?2, ?3)",
            params![url, title, now],
        )?;
        Ok(Some(self.conn.last_insert_rowid()))
    }

    /// Update the title of the latest visit to `url` (titles arrive after the URL).
    pub fn update_history_title(&self, url: &str, title: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE history SET title = ?2 WHERE id = (
                SELECT id FROM history WHERE url = ?1 ORDER BY visited_at DESC LIMIT 1)",
            params![url, title],
        )?;
        Ok(())
    }

    pub fn query_history(&self, q: &HistoryQuery) -> Result<Vec<HistoryEntry>> {
        let mut sql = String::from("SELECT id, url, title, visited_at FROM history WHERE 1=1");
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(text) = q.text.as_deref() {
            for word in text.split_whitespace() {
                let like = format!(
                    "%{}%",
                    word.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                );
                sql.push_str(" AND (title LIKE ? ESCAPE '\\' OR url LIKE ? ESCAPE '\\')");
                args.push(like.clone().into());
                args.push(like.into());
            }
        }
        if let Some(s) = q.since_ms {
            sql.push_str(" AND visited_at >= ?");
            args.push(s.into());
        }
        if let Some(u) = q.until_ms {
            sql.push_str(" AND visited_at < ?");
            args.push(u.into());
        }
        sql.push_str(" ORDER BY visited_at DESC LIMIT ?");
        args.push((if q.limit == 0 { 200 } else { q.limit } as i64).into());

        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                url: r.get(1)?,
                title: r.get(2)?,
                visited_at: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Most visited URLs (for the New Tab page), most visits first.
    pub fn top_sites(&self, limit: usize) -> Result<Vec<(String, String, i64)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT url, (SELECT title FROM history h2 WHERE h2.url = h.url ORDER BY visited_at DESC LIMIT 1), COUNT(*) AS n
             FROM history h GROUP BY url ORDER BY n DESC, MAX(visited_at) DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn delete_history_entry(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM history WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn delete_history_range(&self, since_ms: i64, until_ms: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM history WHERE visited_at >= ?1 AND visited_at < ?2",
            params![since_ms, until_ms],
        )?)
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    /// Apply the retention setting: drop visits older than `days`.
    pub fn prune_history(&self, days: u32) -> Result<usize> {
        if days == 0 {
            return Ok(0);
        }
        let cutoff = now_ms() - i64::from(days) * 86_400_000;
        Ok(self
            .conn
            .execute("DELETE FROM history WHERE visited_at < ?1", params![cutoff])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_searches_visits() {
        let s = Store::open_in_memory().unwrap();
        s.record_visit("https://servo.org/", "Servo").unwrap();
        s.record_visit("https://github.com/servo/servo", "GitHub - servo")
            .unwrap();
        s.record_visit("https://en.wikipedia.org/wiki/Rust", "Rust - Wikipedia")
            .unwrap();
        let q = |t: &str| {
            s.query_history(&HistoryQuery {
                text: Some(t.into()),
                ..Default::default()
            })
            .unwrap()
        };
        assert_eq!(q("servo").len(), 2);
        assert_eq!(q("github servo").len(), 1);
        assert_eq!(q("100%").len(), 0, "LIKE wildcards are escaped");
    }

    #[test]
    fn internal_pages_are_not_recorded() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.record_visit("about:blank", "").unwrap(), None);
        assert_eq!(s.record_visit("velocity://newtab", "").unwrap(), None);
        assert!(
            s.query_history(&HistoryQuery::default())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn quick_reloads_do_not_duplicate() {
        let s = Store::open_in_memory().unwrap();
        s.record_visit("https://a.com/", "A").unwrap();
        s.record_visit("https://a.com/", "A again").unwrap();
        let all = s.query_history(&HistoryQuery::default()).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].title, "A again");
    }

    #[test]
    fn delete_and_clear() {
        let s = Store::open_in_memory().unwrap();
        let id = s.record_visit("https://a.com/", "A").unwrap().unwrap();
        s.record_visit("https://b.com/", "B").unwrap();
        s.delete_history_entry(id).unwrap();
        assert_eq!(s.query_history(&HistoryQuery::default()).unwrap().len(), 1);
        s.clear_history().unwrap();
        assert!(
            s.query_history(&HistoryQuery::default())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn top_sites_rank_by_visits() {
        let s = Store::open_in_memory().unwrap();
        for (u, n) in [("https://a.com/", 1), ("https://b.com/", 3)] {
            for _ in 0..n {
                s.conn
                    .execute(
                        "INSERT INTO history(url,title,visited_at) VALUES(?1,'t',?2)",
                        params![u, now_ms()],
                    )
                    .unwrap();
            }
        }
        let top = s.top_sites(5).unwrap();
        assert_eq!(top[0].0, "https://b.com/");
        assert_eq!(top[0].2, 3);
    }
}
