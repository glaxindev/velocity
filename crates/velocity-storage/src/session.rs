//! The open workspaces and tabs, saved so the next start can restore them.

use crate::{Result, Store};
use rusqlite::params;

#[derive(Clone, Debug, PartialEq)]
pub struct SessionTab {
    pub id: String,
    pub kind: String,
    pub url: Option<String>,
    pub home_url: Option<String>,
    pub title: String,
    pub group: Option<String>,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionWorkspace {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub accent: String,
    pub active_tab: Option<String>,
    pub tabs: Vec<SessionTab>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SessionSnapshot {
    pub workspaces: Vec<SessionWorkspace>,
    pub active_workspace: Option<String>,
}

const ACTIVE_WS_KEY: &str = "session.active_workspace";

impl Store {
    /// Replace the saved session atomically.
    pub fn save_session(&mut self, snap: &SessionSnapshot) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM tabs", [])?;
        tx.execute("DELETE FROM workspaces", [])?;
        for (wi, w) in snap.workspaces.iter().enumerate() {
            tx.execute(
                "INSERT INTO workspaces(id, name, icon, accent, position, active_tab) VALUES(?1,?2,?3,?4,?5,?6)",
                params![w.id, w.name, w.icon, w.accent, wi as i64, w.active_tab],
            )?;
            for (ti, t) in w.tabs.iter().enumerate() {
                tx.execute(
                    "INSERT INTO tabs(id, workspace_id, kind, url, home_url, title, grp, muted, position)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![t.id, w.id, t.kind, t.url, t.home_url, t.title, t.group, t.muted, ti as i64],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO settings(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![ACTIVE_WS_KEY, snap.active_workspace.clone().unwrap_or_default()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn load_session(&self) -> Result<SessionSnapshot> {
        let mut ws_stmt = self.conn.prepare_cached(
            "SELECT id, name, icon, accent, active_tab FROM workspaces ORDER BY position",
        )?;
        let mut workspaces: Vec<SessionWorkspace> = ws_stmt
            .query_map([], |r| {
                Ok(SessionWorkspace {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    icon: r.get(2)?,
                    accent: r.get(3)?,
                    active_tab: r.get(4)?,
                    tabs: Vec::new(),
                })
            })?
            .collect::<std::result::Result<_, _>>()?;
        let mut tab_stmt = self.conn.prepare_cached(
            "SELECT id, kind, url, home_url, title, grp, muted FROM tabs WHERE workspace_id = ?1 ORDER BY position",
        )?;
        for w in &mut workspaces {
            w.tabs = tab_stmt
                .query_map(params![w.id], |r| {
                    Ok(SessionTab {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        url: r.get(2)?,
                        home_url: r.get(3)?,
                        title: r.get(4)?,
                        group: r.get(5)?,
                        muted: r.get(6)?,
                    })
                })?
                .collect::<std::result::Result<_, _>>()?;
        }
        let active_workspace = self.get_setting(ACTIVE_WS_KEY)?.filter(|s| !s.is_empty());
        Ok(SessionSnapshot {
            workspaces,
            active_workspace,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_round_trip_preserves_order() {
        let mut s = Store::open_in_memory().unwrap();
        let tab = |id: &str| SessionTab {
            id: id.into(),
            kind: "regular".into(),
            url: Some(format!("https://{id}.com/")),
            home_url: None,
            title: id.into(),
            group: None,
            muted: false,
        };
        let snap = SessionSnapshot {
            workspaces: vec![
                SessionWorkspace {
                    id: "w1".into(),
                    name: "Personal".into(),
                    icon: Some("✦".into()),
                    accent: "#8B5CF6".into(),
                    active_tab: Some("b".into()),
                    tabs: vec![tab("b"), tab("a")],
                },
                SessionWorkspace {
                    id: "w2".into(),
                    name: "Work".into(),
                    icon: None,
                    accent: "#10B981".into(),
                    active_tab: None,
                    tabs: vec![],
                },
            ],
            active_workspace: Some("w2".into()),
        };
        s.save_session(&snap).unwrap();
        assert_eq!(s.load_session().unwrap(), snap);
        // Saving again replaces rather than appends.
        s.save_session(&snap).unwrap();
        assert_eq!(s.load_session().unwrap().workspaces[0].tabs.len(), 2);
    }
}
