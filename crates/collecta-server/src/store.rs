//! sqlite-backed persistence for forms and submissions.
//!
//! Records are stored as their canonical json plus a few indexed columns.
//! Pass `:memory:` as the path for an ephemeral database (tests); anything else
//! is a file created on first open.

use collecta_core::form::Form;
use collecta_core::submission::{AttachmentRef, Submission};
use jiff::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

/// Handle to the persistent store. Cheap to clone (shares the pool).
#[derive(Clone)]
pub struct Store {
    pool: SqlitePool,
}

/// A stored attachment. `storage_path` is server-generated; no part of it comes
/// from the client (see [`crate::openrosa`]).
#[derive(Debug, Clone)]
pub struct AttachmentRow {
    pub id: Uuid,
    pub submission_id: Uuid,
    pub field_name: String,
    /// Client-supplied name, kept as metadata only.
    pub filename: String,
    pub content_type: String,
    pub size_bytes: u64,
    pub storage_path: String,
}

/// An attachment together with the form its submission belongs to, so a read
/// can be authorized against that form without a second lookup.
pub struct StoredAttachment {
    pub attachment: AttachmentRow,
    pub form_id: Uuid,
}

/// One account's read grant on a form.
#[derive(Debug, Clone)]
pub struct FormGrant {
    pub user_id: Uuid,
    pub email: String,
    pub granted_at: String,
}

/// A submission already filed under a `meta/instanceID`.
pub struct StoredInstance {
    pub submission: Submission,
    /// Hash of the instance xml that created it, for detecting a collision
    /// rather than a genuine resubmission.
    pub instance_hash: String,
}

/// Result of claiming a `meta/instanceID` for a form.
pub enum InstanceInsert {
    /// The instance was new; this is its submission id.
    Created(Uuid),
    /// That instance id was already taken, by this submission. Boxed to keep
    /// the enum small on the common path.
    Existing(Box<StoredInstance>),
}

/// Who a form belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormOwner {
    /// Written before creators were recorded, so there is nobody to match a
    /// caller against.
    Legacy,
    User(Uuid),
}

/// Who is writing a form.
///
/// `id` becomes the form's `creator_id` on insert. On an overwrite the write is
/// refused unless `id` matches the stored creator or `overwrite_any` is set.
#[derive(Debug, Clone, Copy)]
pub struct FormWriter {
    pub id: Option<Uuid>,
    pub overwrite_any: bool,
}

impl FormWriter {
    /// A writer with no user identity and no ownership restriction, for
    /// fixtures and CLI seeding. Forms it writes are [`FormOwner::Legacy`].
    pub fn system() -> Self {
        Self {
            id: None,
            overwrite_any: true,
        }
    }
}

/// Where a form's submissions are published: the ptolemy dataset created for it
/// and the branch its features are committed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishTarget {
    pub dataset_id: Uuid,
    pub branch_id: Uuid,
    pub schema_version: Option<u32>,
}

pub struct UnpublishedSubmission {
    pub submission: Submission,
    pub was_refused: bool,
}

/// A stored user. Internal to the server: carries the password hash and is
/// never serialized into responses.
#[derive(Debug, Clone)]
pub struct UserRecord {
    pub id: Uuid,
    pub email: String,
    pub password_hash: String,
    pub role: String,
}

impl Store {
    /// Open (creating if needed) the database at `db_path`.
    pub async fn connect(db_path: &str) -> Result<Self, sqlx::Error> {
        let in_memory = db_path == ":memory:";
        let options = if in_memory {
            SqliteConnectOptions::new().in_memory(true)
        } else {
            SqliteConnectOptions::new()
                .filename(db_path)
                .create_if_missing(true)
        };
        // one connection for in-memory so schema and data outlive a single query.
        let max_connections = if in_memory { 1 } else { 5 };
        let pool = SqlitePoolOptions::new()
            .max_connections(max_connections)
            .connect_with(options)
            .await?;
        let store = Self { pool };
        store.init_schema().await?;
        Ok(store)
    }

