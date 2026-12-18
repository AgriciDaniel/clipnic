//! Vault-local project organization. A tombstone keeps all foreign keys and chat
//! sessions intact until expiry. Only the live queries exclude those records.
use super::{Ledger, LedgerError, ProjectSlug, params};
use std::path::Path;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub pin: Option<i64>,
    pub archived: bool,
    pub activity: SystemTime,
}

impl Ledger {
    pub fn sidebar_collapsed(&self) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT coalesce((SELECT collapsed FROM sidebar_preferences),0)",
            [],
            |r| r.get(0),
        )
    }
    pub fn set_sidebar_collapsed(&self, collapsed: bool) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sidebar_preferences VALUES (1,?)",
            [collapsed],
        )?;
        Ok(())
    }
    pub fn pin_project(&self, slug: &ProjectSlug, pin: bool) -> rusqlite::Result<()> {
        self.conn.execute("INSERT INTO project_sidebar(slug,pin) VALUES (?,CASE WHEN ? THEN (SELECT coalesce(max(pin),0)+1 FROM project_sidebar) END) ON CONFLICT(slug) DO UPDATE SET pin=excluded.pin",params![slug.as_str(),pin])?;
        Ok(())
    }
    pub fn archive_project(&self, slug: &ProjectSlug, archive: bool) -> rusqlite::Result<()> {
        self.conn.execute("INSERT INTO project_sidebar(slug,archived) VALUES (?,?) ON CONFLICT(slug) DO UPDATE SET archived=excluded.archived",params![slug.as_str(),archive])?;
        Ok(())
    }
    pub fn rename_project(&self, slug: &ProjectSlug, title: &str) -> rusqlite::Result<bool> {
        let title = title.trim().chars().take(120).collect::<String>();
        if title.is_empty() {
            return Ok(false);
        }
        Ok(self.conn.execute(
            "UPDATE projects SET title=?,updated_at=? WHERE slug=?",
            params![title.trim_end(), Self::now_iso(), slug.as_str()],
        )? == 1)
    }

    pub fn move_project(
        &mut self,
        root: &Path,
        slug: &ProjectSlug,
        undo: bool,
    ) -> Result<(), LedgerError> {
        let tx = self.write_transaction()?;
        let now = jiff::Timestamp::now().as_second();
        let stamp = if undo {
            tx.query_row(
                "SELECT trashed FROM project_sidebar WHERE slug=?",
                [slug.as_str()],
                |r| r.get::<_, i64>(0),
            )?
        } else {
            now
        };
        let trash = trash_dir(root, slug, stamp).map_err(vh_core::CoreError::Io)?;
        let live = root.join("Projects/Active").join(slug.as_str());
        let (src, dst) = if undo {
            (&trash, &live)
        } else {
            (&live, &trash)
        };
        if !src.symlink_metadata().is_ok_and(|m| m.is_dir())
            || dst.try_exists().unwrap_or(true)
            || dst.is_symlink()
        {
            return Err(LedgerError::ProjectExists(dst.display().to_string()));
        }
        tx.execute("INSERT INTO project_sidebar(slug,trashed) VALUES (?,?) ON CONFLICT(slug) DO UPDATE SET trashed=excluded.trashed",params![slug.as_str(),(!undo).then_some(stamp)])?;
        std::fs::rename(src, dst).map_err(vh_core::CoreError::Io)?;
        if let Err(e) = tx.commit() {
            std::fs::rename(dst, src).map_err(vh_core::CoreError::Io)?;
            return Err(e.into());
        }
        Ok(())
    }

    pub fn purge_trash(&mut self, root: &Path, now: i64) -> Result<(), LedgerError> {
        let expired = self
            .conn
            .prepare("SELECT slug,trashed FROM project_sidebar WHERE trashed < ?")?
            .query_map([now - 30 * 86400], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (name, stamp) in expired {
            let slug = ProjectSlug::parse(&name)?;
            let tx = self.write_transaction()?;
            if tx.execute(
                "DELETE FROM project_sidebar WHERE slug=? AND trashed=?",
                params![name, stamp],
            )? == 0
            {
                continue;
            }
            for table in [
                "reviews",
                "artifacts",
                "approvals",
                "ledger_events",
                "scene_cards",
                "frame_annotations",
                "scorecards",
                "agent_questions",
                "conversations",
                "render_jobs",
                "critic_verdicts",
            ] {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE project_slug=?"),
                    [&name],
                )?;
            }
            tx.execute("DELETE FROM projects WHERE slug=?", [&name])?;
            let dir = trash_dir(root, &slug, stamp).map_err(vh_core::CoreError::Io)?;
            if let Err(err) = std::fs::remove_dir_all(dir)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                return Err(vh_core::CoreError::Io(err).into());
            }
            tx.commit()?;
        }
        Ok(())
    }
}

