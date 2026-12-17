//! Requests to the server: the client, the timeout, the bearer token and the
//! way a rejection turns into a message, in one place for every command.

use std::time::Duration;

use reqwest::StatusCode;
use serde::Serialize;
use serde::de::DeserializeOwned;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// `status` is `None` when no answer came back.
#[derive(Debug)]
pub struct RequestFailure {
    pub status: Option<StatusCode>,
    message: String,
}

impl std::fmt::Display for RequestFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RequestFailure {}

impl From<reqwest::Error> for RequestFailure {
    fn from(error: reqwest::Error) -> Self {
        RequestFailure {
            status: error.status(),
            message: error.to_string(),
        }
    }
}

pub fn post<Response: DeserializeOwned>(
    server: &str,
    path: &str,
    token: Option<&str>,
    body: &impl Serialize,
) -> std::result::Result<Response, RequestFailure> {
    let client = client()?;
    send(client.post(url(server, path)).json(body), token)
}

/// `query` is percent-encoded, which the form cursor needs: it carries a `+`
/// whenever the server's timestamp has a positive offset.
pub fn get<Response: DeserializeOwned>(
    server: &str,
    path: &str,
    token: Option<&str>,
    query: &[(&str, &str)],
) -> std::result::Result<Response, RequestFailure> {
    let client = client()?;
    send(client.get(url(server, path)).query(query), token)
}

fn url(server: &str, path: &str) -> String {
    format!("{}{path}", server.trim_end_matches('/'))
}

fn client() -> std::result::Result<reqwest::blocking::Client, reqwest::Error> {
    reqwest::blocking::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
}

fn send<Response: DeserializeOwned>(
    mut builder: reqwest::blocking::RequestBuilder,
    token: Option<&str>,
) -> std::result::Result<Response, RequestFailure> {
    if let Some(token) = token {
        builder = builder.bearer_auth(token);
    }
    let response = builder.send()?;

    let status = response.status();
    if status.is_success() {
        return Ok(response.json()?);
    }
    let body = response.text().unwrap_or_default();
    let detail = body.trim();
    let message = if detail.is_empty() {
        format!("server returned {status}")
    } else {
        format!("server returned {status}: {detail}")
    };
    Err(RequestFailure {
        status: Some(status),
        message,
    })
}
