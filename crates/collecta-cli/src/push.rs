//! Draining the queue to `POST /api/v1/sync/push`.

use std::path::Path;

use collecta_core::sync_protocol::{PushItemStatus, PushRequest, PushResponse};
use collecta_core::{Submission, SyncQueue, SyncStatus};
use jiff::Timestamp;
use reqwest::StatusCode;

use crate::Result;
use crate::http;
use crate::json_file;

const PUSH_PATH: &str = "/api/v1/sync/push";
// axum refuses a json body over 2 MiB
const MAX_BATCH_BYTES: usize = 1024 * 1024;

/// Push everything due, then record the per-item results in the queue file.
///
/// A request that fails ends the push. Its items stay queued, and only the
/// server's own rejection of an item counts towards abandoning it.
pub fn run(queue_path: &Path, server: &str, token: Option<&str>) -> Result<()> {
    let mut queue: SyncQueue = json_file::load(queue_path)?;
    let due = queue.build_push_request(Timestamp::now()).submissions;
    if due.is_empty() {
        println!("{}", nothing_due(&queue));
        return Ok(());
    }

    println!("pushing to {server}");
    let mut failure = None;
    for batch in batches(due)? {
        let outcome: std::result::Result<PushResponse, http::RequestFailure> =
            http::post(server, PUSH_PATH, token, &batch);
        match outcome {
            Ok(response) => {
                report(&response);
                queue.apply_push_response(&response);
            }
            Err(error) => {
                let too_large = error.status == Some(StatusCode::PAYLOAD_TOO_LARGE);
                if let ([submission], true) = (batch.submissions.as_slice(), too_large) {
                    queue.mark_failed(submission.id, error.to_string());
                    failure = Some(error);
                } else {
                    for submission in &batch.submissions {
                        queue.mark_unsent(submission.id, error.to_string());
                    }
                    failure = Some(error);
                    break;
                }
            }
        }
        json_file::save(queue_path, &queue)?;
    }
    json_file::save(queue_path, &queue)?;
    summarize(&queue);
    failure.map_or(Ok(()), |error| Err(error.into()))
}

fn batches(submissions: Vec<Submission>) -> Result<Vec<PushRequest>> {
    let mut batches: Vec<PushRequest> = Vec::new();
    let mut batch_bytes = 0;
    for submission in submissions {
        let bytes = serde_json::to_vec(&submission)?.len();
        match batches.last_mut() {
            Some(batch) if batch_bytes + bytes <= MAX_BATCH_BYTES => {
                batch.submissions.push(submission);
                batch_bytes += bytes;
            }
            _ => {
                batches.push(PushRequest {
                    submissions: vec![submission],
                });
                batch_bytes = bytes;
            }
        }
    }
    Ok(batches)
}

fn report(response: &PushResponse) {
    for result in &response.results {
        let label = match result.status {
            PushItemStatus::Accepted => "accepted",
            PushItemStatus::Duplicate => "duplicate",
            PushItemStatus::Error => "error",
        };
        match &result.message {
            Some(message) => println!("  {label} {}: {message}", result.id),
            None => println!("  {label} {}", result.id),
        }
    }
}

fn nothing_due(queue: &SyncQueue) -> String {
    let waiting = queue.pending().len();
    if waiting == 0 {
        return format!("nothing to push, {} queued", queue.len());
    }
    format!("nothing due yet, {waiting} still inside the retry backoff")
}

fn summarize(queue: &SyncQueue) {
    println!(
        "{} synced, {} to retry, {} abandoned",
        queue.count_by_status(SyncStatus::Synced),
        queue.count_by_status(SyncStatus::Failed),
        queue.count_by_status(SyncStatus::Abandoned),
    );
}
