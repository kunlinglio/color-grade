use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use rayon::ThreadPool;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::media::MediaSubscription;
use crate::project::ProjectRuntimeHandler;
use crate::project::{ProjectRuntime, ProjectRuntimeThread};
use crate::thumbnail::ThumbnailManagerClient;

pub struct ProjectManager {
    /// Project Name -> Project Runtime Handler
    opened: HashMap<String, ProjectRuntimeThread>,
    store: ProjectsStore,
}

impl ProjectManager {
    pub fn new(global_root: &Path) -> anyhow::Result<Self> {
        Ok(ProjectManager {
            opened: HashMap::new(),
            store: ProjectsStore::open_or_create(global_root)
                .context("Failed to open or create ProjectManager db")?,
        })
    }

    /// If you open a project twice, this will return error
    pub fn open_project(
        &mut self,
        path: PathBuf,
        thread_pool: Arc<ThreadPool>,
    ) -> anyhow::Result<(
        ProjectRuntimeHandler,
        MediaSubscription,
        ThumbnailManagerClient,
        String,
    )> {
        if self
            .opened
            .contains_key(&path.to_string_lossy().into_owned())
        {
            anyhow::bail!("Project {} already opened", path.display());
        }
        // record to db
        let default_name = path.file_name().map_or_else(
            || "New Project".to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let record = self.store.open_or_create_project(&path, &default_name)?;

        let (thread, handler, media_sub, thumb_client) =
            ProjectRuntime::new(path.clone(), thread_pool);
        self.opened
            .insert(path.to_string_lossy().into_owned(), thread);
        Ok((handler, media_sub, thumb_client, record.name))
    }

    pub fn close_project(&mut self, path: &Path) {
        let rt = self
            .opened
            .remove(&path.to_string_lossy().into_owned())
            .unwrap();
        rt.quit();
    }
}

struct ProjectRecord {
    id: i64,
    path: PathBuf,
    name: String,
    /// UNIX Timestamp in ms
    created_at: i64,
    /// UNIX Timestamp in ms
    opened_at: i64,
    cover_thumb: Option<Vec<u8>>,
}

/// TODO: Maybe we should inload db operations to a saperate thread rather than
///       blocking the main thread.
struct ProjectsStore {
    conn: Connection,
}

impl ProjectsStore {
    fn open_or_create(global_root: &Path) -> anyhow::Result<Self> {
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

    fn open_or_create_project(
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
                    name: row.get(2)?,
                    created_at: row.get(3)?,
                    opened_at: row.get(4)?,
                    cover_thumb: row.get(5)?,
                })
            },
        )?;
        Ok(record)
    }

    fn list_projects(&self) -> anyhow::Result<Vec<ProjectRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, path, name, created_at, last_opened_at, cover_thumb
            FROM projects
            ORDER BY last_opened_at DESC, id DESC",
        )?;

        let rows = stmt.query_map([], |row| {
            Ok(ProjectRecord {
                id: row.get(0)?,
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

    fn rename_project(&mut self, path: &Path, new_name: &str) -> anyhow::Result<()> {
        let path = path.to_str().context("project path is not valid UTF-8")?;
        let changed = self.conn.execute(
            "UPDATE projects SET name = ?1 WHERE path = ?2",
            params![new_name, path],
        )?;
        anyhow::ensure!(changed == 1, "project not found: {}", path);
        Ok(())
    }
}
