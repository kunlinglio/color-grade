use std::fs;
use std::path::Path;

use anyhow::Context;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use uuid::Uuid;

use super::SessionSnapshot;

const PROJECT_STORE_VERSION: i32 = 0;
const SESSION_PAYLOAD_VERSION: i32 = 0;

pub(super) struct ProjectStore {
    conn: Connection,
}

impl ProjectStore {
    pub(super) fn open_or_create(
        project_root: &Path,
        default_name: &str,
    ) -> anyhow::Result<(ProjectSummary, Self)> {
        let db_dir = project_root.join(".color-grade").join("db");
        fs::create_dir_all(&db_dir)
            .with_context(|| format!("Failed to create db dir {}", db_dir.display()))?;
        let db_path = db_dir.join("project.db");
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
        Self::init_schema(&conn)?;
        Self::load_or_init_info(&conn, default_name).context("project init or load failed")?;
        let summary = load_summary(&conn).context("failed to load summary")?;
        Ok((summary, Self { conn }))
    }

    pub(super) fn save_session(
        &mut self,
        rel_path: &Path,
        session: &SessionSnapshot,
    ) -> anyhow::Result<()> {
        assert!(rel_path.is_relative());
        let now = chrono::Utc::now().timestamp_millis();
        let tranx = self.conn.transaction()?;
        tranx.execute(
            "
            INSERT INTO sessions (rel_path, payload, payload_version, updated_at)
            VALUES (?1, ?2, ?3, ?4)
            ON CONFLICT(rel_path) DO UPDATE SET
                payload         = excluded.payload,
                payload_version = excluded.payload_version,
                updated_at      = excluded.updated_at
            ",
            params![
                rel_path.to_str().context("failed to convert path to str")?,
                serde_json::to_string(session).expect("Serialize should not failed"),
                SESSION_PAYLOAD_VERSION,
                now,
            ],
        )?;
        tranx.commit()?;
        Ok(())
    }

    /// Read a session snapshot from db, if not exists, create a new one.
    pub(super) fn recover_session(&mut self, rel_path: &Path) -> anyhow::Result<SessionSnapshot> {
        assert!(rel_path.is_relative());
        let tranx = self.conn.transaction()?;
        let row = tranx
            .query_row(
                "SELECT payload, payload_version FROM sessions WHERE rel_path = ?1",
                params![rel_path.to_str().context("failed to convert path to str")?],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)?)),
            )
            .optional()?;

        let snapshot = match row {
            None => SessionSnapshot::default(),
            Some((payload, version)) => {
                // TODO: Handle migrate
                assert_eq!(version, SESSION_PAYLOAD_VERSION);
                serde_json::from_str(&payload)?
            }
        };
        tranx.commit()?;
        Ok(snapshot)
    }

    fn init_schema(conn: &Connection) -> anyhow::Result<()> {
        conn.execute_batch(
            // A table with only one record to store the basic information for this project
            "CREATE TABLE IF NOT EXISTS project (
                id             INTEGER PRIMARY KEY CHECK (id = 1),
                uuid           BLOB NOT NULL UNIQUE CHECK (length(uuid) = 16),
                name           TEXT NOT NULL,
                created_at     INTEGER NOT NULL,
                version        INTEGER NOT NULL
                );",
        )
        .context("failed to initialize project manager database schema")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                rel_path        TEXT NOT NULL PRIMARY KEY,
                payload         TEXT NOT NULL CHECK (json_valid(payload)),
                payload_version INTEGER NOT NULL DEFAULT 1,
                updated_at      INTEGER NOT NULL
            ) STRICT;",
        )
        .context("failed to initialize project manager database schema")
    }

    fn load_or_init_info(conn: &Connection, default_name: &str) -> anyhow::Result<()> {
        let now = chrono::Utc::now().timestamp_millis();
        conn.execute(
            "INSERT INTO project (id, uuid, name, created_at, version)
            VALUES (1, ?1, ?2, ?3, ?4)
            ON CONFLICT(id) DO NOTHING",
            params![Uuid::new_v4(), default_name, now, PROJECT_STORE_VERSION,],
        )?;
        Ok(())
    }
}

pub struct ProjectSummary {
    pub name: String,
    pub uuid: Uuid,
    pub created_at: i64,
}
impl ProjectSummary {
    pub fn detect(path: &Path) -> anyhow::Result<Option<ProjectSummary>> {
        let db_dir = path.join(".color-grade").join("db");
        let db_path = db_dir.join("project.db");
        if !fs::exists(&db_path)? {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        load_summary(&conn).map(|sum| Some(sum))
    }
}

fn load_summary(conn: &Connection) -> anyhow::Result<ProjectSummary> {
    let (name, uuid, created_at) = conn
        .query_row(
            "SELECT name, uuid, created_at FROM project WHERE id = 1",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Uuid>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .context("project row missing after init")?;
    Ok(ProjectSummary {
        name,
        uuid,
        created_at,
    })
}