    async fn init_schema(&self) -> Result<(), sqlx::Error> {
        for ddl in [
            "CREATE TABLE IF NOT EXISTS forms (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                version INTEGER NOT NULL,
                data TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT '',
                creator_id TEXT
            )",
            "CREATE TABLE IF NOT EXISTS form_versions (
                form_id TEXT NOT NULL,
                version INTEGER NOT NULL,
                data TEXT NOT NULL,
                PRIMARY KEY (form_id, version)
            )",
            "CREATE TABLE IF NOT EXISTS submissions (
                id TEXT PRIMARY KEY,
                form_id TEXT NOT NULL,
                data TEXT NOT NULL
            )",
            // upgraded databases still carry this table
            "DROP TABLE IF EXISTS sync_queue",
            "CREATE TABLE IF NOT EXISTS users (
                id TEXT PRIMARY KEY,
                email TEXT NOT NULL UNIQUE,
                password_hash TEXT NOT NULL,
                role TEXT NOT NULL,
                created_at TEXT NOT NULL
            )",
            "CREATE TABLE IF NOT EXISTS attachments (
                id TEXT PRIMARY KEY,
                submission_id TEXT NOT NULL,
                field_name TEXT NOT NULL,
                filename TEXT NOT NULL,
                content_type TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                storage_path TEXT NOT NULL,
                created_at TEXT NOT NULL
            )",
            "CREATE INDEX IF NOT EXISTS attachments_submission
                ON attachments (submission_id)",
            "CREATE TABLE IF NOT EXISTS form_grants (
                form_id TEXT NOT NULL,
                user_id TEXT NOT NULL,
                granted_at TEXT NOT NULL,
                PRIMARY KEY (form_id, user_id)
            )",
            "CREATE TABLE IF NOT EXISTS published_submissions (
                submission_id TEXT PRIMARY KEY,
                form_id TEXT NOT NULL,
                published_at TEXT NOT NULL
            )",
            "CREATE INDEX IF NOT EXISTS published_submissions_form
                ON published_submissions (form_id)",
            "CREATE TABLE IF NOT EXISTS refused_submissions (
                submission_id TEXT PRIMARY KEY,
                form_id TEXT NOT NULL,
                refused_at TEXT NOT NULL
            )",
        ] {
            sqlx::query(ddl).execute(&self.pool).await?;
        }
        self.migrate_forms_updated_at().await?;
        self.migrate_forms_creator_id().await?;
        self.migrate_forms_deleted_at().await?;
        self.migrate_forms_publish_target().await?;
        self.migrate_submissions_instance_id().await?;
        sqlx::query(
            "INSERT OR IGNORE INTO form_versions (form_id, version, data)
             SELECT id, version, data FROM forms WHERE deleted_at IS NULL",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    // sqlite has no `ADD COLUMN IF NOT EXISTS`: run it and swallow only the
    // duplicate-column error, so a fresh and an upgraded database converge.
    async fn add_column(&self, ddl: &'static str) -> Result<(), sqlx::Error> {
        match sqlx::query(ddl).execute(&self.pool).await {
            Ok(_) => Ok(()),
            Err(e) => {
                let duplicate = e
                    .as_database_error()
                    .is_some_and(|db| db.message().contains("duplicate column name"));
                if duplicate { Ok(()) } else { Err(e) }
            }
        }
    }

    // databases created before the sync protocol lack forms.updated_at:
    // add it and backfill so existing forms are visible to a fresh cursor.
    async fn migrate_forms_updated_at(&self) -> Result<(), sqlx::Error> {
        self.add_column("ALTER TABLE forms ADD COLUMN updated_at TEXT NOT NULL DEFAULT ''")
            .await?;
        sqlx::query("UPDATE forms SET updated_at = ? WHERE updated_at = ''")
            .bind(timestamp_now())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // forms written before ownership existed keep a null creator_id. They are
    // not backfilled to anyone: an unowned form is admin-only, which is the
    // closed reading, and guessing an owner would hand someone else's data out.
    async fn migrate_forms_creator_id(&self) -> Result<(), sqlx::Error> {
        self.add_column("ALTER TABLE forms ADD COLUMN creator_id TEXT")
            .await
    }

    // a deleted form keeps its row as the tombstone the forms pull hands to
    // clients: hard-deleting it would leave a client that already pulled the
    // form with no way to learn it is gone.
    async fn migrate_forms_deleted_at(&self) -> Result<(), sqlx::Error> {
        self.add_column("ALTER TABLE forms ADD COLUMN deleted_at TEXT")
            .await
    }

    // the ptolemy dataset and branch a form publishes into, written on its first
    // publish. Both are null until then.
    async fn migrate_forms_publish_target(&self) -> Result<(), sqlx::Error> {
        self.add_column("ALTER TABLE forms ADD COLUMN ptolemy_dataset_id TEXT")
            .await?;
        self.add_column("ALTER TABLE forms ADD COLUMN ptolemy_branch_id TEXT")
            .await?;
        self.add_column("ALTER TABLE forms ADD COLUMN ptolemy_schema_version INTEGER")
            .await
    }

    // openrosa submissions carry a client-generated meta/instanceID used as the
    // idempotency key. The index is partial so rows from the json api, which
    // have no instance id, are not forced into a single '' collision.
    async fn migrate_submissions_instance_id(&self) -> Result<(), sqlx::Error> {
        self.add_column("ALTER TABLE submissions ADD COLUMN instance_id TEXT NOT NULL DEFAULT ''")
            .await?;
        self.add_column(
            "ALTER TABLE submissions ADD COLUMN instance_hash TEXT NOT NULL DEFAULT ''",
        )
        .await?;
        sqlx::query(
            "CREATE UNIQUE INDEX IF NOT EXISTS submissions_form_instance
             ON submissions (form_id, instance_id) WHERE instance_id != ''",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Insert a form, or overwrite one the writer is allowed to replace.
    /// Returns false when the id is already taken by someone else's form.
    ///
    /// Posting a form whose id exists is an update, so the ownership test is
    /// part of the upsert rather than a separate read: a form created between a
    /// check and a write cannot be overwritten. `creator_id` is set on insert
    /// and never reassigned, so an admin editing a form does not take it over.
    ///
    /// Writing an id that was deleted clears the tombstone, so a form can be
    /// recreated under its old id instead of the id staying dead forever. The
    /// ownership test still applies, so only its creator or an admin can.
    pub async fn insert_form(&self, form: &Form, writer: FormWriter) -> Result<bool, sqlx::Error> {
        let writer_id = writer.id.map(|id| id.to_string());
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "INSERT INTO forms (id, title, version, data, updated_at, creator_id)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
                 title = excluded.title,
                 version = excluded.version,
                 data = excluded.data,
                 updated_at = excluded.updated_at,
                 deleted_at = NULL,
                 ptolemy_schema_version = NULL
             WHERE ? OR forms.creator_id = ?",
        )
        .bind(form.id.to_string())
        .bind(&form.title)
        .bind(form.version as i64)
        .bind(encode_json(form))
        .bind(timestamp_now())
        .bind(&writer_id)
        .bind(writer.overwrite_any)
        .bind(&writer_id)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() == 0 {
            return Ok(false);
        }
        sqlx::query(
            "INSERT OR REPLACE INTO form_versions (form_id, version, data) VALUES (?, ?, ?)",
        )
        .bind(form.id.to_string())
        .bind(form.version as i64)
        .bind(encode_json(form))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    pub async fn get_form_at_version(
        &self,
        id: Uuid,
        version: u32,
    ) -> Result<Option<Form>, sqlx::Error> {
        // databases from before form_versions have only the current version of each form.
        let row = sqlx::query(
            "SELECT COALESCE(form_versions.data, forms.data) AS data FROM forms
             LEFT JOIN form_versions
                 ON form_versions.form_id = forms.id AND form_versions.version = ?
             WHERE forms.id = ? AND forms.deleted_at IS NULL",
        )
        .bind(version as i64)
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(row_json))
    }

    /// The owner of a form, or `None` when there is no such form or it was
    /// deleted. Every route that names a form goes through this, so a tombstone
    /// reads as a missing form everywhere.
    pub async fn form_owner(&self, form_id: Uuid) -> Result<Option<FormOwner>, sqlx::Error> {
        let row = sqlx::query("SELECT creator_id FROM forms WHERE id = ? AND deleted_at IS NULL")
            .bind(form_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|row| {
            let creator: Option<String> = row.get("creator_id");
            match creator.and_then(|id| id.parse().ok()) {
                Some(id) => FormOwner::User(id),
                None => FormOwner::Legacy,
            }
        }))
    }

    pub async fn list_forms(&self) -> Result<Vec<Form>, sqlx::Error> {
        let rows = sqlx::query("SELECT data FROM forms WHERE deleted_at IS NULL ORDER BY rowid")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(row_json).collect())
    }

    pub async fn get_form(&self, id: Uuid) -> Result<Option<Form>, sqlx::Error> {
        let row = sqlx::query("SELECT data FROM forms WHERE id = ? AND deleted_at IS NULL")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.as_ref().map(row_json))
    }

    /// Forms changed after `since`, oldest first: the definitions still live,
    /// the ids of the ones deleted, and the cursor for the next pull. An empty
    /// `since` returns everything.
    ///
    /// Deletes ride the same cursor as edits because a tombstone is the form's
    /// own row with `deleted_at` set, so a client that pulls in order cannot
    /// receive a form after the delete that removed it.
    ///
    /// The cursor is `<rfc3339>@<rowid>` and compares as a pair: on the
    /// timestamp alone, a form written in the same microsecond as the one the
    /// cursor points at would be skipped forever. A bare timestamp from an
    /// older client reads as rowid 0, which re-delivers that microsecond
    /// instead of skipping it.
    pub async fn list_forms_since(
        &self,
        since: &str,
    ) -> Result<(Vec<Form>, Vec<Uuid>, Option<String>), sqlx::Error> {
        let (updated_at, rowid) = parse_cursor(since);
        let rows = sqlx::query(
            "SELECT id, data, deleted_at, updated_at, rowid FROM forms
             WHERE updated_at > ? OR (updated_at = ? AND rowid > ?)
             ORDER BY updated_at, rowid",
        )
        .bind(updated_at)
        .bind(updated_at)
        .bind(rowid)
        .fetch_all(&self.pool)
        .await?;
        let cursor = rows.last().map(format_cursor);

        let mut forms = Vec::new();
        let mut deleted = Vec::new();
        for row in &rows {
            if row.get::<Option<String>, _>("deleted_at").is_some() {
                deleted.push(row_uuid(row, "id"));
            } else {
                forms.push(row_json(row));
            }
        }
        Ok((forms, deleted, cursor))
    }

    /// Tombstone a form and remove the data collected under it, returning the
    /// ids of the deleted submissions so their attachment files can go too.
    ///
    /// The form row survives as the tombstone. Everything below it is a hard
    /// delete, since submissions only ever travel client to server and nothing
    /// pulls them back.
    pub async fn delete_form(&self, form_id: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
        let form_id = form_id.to_string();
        let mut tx = self.pool.begin().await?;

        let rows = sqlx::query("SELECT id FROM submissions WHERE form_id = ?")
            .bind(&form_id)
            .fetch_all(&mut *tx)
            .await?;
        let submissions: Vec<Uuid> = rows.iter().map(|row| row_uuid(row, "id")).collect();

        for statement in [
            "DELETE FROM attachments WHERE submission_id IN
                (SELECT id FROM submissions WHERE form_id = ?)",
            "DELETE FROM submissions WHERE form_id = ?",
            "DELETE FROM form_grants WHERE form_id = ?",
            "DELETE FROM form_versions WHERE form_id = ?",
            "DELETE FROM published_submissions WHERE form_id = ?",
            "DELETE FROM refused_submissions WHERE form_id = ?",
        ] {
            sqlx::query(statement)
                .bind(&form_id)
                .execute(&mut *tx)
                .await?;
        }

        // the bumped updated_at is what carries the tombstone to a pulling
        // client, so it has to move even though nothing in the form changed.
        sqlx::query("UPDATE forms SET deleted_at = ?, updated_at = ? WHERE id = ?")
            .bind(timestamp_now())
            .bind(timestamp_now())
            .bind(&form_id)
            .execute(&mut *tx)
            .await?;

        tx.commit().await?;
        Ok(submissions)
    }

    /// Delete one submission of a form. Returns false when that form holds no
    /// such submission, which is also what a mismatched pair gives.
    pub async fn delete_submission(
        &self,
        form_id: Uuid,
        submission_id: Uuid,
    ) -> Result<bool, sqlx::Error> {
        let submission_id = submission_id.to_string();
        let mut tx = self.pool.begin().await?;
        // the form is part of the match, so holding one form cannot be used to
        // delete a submission filed under another.
        let deleted = sqlx::query("DELETE FROM submissions WHERE id = ? AND form_id = ?")
            .bind(&submission_id)
            .bind(form_id.to_string())
            .execute(&mut *tx)
            .await?
            .rows_affected()
            > 0;
        if !deleted {
            return Ok(false);
        }
        for statement in [
            "DELETE FROM attachments WHERE submission_id = ?",
            "DELETE FROM published_submissions WHERE submission_id = ?",
            "DELETE FROM refused_submissions WHERE submission_id = ?",
        ] {
            sqlx::query(statement)
                .bind(&submission_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Give an account read access to one form. Re-granting is a no-op.
    pub async fn grant_form(&self, form_id: Uuid, user_id: Uuid) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR REPLACE INTO form_grants (form_id, user_id, granted_at) VALUES (?, ?, ?)",
        )
        .bind(form_id.to_string())
        .bind(user_id.to_string())
        .bind(timestamp_now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Withdraw a grant, reporting whether there was one.
    pub async fn revoke_form(&self, form_id: Uuid, user_id: Uuid) -> Result<bool, sqlx::Error> {
        let result = sqlx::query("DELETE FROM form_grants WHERE form_id = ? AND user_id = ?")
            .bind(form_id.to_string())
            .bind(user_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Whether `user_id` holds a grant on `form_id`.
    pub async fn has_grant(&self, form_id: Uuid, user_id: Uuid) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT 1 FROM form_grants WHERE form_id = ? AND user_id = ?")
            .bind(form_id.to_string())
            .bind(user_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    /// Grants on a form, oldest first, with the account each one names.
    pub async fn list_grants(&self, form_id: Uuid) -> Result<Vec<FormGrant>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT g.user_id, u.email, g.granted_at
             FROM form_grants g JOIN users u ON u.id = g.user_id
             WHERE g.form_id = ? ORDER BY g.granted_at, g.rowid",
        )
        .bind(form_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| FormGrant {
                user_id: row_uuid(row, "user_id"),
                email: row.get("email"),
                granted_at: row.get("granted_at"),
            })
            .collect())
    }

    pub async fn user_exists(&self, user_id: Uuid) -> Result<bool, sqlx::Error> {
        let row = sqlx::query("SELECT 1 FROM users WHERE id = ?")
            .bind(user_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    /// Persist a submission. Returns false when that id is already taken.
    ///
    /// A plain insert rather than a replace, and the constraint decides rather
    /// than a prior read: `id` comes from the client and is unique across every
    /// form, so replacing would let one account overwrite another's submission
    /// and carry its attachments under a form the writer controls.
    pub async fn insert_submission(&self, submission: &Submission) -> Result<bool, sqlx::Error> {
        let insert = sqlx::query("INSERT INTO submissions (id, form_id, data) VALUES (?, ?, ?)")
            .bind(submission.id.to_string())
            .bind(submission.form_id.to_string())
            .bind(encode_json(submission))
            .execute(&self.pool)
            .await;
        match insert {
            Ok(_) => Ok(true),
            Err(e) if is_unique_violation(&e) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Insert a submission only if its id is new; returns whether it was
    /// inserted. Duplicates are left untouched (first write wins), making
    /// sync push idempotent.
    pub async fn insert_submission_if_new(
        &self,
        submission: &Submission,
    ) -> Result<bool, sqlx::Error> {
        let result =
            sqlx::query("INSERT OR IGNORE INTO submissions (id, form_id, data) VALUES (?, ?, ?)")
                .bind(submission.id.to_string())
                .bind(submission.form_id.to_string())
                .bind(encode_json(submission))
                .execute(&self.pool)
                .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Persist an openrosa submission under its `meta/instanceID`, or report the
    /// submission that already claims that id for this form.
    ///
    /// The insert races the unique index rather than checking first, so two
    /// concurrent posts of the same instance cannot both be accepted.
    pub async fn insert_instance(
        &self,
        submission: &Submission,
        instance_id: &str,
        instance_hash: &str,
    ) -> Result<InstanceInsert, sqlx::Error> {
        let insert = sqlx::query(
            "INSERT INTO submissions (id, form_id, data, instance_id, instance_hash)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(submission.id.to_string())
        .bind(submission.form_id.to_string())
        .bind(encode_json(submission))
        .bind(instance_id)
        .bind(instance_hash)
        .execute(&self.pool)
        .await;

        match insert {
            Ok(_) => Ok(InstanceInsert::Created(submission.id)),
            Err(e) if is_unique_violation(&e) => {
                let existing = self
                    .find_instance(submission.form_id, instance_id)
                    .await?
                    .ok_or(e)?;
                Ok(InstanceInsert::Existing(Box::new(existing)))
            }
            Err(e) => Err(e),
        }
    }

    /// The submission holding `instance_id` for `form_id`, if any.
    pub async fn find_instance(
        &self,
        form_id: Uuid,
        instance_id: &str,
    ) -> Result<Option<StoredInstance>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT data, instance_hash FROM submissions
             WHERE form_id = ? AND instance_id = ?",
        )
        .bind(form_id.to_string())
        .bind(instance_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| StoredInstance {
            submission: row_json(&row),
            instance_hash: row.get("instance_hash"),
        }))
    }

    /// Record an attachment and mirror it onto the submission's own list.
    ///
    /// Read-modify-write of the submission json runs in a transaction so two
    /// attachments landing at once cannot drop one another.
    pub async fn add_attachment(&self, attachment: &AttachmentRow) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO attachments
             (id, submission_id, field_name, filename, content_type, size_bytes, storage_path, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(attachment.id.to_string())
        .bind(attachment.submission_id.to_string())
        .bind(&attachment.field_name)
        .bind(&attachment.filename)
        .bind(&attachment.content_type)
        .bind(attachment.size_bytes as i64)
        .bind(&attachment.storage_path)
        .bind(timestamp_now())
        .execute(&mut *tx)
        .await?;

        let row = sqlx::query("SELECT data FROM submissions WHERE id = ?")
            .bind(attachment.submission_id.to_string())
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(row) = row {
            let mut submission: Submission = row_json(&row);
            submission.attachments.push(AttachmentRef {
                id: attachment.id,
                field_name: attachment.field_name.clone(),
                filename: attachment.filename.clone(),
                mime_type: attachment.content_type.clone(),
                size_bytes: attachment.size_bytes,
            });
            sqlx::query("UPDATE submissions SET data = ? WHERE id = ?")
                .bind(encode_json(&submission))
                .bind(attachment.submission_id.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await
    }

    /// File names already attached to a submission, for skipping parts ODK
    /// resends when it splits one submission across several posts.
    pub async fn attached_filenames(
        &self,
        submission_id: Uuid,
    ) -> Result<Vec<String>, sqlx::Error> {
        let rows = sqlx::query("SELECT filename FROM attachments WHERE submission_id = ?")
            .bind(submission_id.to_string())
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(|row| row.get("filename")).collect())
    }

    /// Attachments recorded for a submission, oldest first.
    pub async fn list_attachments(
        &self,
        submission_id: Uuid,
    ) -> Result<Vec<AttachmentRow>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT id, submission_id, field_name, filename, content_type, size_bytes, storage_path
             FROM attachments WHERE submission_id = ? ORDER BY rowid",
        )
        .bind(submission_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(attachment_row).collect())
    }

    /// One attachment by id, with the form it hangs off so a reader can be
    /// authorized against that form.
    pub async fn find_attachment(&self, id: Uuid) -> Result<Option<StoredAttachment>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT a.id, a.submission_id, a.field_name, a.filename, a.content_type,
                    a.size_bytes, a.storage_path, s.form_id
             FROM attachments a JOIN submissions s ON s.id = a.submission_id
             WHERE a.id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| StoredAttachment {
            attachment: attachment_row(&row),
            form_id: row_uuid(&row, "form_id"),
        }))
    }

    pub async fn create_user(&self, user: &UserRecord) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, role, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(user.id.to_string())
        .bind(&user.email)
        .bind(&user.password_hash)
        .bind(&user.role)
        .bind(timestamp_now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get_user_by_email(&self, email: &str) -> Result<Option<UserRecord>, sqlx::Error> {
        let row = sqlx::query("SELECT id, email, password_hash, role FROM users WHERE email = ?")
            .bind(email)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|row| {
            let id: String = row.get("id");
            UserRecord {
                id: id.parse().expect("stored user id is a uuid"),
                email: row.get("email"),
                password_hash: row.get("password_hash"),
                role: row.get("role"),
            }
        }))
    }

    pub async fn list_submissions(&self, form_id: Uuid) -> Result<Vec<Submission>, sqlx::Error> {
        let rows = sqlx::query("SELECT data FROM submissions WHERE form_id = ? ORDER BY rowid")
            .bind(form_id.to_string())
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(row_json).collect())
    }

    /// Where this form publishes, or `None` until the dataset has its schema and branch.
    pub async fn publish_target(
        &self,
        form_id: Uuid,
    ) -> Result<Option<PublishTarget>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT ptolemy_dataset_id, ptolemy_branch_id, ptolemy_schema_version FROM forms
             WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(form_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let dataset: Option<String> = row.get("ptolemy_dataset_id");
        let branch: Option<String> = row.get("ptolemy_branch_id");
        Ok(dataset
            .and_then(|id| id.parse().ok())
            .zip(branch.and_then(|id| id.parse().ok()))
            .map(|(dataset_id, branch_id)| PublishTarget {
                dataset_id,
                branch_id,
                schema_version: row.get("ptolemy_schema_version"),
            }))
    }

    pub async fn publish_dataset(&self, form_id: Uuid) -> Result<Option<Uuid>, sqlx::Error> {
        let row = sqlx::query(
            "SELECT ptolemy_dataset_id FROM forms
             WHERE id = ? AND ptolemy_dataset_id IS NOT NULL AND deleted_at IS NULL",
        )
        .bind(form_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|row| row_uuid(&row, "ptolemy_dataset_id")))
    }

    pub async fn set_publish_dataset(
        &self,
        form_id: Uuid,
        dataset_id: Uuid,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE forms SET ptolemy_dataset_id = ? WHERE id = ?")
            .bind(dataset_id.to_string())
            .bind(form_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_publish_target(
        &self,
        form_id: Uuid,
        target: PublishTarget,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE forms SET ptolemy_dataset_id = ?, ptolemy_branch_id = ?,
                 ptolemy_schema_version = ?
             WHERE id = ?",
        )
        .bind(target.dataset_id.to_string())
        .bind(target.branch_id.to_string())
        .bind(target.schema_version)
        .bind(form_id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The form's submissions no publish has recorded yet: the ones Ptolemy
    /// refused, latest refusal first, then the others, oldest first.
    pub async fn unpublished_submissions(
        &self,
        form_id: Uuid,
    ) -> Result<Vec<UnpublishedSubmission>, sqlx::Error> {
        let rows = sqlx::query(
            "SELECT s.data, r.refused_at IS NOT NULL AS was_refused FROM submissions s
             LEFT JOIN published_submissions p ON p.submission_id = s.id
             LEFT JOIN refused_submissions r ON r.submission_id = s.id
             WHERE s.form_id = ? AND p.submission_id IS NULL
             ORDER BY was_refused DESC, r.refused_at DESC, s.rowid",
        )
        .bind(form_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| UnpublishedSubmission {
                submission: row_json(row),
                was_refused: row.get("was_refused"),
            })
            .collect())
    }

    pub async fn record_refused(
        &self,
        form_id: Uuid,
        submission_id: Uuid,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT OR REPLACE INTO refused_submissions
             (submission_id, form_id, refused_at) VALUES (?, ?, ?)",
        )
        .bind(submission_id.to_string())
        .bind(form_id.to_string())
        .bind(timestamp_now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Mark submissions published. Recording one twice is a no-op, so a rerun
    /// after a batch that never landed cannot double-count what did.
    pub async fn record_published(
        &self,
        form_id: Uuid,
        submission_ids: &[Uuid],
    ) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        for submission_id in submission_ids {
            sqlx::query(
                "INSERT OR IGNORE INTO published_submissions
                 (submission_id, form_id, published_at) VALUES (?, ?, ?)",
            )
            .bind(submission_id.to_string())
            .bind(form_id.to_string())
            .bind(timestamp_now())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    /// How many of the form's submissions have ever been published.
    pub async fn published_count(&self, form_id: Uuid) -> Result<usize, sqlx::Error> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM published_submissions WHERE form_id = ?")
            .bind(form_id.to_string())
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get::<i64, _>("n") as usize)
    }

    pub async fn submission_count(&self) -> Result<usize, sqlx::Error> {
        let row = sqlx::query("SELECT COUNT(*) AS n FROM submissions")
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get::<i64, _>("n") as usize)
    }
}

