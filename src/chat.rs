use crate::{
    auth,
    models::{
        ApiResponse, ChatEvent, EditMessage, InviteRequest, Message, MessageQuery, NewMessage,
        NewReaction, NewRoom, Room, WebSocketInput,
    },
    AppState,
};
use axum::{
    extract::{
        ws::{Message as WsMessage, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use uuid::Uuid;

pub async fn rooms(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<Room>>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    let rooms = state
        .db
        .rooms(&username)
        .await
        .map_err(auth::db_error)?;
    Ok(Json(rooms))
}

pub async fn create_room(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(new_room): Json<NewRoom>,
) -> Result<Json<Room>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    let name = new_room.name.trim();
    if name.is_empty() || name.chars().count() > 32 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Nama ruang harus memiliki panjang 1-32 karakter",
        ));
    }
    let room = state
        .db
        .create_room(name.to_owned(), &username, new_room.is_private)
        .await
        .map_err(auth::db_error)?;
    Ok(Json(room))
}

pub async fn join_room(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Room>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    let room = state
        .db
        .join_room(&id, &username)
        .await
        .map_err(auth::db_error)?
        .ok_or_else(not_found)?;
    Ok(Json(room))
}

pub async fn invite_to_room(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(invite): Json<InviteRequest>,
) -> Result<Json<Room>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    let room = state
        .db
        .invite_to_room(&id, &username, &invite.username)
        .await
        .map_err(auth::db_error)?
        .ok_or_else(not_found)?;
    Ok(Json(room))
}

pub async fn history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<MessageQuery>,
) -> Result<Json<Vec<Message>>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    if query.q.as_ref().is_some_and(|query| query.len() > 100) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Pencarian maksimal 100 karakter",
        ));
    }
    if let Some(other) = query.to.as_deref() {
        validate_direct_target(&state, &username, other).await?;
    } else {
        let room_id = query.room_id.as_deref().unwrap_or("lobby");
        if !state
            .db
            .can_view_room(room_id, &username)
            .await
            .map_err(auth::db_error)?
        {
            return Err(not_found());
        }
    }

    let messages = state
        .db
        .messages(
            &username,
            query.room_id.as_deref(),
            query.to.as_deref(),
            query.q.as_deref(),
        )
        .await
        .map_err(auth::db_error)?;
    for message in messages.iter().filter(|message| {
        message.username != username && message.read_by.iter().any(|reader| reader == &username)
    }) {
        let _ = state
            .message_tx
            .send(ChatEvent::ReadReceipt(message.clone()));
    }
    Ok(Json(messages))
}

pub async fn create_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<NewMessage>,
) -> Result<Json<Message>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    let message = persist_message(&state, &username, input).await?;
    Ok(Json(message))
}

pub async fn edit_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<EditMessage>,
) -> Result<Json<Message>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    let content = validate_message_content(&input.content)?;
    let message = state
        .db
        .edit_message(&id, &username, content)
        .await
        .map_err(auth::db_error)?
        .ok_or_else(not_found)?;
    let _ = state
        .message_tx
        .send(ChatEvent::MessageUpdated(message.clone()));
    Ok(Json(message))
}

pub async fn delete_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Message>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    let message = state
        .db
        .delete_message(&id, &username)
        .await
        .map_err(auth::db_error)?
        .ok_or_else(not_found)?;
    let _ = state
        .message_tx
        .send(ChatEvent::MessageDeleted(message.clone()));
    Ok(Json(message))
}

pub async fn toggle_reaction(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(input): Json<NewReaction>,
) -> Result<Json<Message>, (StatusCode, Json<ApiResponse>)> {
    let username = auth::require_user(&state, &headers).await?;
    if input.emoji.trim().is_empty()
        || input.emoji.chars().count() > 8
        || input.emoji.chars().any(char::is_control)
    {
        return Err(error(StatusCode::BAD_REQUEST, "Reaksi tidak valid"));
    }
    let message = state
        .db
        .toggle_reaction(&id, &username, &input.emoji)
        .await
        .map_err(auth::db_error)?
        .ok_or_else(not_found)?;
    let _ = state
        .message_tx
        .send(ChatEvent::MessageUpdated(message.clone()));
    Ok(Json(message))
}

#[derive(Deserialize)]
struct WebSocketAuth {
    #[serde(rename = "type")]
    kind: String,
    token: String,
}

