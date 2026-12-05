use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct User {
    pub password_hash: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Room {
    pub id: String,
    pub name: String,
    pub created_by: String,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub is_private: bool,
    pub created_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Message {
    #[serde(default)]
    pub id: String,
    pub username: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    pub content: String,
    pub timestamp: String,
    #[serde(default = "default_room_id")]
    pub room_id: String,
    #[serde(default)]
    pub recipient: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub reactions: HashMap<String, Vec<String>>,
    #[serde(default)]
    pub read_by: Vec<String>,
}

fn default_room_id() -> String {
    "lobby".to_owned()
}

#[derive(Debug, Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct ProfileUpdate {
    pub display_name: String,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct NewRoom {
    pub name: String,
    #[serde(default)]
    pub is_private: bool,
}

#[derive(Debug, Deserialize)]
pub struct InviteRequest {
    pub username: String,
}

#[derive(Debug, Deserialize)]
pub struct MessageQuery {
    pub room_id: Option<String>,
    pub to: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct NewMessage {
    pub content: String,
    pub room_id: Option<String>,
    pub to: Option<String>,
    pub reply_to: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EditMessage {
    pub content: String,
}

#[derive(Debug, Deserialize)]
pub struct NewReaction {
    pub emoji: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WebSocketInput {
    SendMessage(NewMessage),
    Typing {
        room_id: Option<String>,
        to: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ChatEvent {
    Message(Message),
    MessageUpdated(Message),
    MessageDeleted(Message),
    ReadReceipt(Message),
    Presence {
        username: String,
        online: bool,
        online_users: Vec<String>,
    },
    Typing {
        username: String,
        room_id: Option<String>,
        to: Option<String>,
    },
}

#[derive(Clone, Debug)]
pub struct Session {
    pub username: String,
    pub expires_at: u64,
}

#[derive(Serialize)]
pub struct Profile {
    pub username: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
}

#[derive(Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub username: String,
    pub expires_at: u64,
}

#[derive(Serialize)]
pub struct ApiResponse {
    pub error: String,
}