// fixed-width rfc3339 (microseconds, utc) so lexicographic order matches
// chronological order for the forms cursor.
fn timestamp_now() -> String {
    format!("{:.6}", Timestamp::now())
}

// anything without a parsable `@<rowid>` suffix is a bare timestamp.
fn parse_cursor(since: &str) -> (&str, i64) {
    since
        .rsplit_once('@')
        .and_then(|(updated_at, rowid)| rowid.parse().ok().map(|rowid| (updated_at, rowid)))
        .unwrap_or((since, 0))
}

fn format_cursor(row: &sqlx::sqlite::SqliteRow) -> String {
    let updated_at: String = row.get("updated_at");
    let rowid: i64 = row.get("rowid");
    format!("{updated_at}@{rowid}")
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .is_some_and(|db| db.is_unique_violation())
}

fn encode_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("model serializes to json")
}

fn row_json<T: DeserializeOwned>(row: &sqlx::sqlite::SqliteRow) -> T {
    let data: String = row.get("data");
    serde_json::from_str(&data).expect("stored json is valid")
}

fn row_uuid(row: &sqlx::sqlite::SqliteRow, column: &str) -> Uuid {
    let value: String = row.get(column);
    value.parse().expect("stored id is a uuid")
}

fn attachment_row(row: &sqlx::sqlite::SqliteRow) -> AttachmentRow {
    AttachmentRow {
        id: row_uuid(row, "id"),
        submission_id: row_uuid(row, "submission_id"),
        field_name: row.get("field_name"),
        filename: row.get("filename"),
        content_type: row.get("content_type"),
        size_bytes: row.get::<i64, _>("size_bytes") as u64,
        storage_path: row.get("storage_path"),
    }
}
