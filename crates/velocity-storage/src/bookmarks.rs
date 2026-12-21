use crate::{Result, Store, now_ms};
use rusqlite::{OptionalExtension, params};

pub type BookmarkId = i64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub id: BookmarkId,
    pub parent: Option<BookmarkId>,
    pub is_folder: bool,
    pub title: String,
    pub url: Option<String>,
    pub position: i64,
}

/// A bookmark with its children, for export and the bookmarks panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkNode {
    pub bookmark: Bookmark,
    pub children: Vec<BookmarkNode>,
}

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Bookmark> {
    Ok(Bookmark {
        id: r.get(0)?,
        parent: r.get(1)?,
        is_folder: r.get::<_, i64>(2)? != 0,
        title: r.get(3)?,
        url: r.get(4)?,
        position: r.get(5)?,
    })
}

const COLS: &str = "id, parent_id, is_folder, title, url, position";

impl Store {
    fn next_position(&self, parent: Option<BookmarkId>) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(position) + 1, 0) FROM bookmarks WHERE parent_id IS ?1",
            params![parent],
            |r| r.get(0),
        )?)
    }

    pub fn add_bookmark(
        &self,
        parent: Option<BookmarkId>,
        title: &str,
        url: &str,
    ) -> Result<BookmarkId> {
        let pos = self.next_position(parent)?;
        self.conn.execute(
            "INSERT INTO bookmarks(parent_id, is_folder, title, url, position, added_at) VALUES(?1, 0, ?2, ?3, ?4, ?5)",
            params![parent, title, url, pos, now_ms()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn add_bookmark_folder(
        &self,
        parent: Option<BookmarkId>,
        title: &str,
    ) -> Result<BookmarkId> {
        let pos = self.next_position(parent)?;
        self.conn.execute(
            "INSERT INTO bookmarks(parent_id, is_folder, title, url, position, added_at) VALUES(?1, 1, ?2, NULL, ?3, ?4)",
            params![parent, title, pos, now_ms()],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn bookmark_for_url(&self, url: &str) -> Result<Option<Bookmark>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM bookmarks WHERE url = ?1 LIMIT 1"),
                params![url],
                row,
            )
            .optional()?)
    }

    pub fn update_bookmark(&self, id: BookmarkId, title: &str, url: Option<&str>) -> Result<()> {
        self.conn.execute(
            "UPDATE bookmarks SET title = ?2, url = COALESCE(?3, url) WHERE id = ?1",
            params![id, title, url],
        )?;
        Ok(())
    }

    /// Remove a bookmark, or a folder and everything in it.
    pub fn remove_bookmark(&self, id: BookmarkId) -> Result<()> {
        self.conn
            .execute("DELETE FROM bookmarks WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn bookmark_children(&self, parent: Option<BookmarkId>) -> Result<Vec<Bookmark>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {COLS} FROM bookmarks WHERE parent_id IS ?1 ORDER BY position"
        ))?;
        let rows = stmt.query_map(params![parent], row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn bookmark_tree(&self) -> Result<Vec<BookmarkNode>> {
        fn build(
            store: &Store,
            parent: Option<BookmarkId>,
            depth: usize,
        ) -> Result<Vec<BookmarkNode>> {
            if depth > 64 {
                return Ok(Vec::new());
            }
            store
                .bookmark_children(parent)?
                .into_iter()
                .map(|b| {
                    let children = if b.is_folder {
                        build(store, Some(b.id), depth + 1)?
                    } else {
                        Vec::new()
                    };
                    Ok(BookmarkNode {
                        bookmark: b,
                        children,
                    })
                })
                .collect()
        }
        build(self, None, 0)
    }

    pub fn search_bookmarks(&self, text: &str, limit: usize) -> Result<Vec<Bookmark>> {
        let like = format!(
            "%{}%",
            text.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {COLS} FROM bookmarks WHERE is_folder = 0 AND (title LIKE ?1 ESCAPE '\\' OR url LIKE ?1 ESCAPE '\\') LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![like, limit as i64], row)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Move a bookmark into `parent` at `index`, renumbering siblings.
    /// Refuses to move a folder into itself or a descendant.
    pub fn move_bookmark(
        &mut self,
        id: BookmarkId,
        parent: Option<BookmarkId>,
        index: usize,
    ) -> Result<bool> {
        let mut cursor = parent;
        while let Some(p) = cursor {
            if p == id {
                return Ok(false);
            }
            cursor = self.conn.query_row(
                "SELECT parent_id FROM bookmarks WHERE id = ?1",
                params![p],
                |r| r.get(0),
            )?;
        }
        let mut siblings: Vec<BookmarkId> = self
            .bookmark_children(parent)?
            .into_iter()
            .map(|b| b.id)
            .filter(|b| *b != id)
            .collect();
        siblings.insert(index.min(siblings.len()), id);
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE bookmarks SET parent_id = ?2 WHERE id = ?1",
            params![id, parent],
        )?;
        for (i, b) in siblings.iter().enumerate() {
            tx.execute(
                "UPDATE bookmarks SET position = ?2 WHERE id = ?1",
                params![b, i as i64],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Netscape bookmark HTML, the format every browser imports.
    pub fn export_bookmarks_html(&self) -> Result<String> {
        fn esc(s: &str) -> String {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        }
        fn write(nodes: &[BookmarkNode], out: &mut String, depth: usize) {
            let pad = "    ".repeat(depth);
            for n in nodes {
                if n.bookmark.is_folder {
                    out.push_str(&format!(
                        "{pad}<DT><H3>{}</H3>\n{pad}<DL><p>\n",
                        esc(&n.bookmark.title)
                    ));
                    write(&n.children, out, depth + 1);
                    out.push_str(&format!("{pad}</DL><p>\n"));
                } else {
                    let url = n.bookmark.url.as_deref().unwrap_or("");
                    out.push_str(&format!(
                        "{pad}<DT><A HREF=\"{}\">{}</A>\n",
                        esc(url),
                        esc(&n.bookmark.title)
                    ));
                }
            }
        }
        let mut out = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
        );
        write(&self.bookmark_tree()?, &mut out, 1);
        out.push_str("</DL><p>\n");
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_folders_and_lookup() {
        let s = Store::open_in_memory().unwrap();
        let dev = s.add_bookmark_folder(None, "Dev").unwrap();
        let rust = s.add_bookmark_folder(Some(dev), "Rust").unwrap();
        s.add_bookmark(Some(rust), "Servo", "https://servo.org/")
            .unwrap();
        s.add_bookmark(None, "MDN", "https://developer.mozilla.org/")
            .unwrap();
        let tree = s.bookmark_tree().unwrap();
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].children[0].children[0].bookmark.title, "Servo");
        assert!(s.bookmark_for_url("https://servo.org/").unwrap().is_some());
        assert_eq!(s.search_bookmarks("mdn", 10).unwrap().len(), 1);
    }

    #[test]
    fn deleting_a_folder_deletes_contents() {
        let s = Store::open_in_memory().unwrap();
        let f = s.add_bookmark_folder(None, "F").unwrap();
        s.add_bookmark(Some(f), "x", "https://x.com/").unwrap();
        s.remove_bookmark(f).unwrap();
        assert!(s.bookmark_for_url("https://x.com/").unwrap().is_none());
    }

    #[test]
    fn move_reorders_and_refuses_cycles() {
        let mut s = Store::open_in_memory().unwrap();
        let a = s.add_bookmark(None, "a", "https://a.com/").unwrap();
        let b = s.add_bookmark(None, "b", "https://b.com/").unwrap();
        let f = s.add_bookmark_folder(None, "f").unwrap();
        let g = s.add_bookmark_folder(Some(f), "g").unwrap();
        assert!(s.move_bookmark(b, None, 0).unwrap());
        let order: Vec<_> = s
            .bookmark_children(None)
            .unwrap()
            .into_iter()
            .map(|x| x.id)
            .collect();
        assert_eq!(order, [b, a, f]);
        assert!(
            !s.move_bookmark(f, Some(g), 0).unwrap(),
            "folder into its own child"
        );
    }

    #[test]
    fn exports_netscape_html_with_escaping() {
        let s = Store::open_in_memory().unwrap();
        s.add_bookmark(None, "A & B <x>", "https://a.com/?q=\"1\"")
            .unwrap();
        let html = s.export_bookmarks_html().unwrap();
        assert!(html.contains("A &amp; B &lt;x&gt;"));
        assert!(html.contains("HREF=\"https://a.com/?q=&quot;1&quot;\""));
    }
}