fn trash_dir(root: &Path, slug: &ProjectSlug, stamp: i64) -> std::io::Result<std::path::PathBuf> {
    for part in ["Projects", "Projects/Active", "_system", "_system/trash"] {
        if root.join(part).is_symlink() {
            return Err(std::io::Error::other("Unexpected directory link"));
        }
    }
    let dir = root.join("_system/trash");
    std::fs::create_dir_all(&dir)?;
    Ok(dir.join(format!("{slug}-{stamp}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_core::{ClientRequestId, ProjectKind};
    #[test]
    fn sidebar_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("_system/ledger.sqlite3");
        let mut db = Ledger::open(&path).unwrap();
        let slugs = ["first", "second", "third"].map(|name| {
            let slug = ProjectSlug::parse(name).unwrap();
            db.create_project(
                &slug,
                name,
                ProjectKind::Hybrid,
                name,
                &ClientRequestId::generate(),
            )
            .unwrap();
            let dir = root.join("Projects/Active").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("recording"), [0, 1, 255]).unwrap();
            slug
        });
        let [first, second, third] = &slugs;
        assert!(!db.rename_project(first, "  ").unwrap());
        assert!(db.rename_project(first, &"é".repeat(130)).unwrap());
        assert_eq!(db.list_projects().unwrap()[0].title, "é".repeat(120));
        assert!(db.rename_project(first, "  Updated   ").unwrap());
        db.pin_project(second, true).unwrap();
        db.pin_project(first, true).unwrap();
        db.archive_project(first, true).unwrap();
        drop(db);
        let mut db = Ledger::open(&path).unwrap();
        assert_eq!(db.list_projects().unwrap().len(), 2);
        assert_eq!(db.list_projects().unwrap()[0].slug, *second);
        db.archive_project(first, false).unwrap();
        db.conn.execute_batch("INSERT INTO conversations(id,title,project_slug,lead_agent_id,created_at,updated_at) VALUES ('conv-original','chat','first','nova','2026','2026');
 INSERT INTO messages(id,conversation_id,role,body,created_at) VALUES ('msg-original','conv-original','user','body','2026');").unwrap();
        let chats = |db: &Ledger| {
            let rows = db.list_conversations().unwrap();
            let msgs = db.list_messages(&rows[0].id).unwrap();
            serde_json::to_vec(&(rows, msgs)).unwrap()
        };
        let before = chats(&db);
        let original = serde_json::to_vec(&db.list_projects().unwrap()).unwrap();
        db.move_project(root, first, false).unwrap();
        drop(db);
        let mut db = Ledger::open(&path).unwrap();
        assert!(db.list_conversations().unwrap().is_empty());
        assert_eq!(db.list_projects().unwrap().len(), 2);
        assert!(!root.join("Projects/Active/first").exists());
        db.move_project(root, first, true).unwrap();
        assert_eq!(chats(&db), before);
        assert_eq!(
            serde_json::to_vec(&db.list_projects().unwrap()).unwrap(),
            original
        );
        assert_eq!(
            std::fs::read(root.join("Projects/Active/first/recording")).unwrap(),
            [0, 1, 255]
        );
        db.pin_project(second, false).unwrap();
        assert_eq!(db.list_projects().unwrap()[0].title, "Updated");
        db.archive_project(first, true).unwrap();
        db.move_project(root, first, false).unwrap();
        db.move_project(root, first, true).unwrap();
        assert!(db.sidebar_projects().unwrap()[0].1.archived);
        db.move_project(root, first, false).unwrap();
        db.move_project(root, third, false).unwrap();
        let stamp = db
            .conn
            .query_row(
                "SELECT trashed FROM project_sidebar WHERE slug='first'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();
        std::fs::rename(
            trash_dir(root, first, stamp).unwrap(),
            trash_dir(root, first, stamp - 10).unwrap(),
        )
        .unwrap();
        db.conn
            .execute(
                "UPDATE project_sidebar SET trashed=trashed-10 WHERE slug='first'",
                [],
            )
            .unwrap();
        db.purge_trash(root, stamp + 30 * 86400).unwrap();
        assert!(db.get_project(first).is_err());
        assert!(!trash_dir(root, first, stamp - 10).unwrap().exists());
        db.move_project(root, third, true).unwrap();
        assert_eq!(db.list_projects().unwrap().len(), 2);
    }
}
