//! Draining the queue to `POST /api/v1/sync/push`.

use std::path::Path;

use collecta_core::sync_protocol::{
    MAX_PUSH_BODY_BYTES, PushItemStatus, PushRequest, PushResponse,
};
use collecta_core::{Submission, SyncQueue, SyncStatus};
use jiff::Timestamp;

use crate::Result;
use crate::http;
use crate::json_file;

const PUSH_PATH: &str = "/api/v1/sync/push";
const MAX_BATCH_BYTES: usize = MAX_PUSH_BODY_BYTES / 2;

/// Push everything due, then record the per-item results in the queue file.
///
/// A request that fails ends the push, and its items stay queued. Only an item
/// the server rejected, or one over its size limit, counts towards abandoning it.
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
        let body_bytes = serde_json::to_vec(&batch)?.len();
        // servers answer 413 before reading the body, and that can reach the client as a lost connection
        if body_bytes > MAX_PUSH_BODY_BYTES {
            let message = format!(
                "a submission of {body_bytes} bytes is over the server's limit of {MAX_PUSH_BODY_BYTES}"
            );
            for submission in &batch.submissions {
                println!("  error {}: {message}", submission.id);
                queue.mark_failed(submission.id, message.clone());
            }
            failure = Some(message);
            continue;
        }
        let outcome: std::result::Result<PushResponse, String> =
            http::post(server, PUSH_PATH, token, &batch);
        match outcome {
            Ok(response) => {
                report(&response);
                queue.apply_push_response(&response);
            }
            Err(message) => {
                for submission in &batch.submissions {
                    queue.mark_unsent(submission.id, message.clone());
                }
                failure = Some(message);
                break;
            }
        }
        json_file::save(queue_path, &queue)?;
    }
    json_file::save(queue_path, &queue)?;
    summarize(&queue);
    failure.map_or(Ok(()), |message| Err(message.into()))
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
