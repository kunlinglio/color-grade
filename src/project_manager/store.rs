use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use rusqlite::{Connection, OpenFlags, params};

pub(super) struct ProjectRecord {
    pub(super) id: i64,
    pub(super) path: PathBuf,
    pub(super) cached_name: String,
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
                    id             INTEGER PRIMARY KEY,
                    path           TEXT NOT NULL UNIQUE,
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
        default_name: &str,
    ) -> anyhow::Result<ProjectRecord> {
        let now = chrono::Utc::now().timestamp_millis();
        let path = path.to_str().context("project path is not valid UTF-8")?;

        let record = self.conn.query_row(
            "INSERT INTO projects (path, name, created_at, last_opened_at, cover_thumb)
            VALUES (?1, ?2, ?3, ?3, NULL)
            ON CONFLICT(path) DO UPDATE SET
                last_opened_at = excluded.last_opened_at
            RETURNING id, path, name, created_at, last_opened_at, cover_thumb",
            params![path, default_name, now],
            |row| {
                Ok(ProjectRecord {
                    id: row.get(0)?,
                    path: PathBuf::from(row.get::<_, String>(1)?),
                    cached_name: row.get(2)?,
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
            "SELECT id, path, name, created_at, last_opened_at, cover_thumb
            FROM projects
            ORDER BY last_opened_at DESC, id DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            Ok(ProjectRecord {
                id: row.get(0)?,
                path: PathBuf::from(row.get::<_, String>(1)?),
                cached_name: row.get(2)?,
                created_at: row.get(3)?,
                opened_at: row.get(4)?,
                cover_thumb: row.get(5)?,
            })
        })?;

        let projects = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(projects)
    }
}
