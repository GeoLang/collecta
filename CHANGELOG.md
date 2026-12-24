# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.0] - 2026-12-24

### Fixed
- 2026-12-23: publishing after a form changed updates the Ptolemy dataset's schema. New
  fields are added, removed ones stay, and a type changes when the published values fit
  it. The schema was sent only once, so submissions with a changed type were refused on
  every publish. A type that does not fit is listed under `schema_conflicts` with what
  to do, and the rest still publishes.
- 2026-12-23: a publish splits at most 50 refused batches. 500 submissions Ptolemy refused
  cost about 1000 commits on every publish. `not_tried` in the answer counts the ones left
  for the next publish, which splits them first.

## [0.2.0] - 2026-12-22

### Added
- 2026-12-22: a published point has its height and accuracy in metres, as
  `<field>_altitude` and `<field>_accuracy` for a `geopoint` field and `device_altitude`
  and `device_accuracy` for `device_location`. The dataset's schema has them as floats.

### Fixed
- 2026-12-22: the server refuses to start when `COLLECTA_JWT_SECRET` is only
  whitespace. It started, and refused every token its login route signed.
- 2026-12-21: a line break in a form's `constraint_message` reaches ODK Collect. The XForm
  attribute had it unescaped, which an XML parser turns into a space.
- 2026-12-17: one submission Ptolemy refuses no longer stops a form from publishing. The
  others are published and the answer lists the refused ones with the reason, where every
  publish ended in a 502 that named none. Batches stay under Ptolemy's 2 MB limit.
- 2026-12-17: an answer of another type than its field, such as text for an integer, a
  trace of one point or a shape of two, is refused when it is submitted.
- 2026-12-17: two publishes of a form at once create one dataset, the second waits. It
  got a 502. A first publish that fails after the dataset was created goes on with that
  dataset, where every retry was refused because the name was taken.
- 2026-12-17: `started_at` and `completed_at` of an ODK Collect submission are the times
  on the device. They were the time of the upload, so a form filled offline on Monday and
  sent on Friday said Friday. Collect gets `timeStart` and `timeEnd` from the form, and
  both fields are empty for an instance that has neither.
- 2026-12-17: a submission over the server's 2 MB limit no longer stops `collecta-cli push`
  from sending the ones after it. The server closed the connection while the body was
  still being sent, which counted as a server that is down. It is no longer sent, and
  the push reports its size.
- 2026-12-17: `collecta-cli push` no longer abandons the queue after five pushes with no
  connection or an expired token. Only the server's rejection of an item counts. A queue
  over 2 MB is sent in batches, where every push of it was refused.
  `collecta-cli retry` queues abandoned submissions again.
- 2026-12-17: a submission is checked against the form version it names, on
  `/submission`, `POST /forms/{id}/submissions` and the sync push. The server keeps
  every version from now on. A device with an older version got 201 and lost the
  answer to a renamed question, or got 400 on every retry for a question added since.
  An answer to a question the named version does not have gets 400 instead of being
  dropped.
- 2026-12-17: a required question whose `relevant` the server cannot evaluate, such as
  `${age} >= 18`, may be unanswered. A submission that hid it got 400 on every retry.
- Public docs audited against the code (2026-09-16): the README said `cargo test`
  runs 142, it runs 160. docs/index.html said `SyncQueue` keeps submissions on
  disk; the type holds them in memory and serializes, and `collecta-cli` is what
  writes the file.
- 2026-09-23: `GET /api/v1/sync/status` reports `{"submissions": <count>}`, the
  submissions stored across the instance. It reported pending, synced, failed and
  abandoned counts from a server-side `sync_queue` table where every submission
  stayed pending, since nothing on the server ever advanced a row.
- Docs page brought current (2026-08-14): attachments, tombstones, role
  enforcement and the OpenRosa layer were still listed as missing on
  docs/index.html after all four shipped. The README's ViewTopia row now says
  no integration exists yet, which is the case.

