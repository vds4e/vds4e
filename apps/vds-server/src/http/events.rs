//! HTTP and WebSocket endpoints for domain events.

use super::{
    ApiState, Arc, Deserialize, EventBus, Message, Query, Response, State, WebSocket,
    WebSocketUpgrade,
};
use vds_events::{DomainEvent, EventGap};

#[derive(Deserialize, Default)]
pub(super) struct EventsQuery {
    after_event_id: Option<u64>,
    /// Stream that the cursor belongs to; empty when the client does not know it.
    stream_id: Option<String>,
}
pub(super) async fn events(
    State(state): State<ApiState>,
    Query(query): Query<EventsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    ws.on_upgrade(move |socket| event_socket(socket, state.events, query))
}

/// Sends a batch of events. Returns `false` when the client is gone.
async fn send_batch(socket: &mut WebSocket, batch: &[Arc<DomainEvent>]) -> bool {
    let serializable = batch.iter().map(AsRef::as_ref).collect::<Vec<_>>();
    let Ok(json) = serde_json::to_string(&serializable) else {
        return true;
    };
    socket.send(Message::Text(json.into())).await.is_ok()
}

async fn send_json(socket: &mut WebSocket, message: &serde_json::Value) -> bool {
    socket
        .send(Message::Text(message.to_string().into()))
        .await
        .is_ok()
}

fn gap_notice(gap: EventGap) -> serde_json::Value {
    serde_json::json!({ "resync_required": {
        "after_event_id": gap.after_event_id,
        "resume_event_id": gap.resume_event_id,
    }})
}

/// Tells the client about a gap. Returns `false` when the client is gone.
async fn send_gap_notice(socket: &mut WebSocket, gap: EventGap) -> bool {
    send_json(socket, &gap_notice(gap)).await
}

async fn event_socket(mut socket: WebSocket, events: Arc<EventBus>, query: EventsQuery) {
    let after_event_id = query.after_event_id.unwrap_or(0);
    let mut subscription = match &query.stream_id {
        Some(stream_id) => events.subscribe_in_stream(stream_id, after_event_id),
        None => events.subscribe_from(after_event_id),
    };
    // A gap known at the start is reported even while no event follows.
    let gap = subscription.take_gap();
    let mut notice = gap.map(gap_notice);
    if query.stream_id.is_some() {
        let stream_id = events.stream_id();
        match &mut notice {
            // One message replaces stream and cursor, so a client that loses the
            // connection never keeps the new stream with its old cursor.
            Some(notice) if gap.is_some_and(|gap| gap.ids_restarted) => {
                notice["resync_required"]["stream_id"] = stream_id.into();
            }
            _ => {
                let hello = serde_json::json!({ "event_stream": { "stream_id": stream_id } });
                if !send_json(&mut socket, &hello).await {
                    return;
                }
            }
        }
    }
    if let Some(notice) = &notice
        && !send_json(&mut socket, notice).await
    {
        return;
    }
    loop {
        tokio::select! {
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Ping(payload))) => {
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
            first = subscription.recv() => {
                let Some(first) = first else { break };
                if let Some(gap) = subscription.take_gap()
                    && !send_gap_notice(&mut socket, gap).await
                {
                    break;
                }
                let mut batch = vec![first];
                let deadline = tokio::time::sleep(std::time::Duration::from_millis(20));
                tokio::pin!(deadline);
                while batch.len() < 256 {
                    tokio::select! {
                        event = subscription.recv() => {
                            let Some(event) = event else { break };
                            // The notice belongs between the events around the gap.
                            if let Some(gap) = subscription.take_gap() {
                                if !send_batch(&mut socket, &batch).await
                                    || !send_gap_notice(&mut socket, gap).await
                                {
                                    return;
                                }
                                batch.clear();
                            }
                            batch.push(event);
                        }
                        () = &mut deadline => break,
                    }
                }
                if !send_batch(&mut socket, &batch).await {
                    break;
                }
            }
        }
    }
}
