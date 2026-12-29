use crate::remote::{echoes_credential, transport_error};
use crate::{Error, Result};
use reqwest::{header::HeaderValue, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;

const MAX_FRAME: usize = 64 * 1024;

/// A single live subscription. Dropping it closes the stream. The owner
/// decides when to reconnect and refresh authoritative workspace data.
pub struct Events {
    response: Response,
    authorization: Option<HeaderValue>,
    pending: VecDeque<u8>,
    frame: Vec<u8>,
}

impl Events {
    pub(crate) fn new(response: Response, authorization: Option<HeaderValue>) -> Self {
        Self {
            response,
            authorization,
            pending: VecDeque::new(),
            frame: Vec::new(),
        }
    }

    /// Parse the server's LF or CRLF delimited events. A keepalive comment
    /// resets the transport read timeout without producing a UI update.
    pub async fn next(&mut self) -> Result<Value> {
        loop {
            if self.pending.is_empty() {
                let chunk = self
                    .response
                    .chunk()
                    .await
                    .map_err(transport_error)?
                    .ok_or(Error::Disconnected)?;
                self.pending.extend(chunk);
            }
            while let Some(byte) = self.pending.pop_front() {
                if self.frame.len() == MAX_FRAME {
                    return Err(Error::TooLarge);
                }
                self.frame.push(byte);
                if byte == b'\n'
                    && (self.frame == b"\n"
                        || self.frame == b"\r\n"
                        || self.frame.ends_with(b"\n\n")
                        || self.frame.ends_with(b"\n\r\n"))
                {
                    let event = decode(&self.frame)?;
                    self.frame.clear();
                    if let Some(event) = event {
                        if echoes_credential(&event, self.authorization.as_ref()) {
                            return Err(Error::InvalidResponse);
                        }
                        return Ok(event);
                    }
                }
            }
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Revision {
    id: String,
    revision: i64,
}

#[derive(Deserialize)]
struct Message {
    project: Option<String>,
    tickets: Option<Vec<Revision>>,
    reviews: i64,
}

fn decode(bytes: &[u8]) -> Result<Option<Value>> {
    let frame = std::str::from_utf8(bytes).map_err(|_| Error::InvalidResponse)?;
    let mut kind = "";
    let mut data = String::new();
    for line in frame.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.strip_prefix(' ').unwrap_or(value);
        match name {
            "event" => kind = value,
            "data" => {
                data.push_str(value);
                data.push('\n');
            }
            _ => {}
        }
    }
    if data.is_empty() {
        return Ok(None);
    }
    let message: Message = serde_json::from_str(&data).map_err(|_| Error::InvalidResponse)?;
    if message.reviews < 0 {
        return Err(Error::InvalidResponse);
    }
    let mut event = json!({"kind":kind,"reviews":message.reviews});
    match kind {
        "resync" => {}
        "change" => {
            let tickets = message.tickets.ok_or(Error::InvalidResponse)?;
            if tickets.iter().any(|t| t.id.is_empty() || t.revision < 1) {
                return Err(Error::InvalidResponse);
            }
            event["project"] = json!(message.project);
            event["tickets"] = json!(tickets);
        }
        _ => return Err(Error::InvalidResponse),
    }
    Ok(Some(event))
}