### Added
- Conditional visibility is enforced (2026-09-16): `FormField.relevant` was declared
  and never read. `Condition::evaluate` now answers whether a field is shown, and
  validation skips a hidden field entirely, neither requiring it nor checking its
  constraints. An unanswered question is an empty string, as it is in ODK, so a
  condition on a field the submission omits is false for every operator except
  `NotEquals`. The XLSForm importer reads six `relevant` shapes into a `Condition`
  (`${f} = 'v'`, `${f} != 'v'`, `${f} > n`, `${f} < n`, `${f} != ''`, and
  `selected(${f}, 'v')`) and keeps every raw expression in metadata as before, so an
  expression it cannot model, `>=` and multi-clause ones included, still reaches
  Collect unchanged. The XForm renderer writes `relevant` from the condition for a
  form built through the API, where no raw expression exists. When a field has both,
  the raw expression wins.
- Repeat children are validated (2026-09-16): `validate` walks every instance of a
  `FieldValue::Repeat` against the repeat's children, so a required child, a
  constraint and a `relevant` condition inside a repeat are enforced instead of
  ignored. A child failure names the row it came from, `samples[1].sample_id`, with a
  zero-based index into the instance list the submission carries. A child's condition
  resolves its controlling field in its own instance first and the top-level values
  after, which is how ODK reads a reference inside a repeat. Nested repeats come out
  of the same walk. An instance key no child declares is an unknown field on the same
  path, which it already was at the top level. A repeat never fails a required check,
  with an empty instance list or with no key at all, which is the shape Collect sends
  when the enumerator added no rows. XForms scopes `required` to a question and a
  repeat's count is driven by `repeat_count`, so refusing one would strand a record
  the device had already accepted.
- `collecta-cli pull` (2026-08-31): fetches form definitions from
  `GET /api/v1/sync/forms` into a second JSON file (`./collecta-forms.json`,
  `$COLLECTA_FORMS` or `--forms <path>`), so a device can pick up a form it was
  not shipped with. Each run sends the stored cursor as `since`, replaces the
  definitions the response carries, drops the ones it tombstones and stores the
  new cursor. A pull that the server refuses or that never lands exits non-zero
  and leaves the file alone. `PulledForms` in `collecta-core` holds the forms and
  the cursor and applies a response, the pull side of what
  `SyncQueue::apply_push_response` does for push.
- Publishing to ptolemy (2026-08-25): `POST /api/v1/forms/{id}/publish` commits a
  form's submissions into one ptolemy dataset as versioned features, on demand,
  to the form's creator or an admin. The first publish creates the dataset, its
  attribute schema and its `main` branch and records both ids on the form. Every
  publish after that sends only the submissions no earlier one recorded, in
  batches of 500, marking each batch published the moment ptolemy accepts it, so
  a run that dies half way costs the rest of the batch rather than duplicating
  what already landed. A feature's id is its submission id, its geometry is the
  form's first geometry field falling back to `device_location` (a submission
  with neither is skipped and counted), and its properties are the other field
  values plus `submission_id`, `collector_id`, `completed_at` and attachment
  download URLs. The caller's own bearer token is forwarded, so collecta holds no
  ptolemy credential: a token ptolemy refuses is a 403, an unreachable or failing
  ptolemy is a 502 naming its status, and an unset `COLLECTA_PTOLEMY_URL` is a
  503. The store gained `published_submissions` plus `ptolemy_dataset_id` and
  `ptolemy_branch_id` on `forms`.
- `collecta-cli` (2026-08-23), the first consumer of the `SyncQueue`: `submit`
  enqueues a submission file, `push` drains the queue to
  `POST /api/v1/sync/push` and records the per-item results, `status` lists what
  is queued and when each failed item is due again. The queue is a JSON file
  (`./collecta-queue.json`, `$COLLECTA_QUEUE` or `--queue`) written through a
  temporary file, so a submission taken offline survives the run that took it
  and every run after until the server accepts it. `submit` never touches the
  network.
- `SyncQueue` serializes as a whole, which is what lets a client keep it on
  disk, and `build_push_request` now takes the current time and leaves out
  failed items still inside their backoff. Before, the batch it built ignored
  backoff entirely, so a client draining the queue in a loop would have retried
  a rejected submission as fast as it could send it.
