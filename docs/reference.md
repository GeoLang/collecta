# Collecta reference

[Project overview](../README.md)

[![CI](https://github.com/GeoLang/collecta/actions/workflows/ci.yml/badge.svg)](https://github.com/GeoLang/collecta/actions)

Collecta is a field data collection server and form library. It stores form schemas, validates submissions against them, serves ODK Collect over OpenRosa, and syncs with an offline command line client.

[![License: AGPL-3.0](https://img.shields.io/badge/License-AGPL--3.0-blue.svg)](../LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2024_edition-orange.svg)](https://www.rust-lang.org/)

> Part of the [GeoLang](https://github.com/GeoLang) geospatial platform.

---

## Overview

The goal is an open-source alternative to ArcGIS Field Maps, KoboToolbox and ODK
Collect. This repo holds the server, the shared schema library and a command line
client, not a field app. It provides:

- **Form schemas** with typed fields, conditional logic, and validation constraints
- **GPS capture types** (point, trace, shape) in the form model
- **REST API** for form management and submission ingestion, persisted to SQLite
- **JWT auth** with argon2id password hashing, admin-seeded users, and three roles
- **Sync protocol**: idempotent submission push and cursor-based form pull
- **XLSForm import** (`.xlsx` survey/choices/settings) into the form model
- **Offline sync queue** in `collecta-core`, driven by the `collecta-cli` command line
  client and available to any other client

### Status

**Working:** the Axum server, SQLite persistence, JWT auth with role, form-ownership and
per-form grant checks, form CRUD including deletes, submission validation and ingestion,
attachment download, XLSForm import, the push/pull sync endpoints, an OpenRosa
compatibility layer that ODK Collect can submit to, publishing a form's submissions into
a Ptolemy dataset, and the `collecta-cli` client that queues and pushes submissions and
pulls form definitions.

**Not built yet:**

- **No mobile or desktop app.** `collecta-cli` queues and pushes submissions from a
  terminal, and ODK Collect is the supported app for filling forms in. There is no app
  or FFI layer of our own. The `AttachmentStore` type in `collecta-core` is there for a
  client author to use, and nothing in this repo uses it.
- **Nothing renders a pulled form.** `collecta-cli pull` stores form definitions on the
  device, and filling one in still means writing the submission JSON by hand.
- **No attachment sync.** Attachments can be uploaded over OpenRosa and downloaded over
  the JSON API, but they are not part of the push/pull protocol.
- **No automatic publishing.** `POST /api/v1/forms/{id}/publish` writes collected
  features into Ptolemy on demand, and nothing calls it for you: a submission does not
  reach the geodatabase until someone publishes. Attachment bytes stay here, and the
  published feature carries their download URLs.

---

## Architecture

```
┌────────────────────────────────────────────────────────┐
│  Mobile App (TerraVista + Collecta FFI)     [PLANNED]  │
│  ┌──────────┐  ┌──────────┐  ┌──────────────────────┐ │
│  │  Form    │  │  Offline │  │    Attachment         │ │
│  │  Render  │  │  Queue   │  │    Store (photos,     │ │
│  │  Engine  │  │  & Sync  │  │    audio, signatures) │ │
│  └──────────┘  └──────────┘  └──────────────────────┘ │
├────────────────────────────────────────────────────────┤
│  collecta-cli (command line client)                    │
│  Queue file on disk · Push submissions · Pull forms    │
├────────────────────────────────────────────────────────┤
│  collecta-core (Rust library)                          │
│  ┌────────┐ ┌────────────┐ ┌──────────┐ ┌──────────┐ │
│  │ Form   │ │ Submission │ │Validation│ │  Sync    │ │
│  │ Schema │ │  & Values  │ │  Engine  │ │  Queue   │ │
│  └────────┘ └────────────┘ └──────────┘ └──────────┘ │
├────────────────────────────────────────────────────────┤
│  collecta-server (Axum REST API)                       │
│  Form CRUD · Submission ingestion · Sync endpoints     │
├────────────────────────────────────────────────────────┤
│  ptolemy (geodatabase): spatial storage                │
│  One dataset per form · Submissions committed as       │
│  versioned features by POST /forms/{id}/publish        │
└────────────────────────────────────────────────────────┘
```

The top layer is the target design. The three middle layers, `collecta-cli`,
`collecta-core` and `collecta-server`, exist in this repo, and the bottom one is
Ptolemy, which publishing writes to over its REST API.

---

## Features

### Form Schema

- **21 field types**: Text, TextArea, Integer, Decimal, Date, DateTime, Time, Select, MultiSelect, GeoPoint, GeoTrace, GeoShape, Photo, Audio, Video, File, Barcode, Signature, Boolean, Repeat, Note
- **Validation constraints**: Min/Max value, Min/Max length, Pattern, OneOf
- **Conditional visibility**: a field carrying a `Condition` is validated only when the
  condition holds against the submission, so a hidden field is neither required nor
  constraint-checked. The XLSForm importer reads the six single-comparison `relevant`
  forms into a `Condition` and keeps every raw expression as metadata for the XForm
  bind, which ODK Collect evaluates on the device.
- **Repeat groups**: Nested sub-forms for multiple entries (e.g., "list all items
  inspected"). They round-trip through the model, the XForm renderer and the submission
  parser, and validation checks each instance's children.
- **Help text**: Per-field hints for data collectors

### Offline Sync Queue

A `collecta-core` type, driven by `collecta-cli` and serializable so a client can keep it
in a file between runs.

- **Queue submissions locally** so collection does not need connectivity
- **Exponential backoff retry**: 5 s after the first failure, doubling each time, capped
  at 5 min. A failed item is left out of the push batch until its wait has passed.
- **Max retries**: an item is marked Abandoned after the server rejects it 5 times, or the
  count passed to `SyncQueue::with_max_retries`. A request that fails as a whole does not
  count.
- **Status tracking**: Pending, InProgress, Synced, Failed, Abandoned
- Submissions only. Attachment sync is not implemented on either side.

### Validation Engine

- Required field enforcement
- Numeric range validation (min/max)
- Text length validation
- Pattern matching: one leading or trailing `*` wildcard, otherwise an exact match
- OneOf constraint (value must be from allowed set)
- Unknown field detection
- Full error reporting (all errors returned, not just first)

A repeat's children are checked once per instance, and a failure there is reported as
`repeat[index].child` with a zero-based index, so a client can point at the row. A
child's condition reads its own instance first and the top-level values after, the way
ODK resolves a reference inside a repeat. An instance key no child declares is an
unknown field, as it is at the top level. A repeat never fails a required check,
whether the submission carries an empty instance list or no key at all, because XForms
scopes `required` to a question and Collect submits a repeat nobody added a row to.
Defaults are not applied: a field's `default` is imported and stored, but nothing
substitutes it on ingest and the XForm renderer emits empty instance nodes, so it never
reaches Collect.

### REST API

| Method | Endpoint | Description | Who |
|--------|----------|-------------|-----|
| GET | `/health` | Health check (public) | anyone |
| POST | `/api/v1/auth/login` | Exchange email/password for a JWT (public) | anyone |
| GET | `/api/v1/forms` | List all forms | any account |
| POST | `/api/v1/forms` | Create a form (JSON), or replace one by id | editor, admin. Replacing takes the form creator or an admin |
| POST | `/api/v1/forms/import` | Import an XLSForm (`.xlsx` request body) | editor, admin |
| GET | `/api/v1/forms/{id}` | Get form schema | any account |
| DELETE | `/api/v1/forms/{id}` | Delete a form and everything collected under it | form creator, admin |
| GET | `/api/v1/forms/{id}/submissions` | List submissions | creator, grantee, admin |
| POST | `/api/v1/forms/{id}/submissions` | Submit data (validates against schema) | editor, admin |
| DELETE | `/api/v1/forms/{id}/submissions/{sid}` | Delete one submission and its attachments | form creator, admin |
| GET | `/api/v1/forms/{id}/grants` | List the accounts this form is shared with | form creator, admin |
| POST | `/api/v1/forms/{id}/grants` | Share the form's data (`{"user_id": "<uuid>"}`) | form creator, admin |
| DELETE | `/api/v1/forms/{id}/grants/{user_id}` | Withdraw a grant | form creator, admin |
| POST | `/api/v1/forms/{id}/publish` | Publish new submissions into Ptolemy | form creator, admin |
| GET | `/api/v1/attachments/{id}` | Download an attachment's bytes | creator, grantee, admin |
| GET | `/api/v1/sync/status` | Stored submissions across the instance, as `{"submissions": <count>}` | admin |
| POST | `/api/v1/sync/push` | Batch-upload queued submissions (idempotent) | editor, admin |
| GET | `/api/v1/sync/forms?since=<cursor>` | Form definitions changed since cursor | any account |

All endpoints except `/health` and login require `Authorization: Bearer <jwt>`. See
[Authentication and roles](#authentication-and-roles).

A submission carries its own id and names its form, both chosen by the client. The form in
the path wins: a body naming a different one is a 400 rather than a silent correction. Ids
are unique across every form, so posting one already on file is a 409, never an overwrite.
Deleting a submission is a hard delete, so its id is free again afterwards.

The submitter is not client-chosen. Both `POST /api/v1/forms/{id}/submissions` and
`POST /api/v1/sync/push` overwrite `collector_id` with the account the token names, so a
body claiming someone else is ignored, and a pushed batch is filed under the account that
pushed it. Submissions stored before this was recorded have `collector_id: null` and are
not backfilled to anyone.

Attachment ids come from the `attachments` list on each submission. The bytes come back
under a content type collecta chose, not the one the device claimed: a capture format
(`image/jpeg`, `image/png`, `image/webp`, `image/heic`, `audio/3gpp`, `audio/aac`,
`audio/mp4`, `audio/mpeg`, `audio/ogg`, `audio/wav`, `video/3gpp`, `video/mp4`,
`video/quicktime`, `video/webm`, `application/pdf`) is kept, and everything else, markup
and scripts included, is recorded and served as `application/octet-stream`. The bytes
themselves are stored whole either way. On top of that every response is
`Content-Disposition: attachment` with `X-Content-Type-Options: nosniff`, so an upload
can never be rendered as a page on this origin. An id the
caller may not read answers 404 rather than 403, since nothing lists attachments to an
account without read on their form and the id is the only thing protecting the bytes.

Deleting a form leaves a tombstone the form pull hands to clients. Its submissions, their
attachments (rows and files) and the grants on it are removed outright. Deleting a
submission is a hard delete, since submissions only ever travel client to server. Writing
a form under a deleted id clears the tombstone and brings the id back.

---

## Publishing to Ptolemy

`POST /api/v1/forms/{id}/publish` (empty body) writes the form's submissions into one
[Ptolemy](https://github.com/GeoLang/ptolemy) dataset as versioned features. It is on
demand: nothing publishes on its own, so submissions reach the geodatabase when someone
asks. Set `COLLECTA_PTOLEMY_URL` to the root Ptolemy is served at, otherwise the route
answers 503.

```json
{"dataset_id": "...", "branch_id": "...", "published": 12, "skipped": 1, "total_published": 47}
```

`published` and `skipped` count this call, `total_published` counts every submission of
the form published so far. Submissions Ptolemy refuses, such as one whose answers no
longer fit the dataset's schema or one over 2 MB, do not stop the others. They are listed
under `refused` with a `submission_id` and a `reason`, and the next publish sends them
again. The field is absent when there are none.

A batch Ptolemy refuses is split in halves until each submission it refuses is alone. One
publish makes at most 50 splits, which is 100 commits on top of one per batch.
`not_tried` counts the submissions in the refused batches that were left unsplit. They
stay unpublished, and the next publish splits them before the ones already refused alone.
The field is absent when there are none.

The caller's own bearer token is forwarded to Ptolemy, so collecta stores no credential
there and can publish only what the caller could have written by hand. This needs
`COLLECTA_JWT_SECRET` to be the secret Ptolemy validates with, which is what the platform
compose sets it to. A token Ptolemy refuses comes back as 403, and a Ptolemy that is
unreachable or failing comes back as 502 with its status and reason. One form is
published by one request at a time, a second one waits for the first. Ptolemy dataset
names are unique, so a form whose title is already a dataset's name gets 502 with a 409.

The first publish of a form creates the dataset (named after the form title, srid 4326),
sets its attribute schema, creates its `main` branch, and records the dataset and branch
ids on the form. The dataset's geometry type comes from the form's first `geopoint`,
`geotrace` or `geoshape` field (point, linestring, polygon). A form with no geometry field
publishes each submission's `device_location` as a point. Every publish after that reuses
the recorded ids.

The first publish after the form was posted again also updates the dataset's schema:

- A new field is added. A removed field stays, since published features still have its
  values. A renamed field is a removed one and a new one.
- A changed type is applied when every published value fits it, such as `integer` to
  `decimal`. A `decimal` field changed to `integer` stays a float in the dataset, which
  takes both.
- `required`, constraints and choices are checked when a submission arrives and are not in
  the dataset's schema. Changing them changes nothing in Ptolemy.
- Aliases, domains and geometry rules set on the schema in Ptolemy are kept. A type set
  there is changed back to the form's when it does not take the form's values.
- The geometry type is fixed when the dataset is created.

A type the published values do not fit, such as `integer` to `text`, is not applied. The
other changes are, the submissions that fit are published, and the answer lists the field:

```json
{"schema_conflicts": [{"field": "poles", "old_type": "integer", "new_type": "string",
  "message": "'poles' stays integer in the dataset, since what is published there does not fit string. Add a field with a new name to the form for string answers.",
  "reason": "409 Conflict: ..."}]}
```

`old_type` and `new_type` are Ptolemy's type names, and `old_type` is absent when the
schema does not have the field. `reason` is the first line of Ptolemy's answer. The field
is listed on every publish until the form has no such change. Submissions already
collected with the new type stay refused.

Each feature is one submission:

- its feature id **is** the submission id, so a feature is traceable back to the row here
- its geometry is the first geometry field's value, falling back to `device_location`. A
  submission with neither is skipped and counted in `skipped`
- its properties are the other field values keyed by field name, plus `submission_id`,
  `collector_id` and `completed_at`. Attachments become absolute download URLs built from
  `COLLECTA_BASE_URL`, so the bytes stay here and the feature points at them
- the height and accuracy of a point are properties in metres: `<field>_altitude` and
  `<field>_accuracy` when the geometry is a `geopoint` field's value, `device_altitude`
  and `device_accuracy` when it is `device_location`. One the device did not send is left
  out. A form field with the same name replaces it. ODK Collect
  [sends accuracy 0](https://docs.getodk.org/form-question-types/) for a point placed by
  hand or by a mock location provider, so 0 is not a precise fix

Features are committed in batches of up to 500 and 2 MB, and each batch is recorded as
published the moment Ptolemy accepts it. A publish that dies half way therefore leaves the
accepted batches recorded, and the next one sends only the rest. A submission already
published is never sent again.

---

## OpenRosa (ODK Collect)

Collecta serves the OpenRosa APIs at the server root, so ODK Collect can use it as
its server. Point Collect at the server URL and give it an account created with
`create-user`.

| Method | Endpoint | Description | Who |
|--------|----------|-------------|-----|
| GET | `/formList` | Form list XML, one entry per renderable form | any account |
| GET | `/forms/{id}/form.xml` | The form rendered as an ODK XForm | any account |
| HEAD | `/submission` | Auth and capability preflight (204) | any account |
| POST | `/submission` | `multipart/form-data` submission plus attachments | editor, admin |

These routes use **HTTP Basic** against the same users table as the JSON API, since
Collect has no concept of a bearer token. Give a collector the `editor` role: a `viewer`
can download forms but gets a 403 on submit. A request without credentials gets a 401
with `WWW-Authenticate: Basic realm="collecta", charset="UTF-8"`, which is the challenge
Collect waits for. **Run this behind TLS**: the OpenRosa auth spec forbids Basic over
plain HTTP, and nothing here enforces that. Every response carries
`X-OpenRosa-Version: 1.0`, and bodies are `OpenRosaResponse` envelopes.

Forms are generated from the stored form model. Field types map to XForm binds
(`text`→`xsd:string`, `integer`→`xsd:int`, `geopoint`/`geotrace`/`geoshape`,
`photo`/`audio`/`video`/`file`/`signature`→`binary` uploads, `select_one`→`select1`
with inline choices, repeats→repeat groups). The `relevant`, `constraint`, and
`calculation` expressions the XLSForm importer preserved go into the binds, and
**Collect evaluates them on the device**. A form built through the API carries no raw
expression, so a field's `Condition` is rendered into the `relevant` attribute instead.
Where a field has both, the raw expression wins because it can say more. What the
server enforces on ingest is what its own validation engine models: the type of each
answer, the constraints, and the `relevant` condition where one was modelled.

The one thing the renderer rewrites is the XLSForm `${name}` shorthand, which is not
XPath. Like pyxform, it becomes the referenced field's path: absolute
(`/data/consent`) in general, and relative (`../sibling`) when the referring field
and its target are in the same repeat, since an absolute path there would resolve to
the first repeat instance rather than the current one. A `${name}` in a label or hint
becomes an inline `<output value="..."/>`. Everything around a reference is passed
through untouched.

A reference that cannot be resolved fails rendering rather than emitting broken
XPath, and the form is omitted from `/formList` with the reason available from the
download route. That covers a name no field defines, a name defined twice, anything
that is not a plain field name (`${last-saved#x}` included), and a `${...}` in
`constraint_message`, which becomes the `jr:constraintMsg` attribute and cannot carry
an `<output>` child.

A submission is checked against the form version it names. The server keeps the last
definition posted for each version, so raise `version` whenever a question is added,
renamed or removed. An answer to a question that version does not have gets 400, and
Collect keeps the submission on the device.

`started_at` and `completed_at` come from `meta/timeStart` and `meta/timeEnd`, which
Collect sets when the form is opened and when it is finalized. An instance without them
has neither time, and one that is not a date and time with an offset gets 400.

`meta/instanceID` is the idempotency key. Collect splits a large submission across
several POSTs, repeating the identical instance XML each time, so:

- a repeat POST of the same instanceID adds attachments and does not create a second
  submission (201 either way, as the spec requires),
- the same instanceID with **different** XML is a collision, not a resubmission, and
  returns 409 without touching the stored record,
- an instanceID already held by a **different** user also returns 409,
- the same instanceID under a different form is an independent submission.

Attachments are written to `<data dir>/attachments/<submission uuid>/<attachment
uuid>`. Both path components are server-generated UUIDs. The client's file name is
recorded as metadata only and never becomes a path component. The part's content type is
narrowed to a capture format or to `application/octet-stream` on the way in, so the
recorded type is always one collecta chose. Parts are capped at 50 MiB each (the advertised
`X-OpenRosa-Accept-Content-Length`) with a whole-request cap 1 MiB above that. Oversized
requests get 413.

**Not supported:** form manifests and external media (`manifestUrl` is not emitted),
`listAllVersions`, `verbose` descriptions, entity lists, encrypted forms, Digest auth,
and draft/test endpoints. A form whose field names are not valid XML names cannot be
rendered as an XForm and is omitted from `/formList`.

---

## Authentication and roles

Users are seeded with `create-user`. There is no signup endpoint. Passwords are hashed
with argon2id, and tokens are HS256 JWTs signed with `COLLECTA_JWT_SECRET`, with claims
`sub`, `exp` and `role` and a 24 hour expiry. `sub` has to be a UUID.

The shared `platform-auth` crate checks each token. A token carrying `aud`, `token_use`,
`agora_use` or `geolang_use` gets 401, even with a null value, and so does a tool token.
The OpenRosa routes use Basic credentials, so none of this applies to them.

Every account has one of three roles, and the same roles apply over the OpenRosa
routes:

| Role | Can |
|------|-----|
| `viewer` | find forms and read form schemas, nothing else |
| `editor` | that, plus create and import forms, and submit data to any form |
| `admin` | everything, including every form's submissions and the sync queue status |

A form records who created it. Its submissions are readable by that account and by
admins, and its id cannot be reused by anyone else. Forms created before roles were
enforced have no creator, so only an admin can read their submissions.

Beyond that, a form's creator (or an admin) can grant another account read on that one
form with `POST /api/v1/forms/{id}/grants`. A grant covers the form's submissions and
their attachments and nothing else: a grantee cannot delete the form or its data, cannot
re-share it, and cannot list who else holds a grant. Grants are per form, so they do not
widen what the account reaches anywhere else, and they disappear with the form.

A grant is read-only in both directions, which depends on submission ids being unclaimable
rather than on the grant check alone. A grantee sees the ids of the submissions and
attachments they may read, so if refiling one of those ids under a form of their own were
allowed, it would carry that row and its attachments into a form they control and survive
the revoke. That is why an id already on file is refused rather than replaced.

Any other role string is refused everywhere rather than treated as the weakest role,
so an account carrying one can log in and do nothing. `create-user` rejects it.

```bash
# seed a user (password read from stdin, at least 8 characters, role defaults to admin)
cargo run -p collecta-server -- create-user admin@example.com
cargo run -p collecta-server -- create-user field@example.com editor

# log in, then send the token as a bearer header
curl -X POST http://localhost:3000/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email": "admin@example.com", "password": "..."}'
```

---

## Sync Protocol

Clients queue submissions offline (`collecta-core` `SyncQueue`) and sync in two
directions:

- `POST /api/v1/sync/push` takes `{"submissions": [...]}` and returns a per-item
  result: `accepted`, `duplicate` (that submission id is already stored, re-pushing
  a batch never duplicates rows), or `error` with a message (validation failure,
  unknown form). `SyncQueue::build_push_request` / `apply_push_response` implement
  the client side over the shared `sync_protocol` wire types.
- `GET /api/v1/sync/forms?since=<cursor>` returns form definitions changed after
  the cursor, the ids of the forms deleted since it (`deleted`), and the next cursor.
  Omit `since` for a full refresh. The cursor is opaque (currently
  `<rfc3339>@<rowid>`), so store it and echo it back url-encoded. `PulledForms` holds
  the forms and the cursor on the client and applies a response, and `collecta-cli pull`
  keeps it in a file.

A deleted form keeps its row as the tombstone, so deletes ride the same cursor as edits
and a client pulling in order cannot receive a form after the delete that removed it. A
client that has been away longer than it takes to delete a form still gets the tombstone,
since nothing prunes them. Submission deletes do not sync: submissions only travel client
to server, so there is no pull that could hand one back. Attachments are not part of the
protocol.

---

## Command line client

`collecta-cli` keeps a queue of submissions in a JSON file and pushes it to a server. Only
`push` and `pull` use the network, so a submission can be taken with nothing reachable and
sits in the queue until a server accepts it.

```bash
# queue a submission (a JSON Submission, the same shape the push endpoint takes)
cargo run -p collecta-cli -- submit inspection.json

# what is queued, and when each failed item is due again
cargo run -p collecta-cli -- status

# queue abandoned items again, after fixing what the server rejected
cargo run -p collecta-cli -- retry

# drain the queue
cargo run -p collecta-cli -- push --server http://localhost:3000 --token "$TOKEN"

# fetch the form definitions changed since the last pull
cargo run -p collecta-cli -- pull --server http://localhost:3000 --token "$TOKEN"
```

The queue file is `./collecta-queue.json`, overridable with `$COLLECTA_QUEUE` or
`--queue <path>`. The bearer token comes from `--token` or `$COLLECTA_TOKEN`. The push
endpoint requires one and files every item under that account.

A pushed `v*` tag attaches `collecta-cli` builds for x86_64 and aarch64 Linux and macOS
to the GitHub release.

A push sends the items that are due and applies the per-item result: `accepted` and
`duplicate` mark an item synced, `error` marks it failed and shows the server's message.
After five rejections an item is abandoned and is not sent until `retry`. A server that is
down or refuses the token costs no item a retry. Failed items wait out their backoff before
going out again, and `push` exits non-zero when a request failed. A large queue goes out in
batches of 1 MiB, since the server refuses a body over 2 MiB.

A pull stores the forms and the cursor in `./collecta-forms.json`, overridable with
`$COLLECTA_FORMS` or `--forms <path>`. It sends the stored cursor as `since`, so the first
run takes every form and each later one takes what changed, including the deletes: a
tombstoned form is dropped from the file. A pull the server refuses exits non-zero and
leaves the file as it was.

---

## Persistence

Server state is stored in SQLite (`forms`, `submissions`, `users`,
`attachments`, `form_grants`, `published_submissions`, `refused_submissions` tables),
so forms and submissions survive restarts.
Attachment bytes live on disk under the data directory, and the table holds their
metadata and paths. A deleted form keeps its `forms` row with `deleted_at` set, both the
tombstone and what hides it from every read path.

Environment variables:

- `COLLECTA_DB`: database path, default `./collecta.db`. `:memory:` keeps nothing
  on disk
- `COLLECTA_ADDR`: listen address, default `0.0.0.0:3000`
- `COLLECTA_JWT_SECRET`: JWT signing secret, required, at least 32 bytes
  (`openssl rand -hex 32`). The server refuses to start when it is unset, blank or
  shorter
- `COLLECTA_DATA_DIR`: root for attachment files, default `./collecta-data`
- `COLLECTA_BASE_URL`: absolute origin advertised in OpenRosa `downloadUrl`s, for
  example `https://collect.example.org`. Unset, it is derived from each request's
  `Host`, which is wrong behind a proxy that rewrites `Host`. It is also the only
  source for the origin of the attachment URLs a published feature carries. Unset,
  those URLs are the route alone
- `COLLECTA_PTOLEMY_URL`: root Ptolemy is served at, for example
  `http://ptolemy:3000`. Unset, `POST /api/v1/forms/{id}/publish` answers 503

---

## XLSForm Import

`POST /api/v1/forms/import` accepts an [XLSForm](https://xlsform.org) `.xlsx`
(raw body) and registers the parsed form. The engine models a subset of XLSForm. The
importer maps what it can and keeps the rest as metadata.

**Supported types** (`survey.type`): `text`/`string`, `integer`/`int`, `decimal`,
`date`, `time`, `dateTime`/`datetime`, `note`, `geopoint`, `geotrace`, `geoshape`,
`image`/`photo`, `audio`, `video`, `file`, `barcode`, `signature`, `select_one <list>`,
`select_multiple <list>`/`select_multi <list>`, `begin_repeat`/`end_repeat`,
`begin_group`/`end_group`.

**Mapping notes:**

- `choices` and `settings` (`form_title`, `version`) sheets are read. Sheet names
  are matched case-insensitively.
- `required` (`yes`/`true`/`1`) maps to the field's required flag.
- `select_one` attaches its choice list and a `OneOf` constraint the validation
  engine enforces. `select_multiple` attaches choices but membership is not enforced
  (the engine does not validate multi-choice values).
- `begin_group`/`end_group` is flattened, since the model has no group container. Each
  inner field keeps its group name under `metadata.group`. `begin_repeat` maps to a
  `Repeat` field with nested children.

- `relevant` becomes a `Condition` the validation engine evaluates when it is one
  comparison the model covers: `${field} = 'value'`, `${field} != 'value'`,
  `${field} > number`, `${field} < number`, `${field} != ''` and
  `selected(${field}, 'value')`. Anything longer, `>=` and `<=` included, is left
  for Collect, and such a field is never refused for being unanswered.

**Preserved as metadata, not evaluated:** raw `constraint` and `relevant`
expressions, `constraint_message`, `choice_filter`, `appearance`, `calculation`, and
the select `list_name` are stored on `FormField.metadata` verbatim. Every `relevant`
expression is kept here, the modelled ones included, so the XForm bind still carries
what the author wrote. Constraint and calculation expressions are carried through
rather than enforced.

**Unsupported:** any other type, `calculate`, `rank` and `range` included, fails the
import with a 422 naming the row.

---

## Quick Start

```bash
git clone https://github.com/GeoLang/collecta.git
cd collecta
cargo test
COLLECTA_JWT_SECRET=$(openssl rand -hex 32) cargo run -p collecta-server
```

### Container

The `Dockerfile` builds `collecta-server` and runs it as a non-root user on port
3000, with the sqlite database and the attachment files under `/data`, so mount a
volume there. `COLLECTA_JWT_SECRET` still has to be supplied. The image declares a
healthcheck against `/health`. A pushed `v*` tag publishes it as
`ghcr.io/geolang/collecta:<tag>` and `ghcr.io/geolang/collecta:latest`. Viewtopia's
platform compose builds this image and serves it behind an nginx `/collecta/` route,
where `COLLECTA_BASE_URL` has to be the public prefix rather than the container
address.

### Create a Form

With the server running, create a demo admin from another terminal in the
same checkout. The seed command and the server use the same SQLite file.
This example uses `jq` and a password for a local demo account.

```bash
printf '%s\n' 'collecta-demo-local' | cargo run -q -p collecta-server -- create-user admin@example.test
TOKEN=$(curl -fsS http://127.0.0.1:3000/api/v1/auth/login \
  -H 'Content-Type: application/json' \
  --data '{"email":"admin@example.test","password":"collecta-demo-local"}' | jq -er '.token')

curl -fsS -X POST http://127.0.0.1:3000/api/v1/forms \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "id": "550e8400-e29b-41d4-a716-446655440000",
    "title": "Site Inspection",
    "version": 1,
    "fields": [
      {"name": "site_name", "label": "Site Name", "field_type": "Text", "required": true, "constraints": []},
      {"name": "location", "label": "GPS Location", "field_type": "GeoPoint", "required": true, "constraints": []},
      {"name": "condition", "label": "Condition", "field_type": "Select", "required": true, "constraints": [], "choices": [{"value": "good", "label": "Good"}, {"value": "fair", "label": "Fair"}, {"value": "poor", "label": "Poor"}]},
      {"name": "photo", "label": "Site Photo", "field_type": "Photo", "required": false, "constraints": [], "hint": "Take a photo of the site"}
    ]
  }'

curl -fsS http://127.0.0.1:3000/api/v1/forms -H "Authorization: Bearer $TOKEN"
```

The final request lists the **Site Inspection** form.

---

## Related GeoLang Projects

| Project | Integration |
|---------|-------------|
| [TerraVista](https://github.com/GeoLang/terravista) | Map engine core for a future field app |
| [Ptolemy](https://github.com/GeoLang/ptolemy) | `POST /api/v1/forms/{id}/publish` commits a form's submissions there as versioned features |
| [ViewTopia](https://github.com/GeoLang/viewtopia) | Field Data panel lists forms, loads submissions as a map layer and publishes a form to Ptolemy |

---

## License

AGPL-3.0-or-later, see [LICENSE](../LICENSE).

Copyright (C) 2026 Grok Image Compression Inc.
