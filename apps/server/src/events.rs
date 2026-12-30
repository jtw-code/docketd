//! Bounded revision notifications. Reconnects and lagging consumers resync
//! from the API. Clients never receive the global sequence or review count.
use axum::{
    extract::State,
    response::sse::{Event, KeepAlive, Sse},
    Extension,
};
use docketed_storage::{
    auth::{Access, AuthStore},
    Change, Service,
};
use futures_util::{stream, Stream};
use serde_json::{json, Value};
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct Events {
    pub service: Arc<Service>,
    pub auth: Arc<dyn AuthStore>,
    pub changes: broadcast::Sender<Change>,
    pub shutdown: CancellationToken,
}
struct Feed {
    state: Events,
    access: Access,
    changes: broadcast::Receiver<Change>,
    initial: bool,
    heartbeat: tokio::time::Interval,
}

fn visible(change: Change, access: &Access) -> Option<Value> {
    if change.views_changed && change.view_audience.contains(&access.actor.owner_id) {
        return Some(json!({}));
    }
    let project = change.project.filter(|p| access.can_read(p));
    let tickets = change
        .tickets
        .into_iter()
        .filter(|t| access.ticket_visible(&t.id))
        .collect::<Vec<_>>();
    if project.is_none() && tickets.is_empty() {
        return None;
    }
    Some(json!({"project":project,"tickets":tickets}))
}

impl Feed {
    async fn next(&mut self) -> Option<Event> {
        loop {
            let mut message = if self.initial {
                self.initial = false;
                json!({})
            } else {
                tokio::select! {
                    biased;
                    _=self.state.shutdown.cancelled()=>return None,
                    _=self.heartbeat.tick()=>Value::Null,
                    incoming=self.changes.recv()=>match incoming {
                        Err(RecvError::Closed)=>return None,
                        Err(RecvError::Lagged(_))=>json!({}),
                        Ok(change)=>match visible(change,&self.access){
                            Some(message)=>message,
                            None=>continue,
                        },
                    }
                }
            };
            let api = self.state.clone();
            let access = self.access.clone();
            let heartbeat = message.is_null();
            let reviews = tokio::task::spawn_blocking(move || -> anyhow::Result<i64> {
                api.auth.revalidate(&access)?;
                if heartbeat {
                    return Ok(0);
                }
                let reviews = api.service.visible_reviews(&access)?;
                api.auth.revalidate(&access)?;
                Ok(reviews)
            })
            .await
            .ok()?
            .ok()?;
            if heartbeat {
                continue;
            }
            let kind = if message.get("tickets").is_some() {
                "change"
            } else {
                "resync"
            };
            message["reviews"] = json!(reviews);
            return Some(Event::default().event(kind).data(message.to_string()));
        }
    }
}

pub(crate) async fn subscribe(
    State(state): State<Events>,
    Extension(access): Extension<Access>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let period = Duration::from_secs(5);
    let feed = Feed {
        changes: state.changes.subscribe(),
        state,
        access,
        initial: true,
        heartbeat: tokio::time::interval_at(tokio::time::Instant::now() + period, period),
    };
    Sse::new(stream::unfold(feed, |mut feed| async move {
        let event = feed.next().await?;
        Some((Ok(event), feed))
    }))
    .keep_alive(KeepAlive::default())
}