- Platform deployment (2026-08-14): a Dockerfile on the fenestra pattern
  (non-root, /data volume for the sqlite database and attachment blobs,
  /health healthcheck), wired into viewtopia's platform compose behind an
  nginx /collecta/ route. Platform JWTs verify directly, since the claims
  convention already matches tiletopia's. `COLLECTA_JWT_SECRET` now treats an
  empty value as unset and refuses to start, because compose `${VAR:-}`
  interpolation hands an unset variable through as an empty string, which
  would have meant tokens signed with an empty secret.
- Attachment content type policy (2026-08-13): an upload keeps its claimed type
  only when that type is a capture format (jpeg, png, webp, heic, the common
  audio and video containers, pdf). Everything else, markup and scripts
  included, is recorded and served as `application/octet-stream`, so no upload
  can pick the type it comes back under. The bytes are stored whole either way,
  and the narrowing runs again on the way out, so rows written before it are
  covered too.
- Attachment download (2026-08-02): `GET /api/v1/attachments/{id}` serves the
  stored bytes under their recorded content type, to whoever may read the
  submission they hang off. Always `Content-Disposition: attachment` with
  `X-Content-Type-Options: nosniff`, since the type came off a field device.
- Deletes (2026-08-02): `DELETE /api/v1/forms/{id}` and
  `DELETE /api/v1/forms/{id}/submissions/{sid}`, both owner or admin. Deleting a
  form removes its submissions, their queue entries, their attachment rows and
  files, and the grants on it, leaving the form row as a tombstone. Deleting a
  submission is a hard delete.
- Form tombstones in the sync protocol (2026-08-02): `FormsPullResponse` gained
  `deleted`, the ids removed since the cursor. Tombstones are the deleted form's
  own row, so they ride the existing cursor and cannot arrive out of order
  against an edit. The field defaults to empty when absent, so a payload from an
  older server still parses.
- Per-form grants (2026-08-02): a `form_grants` table plus
  `GET`/`POST /api/v1/forms/{id}/grants` and
  `DELETE /api/v1/forms/{id}/grants/{user_id}`, owner or admin only. A grant is
  read-only and covers one form's submissions and their attachments. It does not
  let the grantee delete anything, re-share the form, or see who else holds a
  grant.
- OpenRosa compatibility layer so ODK Collect can use collecta as its server:
  `GET /formList`, `GET /forms/{id}/form.xml`, and `HEAD`/`POST /submission`,
  authenticated with HTTP Basic against the existing users table.
- XForm generation from the stored form model, putting the preserved
  relevant/constraint/calculation expressions into the binds for Collect to
  evaluate, with the XLSForm `${name}` shorthand rewritten to the referenced
  field's path the way pyxform does it (relative within a repeat, absolute
  otherwise) and `${name}` in labels and hints emitted as `<output>`. A
  reference that cannot be resolved fails rendering instead of emitting broken
  XPath that JavaRosa rejects.
- Submission ingest: instance XML parsed into typed field values, run through the
  existing validation engine, made idempotent on `meta/instanceID`.
- Attachment storage on disk under `COLLECTA_DATA_DIR`, indexed by a new
  `attachments` table, with per-part and per-request size limits.
- `COLLECTA_DATA_DIR` and `COLLECTA_BASE_URL` environment variables.

### Removed
- 2026-09-23: the server's `sync_queue` table and `Store::sync_counts` in
  `crates/collecta-server/src/store.rs` (last sha 4adca82). Startup drops the table
  from existing databases. The client `SyncQueue` in `collecta-core` is unchanged.

### Changed
- 2026-11-04: CI and the release workflow call the reusable workflows in
  `GeoLang/.github`. The `collecta-<target>.tar.gz` archives and the image tags
  are unchanged.
- `router()` now takes a `Config` instead of a bare JWT secret. The `/api/v1`
  routes themselves are unchanged.
- `Store::insert_form` takes a `FormWriter` and returns whether the write was
  applied; `Store::list_forms_since` also returns the ids deleted since the
  cursor. `Store::insert_submission` returns whether the row was inserted, false
  meaning that id was already taken.

