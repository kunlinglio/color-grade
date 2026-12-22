use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use rusqlite::{Connection, OpenFlags, params};
use uuid::Uuid;

use crate::project::ProjectSummary;

pub(super) struct ProjectRecord {
    pub(super) uuid: Uuid,
    pub(super) path: PathBuf,
    pub(super) name: String,
    /// UNIX Timestamp in ms
    pub(super) created_at: i64,
    /// UNIX Timestamp in ms
    pub(super) opened_at: i64,
    pub(super) cover_thumb: Option<Vec<u8>>,
}

/// All methods here run on the Project Manager thread.
pub(super) struct ProjectsStore {
    conn: Connection,
}

impl ProjectsStore {
    pub(super) fn open_or_create(global_root: &Path) -> anyhow::Result<Self> {
        let db_dir = global_root.join("db");
        fs::create_dir_all(&db_dir)
            .with_context(|| format!("Failed to create db dir {}", db_dir.display()))?;
        let db_path = db_dir.join("projects.db");
        let conn = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .with_context(|| {
            format!(
                "Failed to create or open sqlite DB at {}",
                db_path.display()
            )
        })?;
        conn.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;")
            .context("Init pragma should not failed")?;
        let this = Self { conn };
        this.init_schema()?;
        Ok(this)
    }

    fn init_schema(&self) -> anyhow::Result<()> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS projects (
                    uuid           BLOB NOT NULL PRIMARY KEY CHECK (length(uuid) = 16),
                    path           TEXT NOT NULL,
                    name           TEXT NOT NULL,
                    created_at     INTEGER NOT NULL,
                    last_opened_at INTEGER NOT NULL,
                    cover_thumb    BLOB
                );",
            )
            .context("failed to initialize project manager database schema")
    }

    pub(super) fn open_or_create_project(
        &mut self,
        path: &Path,
        summary: &ProjectSummary,
    ) -> anyhow::Result<ProjectRecord> {
        let now = chrono::Utc::now().timestamp_millis();
        let path = path.to_str().context("project path is not valid UTF-8")?;

        let record = self.conn.query_row(
            "INSERT INTO projects (uuid, path, name, created_at, last_opened_at, cover_thumb)
            VALUES (?1, ?2, ?3, ?4, ?5, NULL)
            ON CONFLICT(uuid) DO UPDATE SET
                path           = excluded.path,
                name           = excluded.name,
                last_opened_at = excluded.last_opened_at
            RETURNING uuid, path, name, created_at, last_opened_at, cover_thumb",
            params![summary.uuid, path, summary.name, summary.created_at, now],
            |row| {
                Ok(ProjectRecord {
                    uuid: row.get(0)?,
                    path: PathBuf::from(row.get::<_, String>(1)?),
                    name: row.get(2)?,
                    created_at: row.get(3)?,
                    opened_at: row.get(4)?,
                    cover_thumb: row.get(5)?,
                })
            },
        )?;
        Ok(record)
    }

    pub(super) fn list_projects(&self) -> anyhow::Result<Vec<ProjectRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT uuid, path, name, created_at, last_opened_at, cover_thumb
            FROM projects
            ORDER BY last_opened_at DESC, uuid DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            Ok(ProjectRecord {
                uuid: row.get(0)?,
                path: PathBuf::from(row.get::<_, String>(1)?),
                name: row.get(2)?,
                created_at: row.get(3)?,
                opened_at: row.get(4)?,
                cover_thumb: row.get(5)?,
            })
        })?;

        let projects = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(projects)
    }

    pub(super) fn update_cover(&mut self, on: &Uuid, cover: &[u8]) -> anyhow::Result<()> {
        let changed = self.conn.execute(
            "UPDATE projects
            SET cover_thumb = ?1
            WHERE uuid = ?2",
            params![cover, *on],
        )?;
        if changed != 1 {
            anyhow::bail!("failed to find project row {on}")
        }
        Ok(())
    }

    pub(super) fn remove_project(&mut self, on: &Uuid) -> anyhow::Result<()> {
        let changed = self
            .conn
            .execute("DELETE FROM projects WHERE uuid = ?1", params![*on])?;
        if changed != 1 {
            anyhow::bail!("failed to find project row {on}")
        }
        Ok(())
    }

    pub(super) fn update_basic_info(
        &mut self,
        on: &Uuid,
        name: Option<&str>,
        created_at: Option<i64>,
    ) -> anyhow::Result<()> {
        let tranx = self.conn.transaction()?;
        if let Some(name) = name {
            let changed = tranx.execute(
                "UPDATE projects
                SET name = ?1
                WHERE uuid = ?2",
                params![name, *on],
            )?;
            if changed != 1 {
                anyhow::bail!("failed to find project row {on}")
            }
        }
        if let Some(created_at) = created_at {
            let changed = tranx.execute(
                "UPDATE projects
                SET created_at = ?1
                WHERE uuid = ?2",
                params![created_at, *on],
            )?;
            if changed != 1 {
                anyhow::bail!("failed to find project row {on}")
            }
        }
        tranx.commit()?;
        Ok(())
    }
}