pub async fn websocket(
    State(state): State<AppState>,
    upgrade: WebSocketUpgrade,
) -> Result<impl IntoResponse, (StatusCode, Json<ApiResponse>)> {
    Ok(upgrade.on_upgrade(move |socket| handle_socket(socket, state)))
}

async fn handle_socket(socket: WebSocket, state: AppState) {
    let mut receiver = state.message_tx.subscribe();
    let (mut sender, mut incoming) = socket.split();
    let authentication = tokio::time::timeout(Duration::from_secs(5), incoming.next()).await;
    let token = match authentication {
        Ok(Some(Ok(WsMessage::Text(text)))) => {
            match serde_json::from_str::<WebSocketAuth>(text.as_str()) {
                Ok(authentication) if authentication.kind == "authenticate" => authentication.token,
                _ => {
                    let _ = sender.send(WsMessage::Close(None)).await;
                    return;
                }
            }
        }
        _ => {
            let _ = sender.send(WsMessage::Close(None)).await;
            return;
        }
    };
    let Some(username) = auth::user_for_token(&state, &token).await else {
        let _ = sender.send(WsMessage::Close(None)).await;
        return;
    };
    if sender
        .send(WsMessage::Text("{\"type\":\"authenticated\"}".to_owned()))
        .await
        .is_err()
    {
        return;
    }

    let online_users = {
        let mut online = state.online_users.lock().await;
        *online.entry(username.clone()).or_default() += 1;
        online.keys().cloned().collect::<Vec<_>>()
    };
    broadcast_presence(&state, &username, true, online_users);
    let mut session_check = tokio::time::interval(Duration::from_secs(30));

    loop {
        tokio::select! {
            _ = session_check.tick() => {
                if auth::user_for_token(&state, &token).await.is_none() {
                    break;
                }
            }
            received = incoming.next() => {
                let Some(Ok(frame)) = received else {
                    break;
                };
                match frame {
                    WsMessage::Text(text) => {
                        if auth::user_for_token(&state, &token).await.is_none() {
                            break;
                        }
                        match serde_json::from_str::<WebSocketInput>(text.as_str()) {
                            Ok(WebSocketInput::SendMessage(input)) => {
                                if let Err((_, response)) = persist_message(&state, &username, input).await {
                                    if send_error(&mut sender, &response.0.error).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            Ok(WebSocketInput::Typing { room_id, to }) => {
                                if let Err((_, response)) =
                                    validate_context(&state, &username, room_id.as_deref(), to.as_deref()).await
                                {
                                    if send_error(&mut sender, &response.0.error).await.is_err() {
                                        break;
                                    }
                                    continue;
                                }
                                let _ = state.message_tx.send(ChatEvent::Typing {
                                    username: username.clone(),
                                    room_id,
                                    to,
                                });
                            }
                            Err(_) => {
                                if send_error(&mut sender, "Format pesan tidak valid").await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    WsMessage::Close(_) => break,
                    WsMessage::Ping(payload) => {
                        if sender.send(WsMessage::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    WsMessage::Pong(_) | WsMessage::Binary(_) => {}
                }
            }
            event = receiver.recv() => {
                match event {
                    Ok(event) => {
                        if auth::user_for_token(&state, &token).await.is_none() {
                            break;
                        }
                        if event_visible_to(&state, &event, &username).await {
                            match serde_json::to_string(&event) {
                                Ok(text) => {
                                    if sender.send(WsMessage::Text(text)).await.is_err() {
                                        break;
                                    }
                                }
                                Err(error) => eprintln!("Failed to serialize WebSocket event: {error}"),
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        eprintln!("WebSocket receiver lagged; skipped {skipped} events");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    let online_users = {
        let mut online = state.online_users.lock().await;
        let still_online = if let Some(connections) = online.get_mut(&username) {
            *connections = connections.saturating_sub(1);
            *connections > 0
        } else {
            false
        };
        if !still_online {
            online.remove(&username);
        }
        online.keys().cloned().collect::<Vec<_>>()
    };
    broadcast_presence(&state, &username, !online_users.is_empty() && online_users.contains(&username), online_users);
}

async fn persist_message(
    state: &AppState,
    username: &str,
    input: NewMessage,
) -> Result<Message, (StatusCode, Json<ApiResponse>)> {
    let content = validate_message_content(&input.content)?;
    validate_context(
        state,
        username,
        input.room_id.as_deref(),
        input.to.as_deref(),
    )
    .await?;

    if let Some(parent_id) = input.reply_to.as_deref() {
        let parent_messages = state
            .db
            .messages(
                username,
                input.room_id.as_deref(),
                input.to.as_deref(),
                None,
            )
            .await
            .map_err(auth::db_error)?;
        if !parent_messages.iter().any(|message| message.id == parent_id) {
            return Err(not_found());
        }
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            eprintln!("System clock is before UNIX epoch: {error}");
            auth::internal_error()
        })?
        .as_secs()
        .to_string();
    let message = Message {
        id: Uuid::new_v4().to_string(),
        username: username.to_owned(),
        display_name: String::new(),
        avatar_url: None,
        content,
        timestamp,
        room_id: input.room_id.unwrap_or_else(|| "lobby".to_owned()),
        recipient: input.to,
        reply_to: input.reply_to,
        edited: false,
        deleted: false,
        reactions: Default::default(),
        read_by: Vec::new(),
    };
    let message = state
        .db
        .add_message(message)
        .await
        .map_err(auth::db_error)?;
    let _ = state
        .message_tx
        .send(ChatEvent::Message(message.clone()));
    Ok(message)
}

async fn validate_context(
    state: &AppState,
    username: &str,
    room_id: Option<&str>,
    recipient: Option<&str>,
) -> Result<(), (StatusCode, Json<ApiResponse>)> {
    match (room_id, recipient) {
        (Some(_), Some(_)) => Err(error(
            StatusCode::BAD_REQUEST,
            "Pilih ruang atau pesan pribadi, bukan keduanya",
        )),
        (_, Some(other)) => validate_direct_target(state, username, other).await,
        (room_id, None) => {
            let id = room_id.unwrap_or("lobby");
            let can_send = state
                .db
                .can_send_to_room(id, username)
                .await
                .map_err(auth::db_error)?;
            if can_send {
                Ok(())
            } else {
                Err(not_found())
            }
        }
    }
}

async fn validate_direct_target(
    state: &AppState,
    username: &str,
    other: &str,
) -> Result<(), (StatusCode, Json<ApiResponse>)> {
    if other == username
        || !state
            .db
            .can_message_user(other)
            .await
            .map_err(auth::db_error)?
    {
        return Err(not_found());
    }
    Ok(())
}

async fn event_visible_to(state: &AppState, event: &ChatEvent, username: &str) -> bool {
    match event {
        ChatEvent::Message(message)
        | ChatEvent::MessageUpdated(message)
        | ChatEvent::MessageDeleted(message)
        | ChatEvent::ReadReceipt(message) => {
            if let Some(recipient) = &message.recipient {
                message.username == username || recipient == username
            } else {
                state
                    .db
                    .can_view_room(&message.room_id, username)
                    .await
                    .unwrap_or_else(|error| {
                        eprintln!("Failed to check room access: {error}");
                        false
                    })
            }
        }
        ChatEvent::Presence { .. } => true,
        ChatEvent::Typing {
            username: sender,
            room_id,
            to,
        } => {
            if let Some(other) = to {
                other == username || sender == username
            } else if let Some(room_id) = room_id {
                state
                    .db
                    .can_view_room(room_id, username)
                    .await
                    .unwrap_or_else(|error| {
                        eprintln!("Failed to check room access: {error}");
                        false
                    })
            } else {
                false
            }
        }
    }
}

fn validate_message_content(content: &str) -> Result<String, (StatusCode, Json<ApiResponse>)> {
    let content = content.trim();
    if content.is_empty() || content.len() > 2000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Pesan harus memiliki panjang 1-2000 byte",
        ));
    }
    Ok(content.to_owned())
}

fn broadcast_presence(
    state: &AppState,
    username: &str,
    online: bool,
    mut online_users: Vec<String>,
) {
    online_users.sort();
    let _ = state.message_tx.send(ChatEvent::Presence {
        username: username.to_owned(),
        online,
        online_users,
    });
}

async fn send_error(
    sender: &mut futures_util::stream::SplitSink<WebSocket, WsMessage>,
    message: &str,
) -> Result<(), axum::Error> {
    let text = serde_json::to_string(&ApiResponse {
        error: message.to_owned(),
    })
    .expect("serializing ApiResponse cannot fail");
    sender.send(WsMessage::Text(text)).await
}

fn error(status: StatusCode, message: &str) -> (StatusCode, Json<ApiResponse>) {
    (
        status,
        Json(ApiResponse {
            error: message.to_owned(),
        }),
    )
}

fn not_found() -> (StatusCode, Json<ApiResponse>) {
    error(StatusCode::NOT_FOUND, "Data tidak ditemukan atau akses ditolak")
}