### Security
- 2026-12-01: `chrono` is replaced with `jiff` 1.0.3 for RUSTSEC-2026-0543. The
  timestamp fields on `Submission` and `QueueItem` are `jiff::Timestamp`. The JSON
  strings are unchanged: `Z` with 0, 3, 6 or 9 fraction digits, and `+00:00` in the
  published `completed_at` property. Stored `updated_at` values and the OpenRosa
  `Date` header are unchanged too.
- 2026-11-05: `require_auth` checks bearer tokens with `platform_auth::verify_token`
  instead of a local decode. `COLLECTA_JWT_SECRET` is the platform secret in the
  compose stack, so a token scoped to another service reached this server. A token
  with a `role` and a `token_use`, `agora_use` or `geolang_use` claim, null values
  included, used to pass and now gets 401. So does a token with a non-string `aud`
  or `name`, and a token signed with a secret of only whitespace. The UUID `sub`,
  the role names and the OpenRosa Basic routes are unchanged. `jsonwebtoken` moves
  from 9 to 11 on `aws_lc_rs`. `auth::BEARER_PREFIX` is deleted.
- The JSON API records who filed a submission (2026-08-11). `POST
  /api/v1/forms/{id}/submissions` and `POST /api/v1/sync/push` stored the
  `collector_id` from the request body, so submissions arrived with no submitter
  at all or with one the client picked, including another account's id. Both
  routes now overwrite it with the caller's token subject, the same identity the
  OpenRosa route already recorded. A batch push is filed under the pushing
  account, since that is the only identity behind the connection. Rows stored
  before this keep a null `collector_id` and are not backfilled: no submission
  path is open without credentials, so null means nobody recorded a submitter
  rather than that nobody submitted it.
- Submission ids are no longer claimable (2026-08-02). The JSON submit route
  wrote the client's submission with a replace on an id that is client-chosen
  and unique across every form, so an account that had seen a
  submission id could refile it under a form of its own. That moved the row, and
  the attachments hanging off it, into a form the writer controlled, which is
  the form every per-form check reads authority from. It made a read grant a
  permanent read plus a delete on the grantor's data, since the ids a grantee
  legitimately sees kept working after the grant was revoked. An id already on
  file is now a 409 rather than an overwrite, and the constraint decides so
  there is no window between the check and the write.
- The submission body can no longer name a form other than the one in the path
  (2026-08-02). Validation ran against the path's form while the row was filed
  under the body's, so a submission could land in someone else's form without
  ever being checked against its schema. A mismatch is now a 400.
- Storage errors are no longer echoed to callers (2026-08-02). The JSON API put
  the sqlx error text, which carries query and schema detail, in the 500 body
  and in per-item sync push messages. It now goes to the server log and the
  caller gets `storage error`, matching what the OpenRosa surface already did.
- An attachment a caller may not read answers 404 rather than 403 (2026-08-02),
  so holding a guessed id cannot confirm it exists.
- Role-based authorization on top of authentication (2026-08-01). Until now any
  valid token or Basic credential had full access to every form and every
  submission over both APIs.
  - Roles are `admin`, `editor` and `viewer`. A role string outside those three
    is refused rather than downgraded, over both the JWT and the OpenRosa
    surface, so an account nobody gave a valid role can log in and do nothing.
    `create-user` now rejects such a role instead of creating the account.
    Existing rows with any other role stop working and have to be updated.
  - Forms record a `creator_id`. Creating, importing and submitting need editor
    or admin; reading a form's submissions needs to be its creator or an admin.
    Reposting a form id that belongs to someone else is refused, and an admin
    overwriting a form does not take ownership of it.
  - Form discovery stays open to any authenticated account (`GET /api/v1/forms`,
    `GET /api/v1/forms/{id}`, `GET /api/v1/sync/forms`, `/formList`,
    `form.xml`): collectors need it, including for forms they did not create.
  - `GET /api/v1/sync/status`, whose counts cover the whole instance, is
    admin-only.
  - Forms created before this change have no creator. They are readable by
    admins only, since there is nobody to match a caller against.
  - Access is instance-wide per role. Per-form grants landed on 2026-08-02, see
    above.
