//! Subscription recovery only. Workspace mutations are never replayed.
use crate::{Client, Error, Result};
use serde_json::{json, Value};
use std::time::Duration;

impl Client {
    /// Watch one pinned workspace until cancelled or access is lost. Every
    /// stream starts with a resync. Consumers should fetch fresh state after
    /// that event, since writes may have occurred while disconnected.
    pub async fn watch(&self, expected_actor_id: &str, mut emit: impl FnMut(Value)) {
        let mut delay = 1;
        loop {
            let Err(error) = self
                .watch_stream(expected_actor_id, &mut emit, &mut delay)
                .await
            else {
                return;
            };
            emit(json!({"kind":"offline","message":error.to_string()}));
            if !matches!(
                error,
                Error::Disconnected
                    | Error::Timeout
                    | Error::Transport
                    | Error::Http(408 | 429 | 500..=599)
            ) {
                return;
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(30);
        }
    }

    async fn watch_stream(
        &self,
        expected_actor_id: &str,
        emit: &mut impl FnMut(Value),
        delay: &mut u64,
    ) -> Result<()> {
        let mut stream = self.subscribe().await?;
        let mut connected = false;
        loop {
            let event = stream.next().await?;
            if event["kind"] == "resync" {
                let access = self.whoami().await?;
                if access["actor"]["id"] != expected_actor_id {
                    return Err(Error::InvalidCredential);
                }
                emit(json!({"kind":"connected","access":access}));
                connected = true;
            } else if !connected {
                // Never surface an event before verifying the expected user.
                return Err(Error::InvalidResponse);
            }
            *delay = 1;
            emit(event);
        }
    }
}
