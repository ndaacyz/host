mod auth;
mod chat;
mod db;
mod models;

use axum::{
    routing::{get, post},
    Router,
};
use db::Database;
use std::{collections::HashMap, net::SocketAddr, sync::Arc};
use tokio::sync::{broadcast, Mutex, RwLock};
use tower_http::services::ServeDir;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Database>,
    pub sessions: Arc<RwLock<HashMap<String, models::Session>>>,
    pub login_attempts: Arc<Mutex<HashMap<SocketAddr, Vec<u64>>>>,
    pub online_users: Arc<Mutex<HashMap<String, usize>>>,
    pub message_tx: broadcast::Sender<models::ChatEvent>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data_directory =
        std::env::var("CHAT_DATA_DIR").unwrap_or_else(|_| "data".to_owned());
    let db = Arc::new(Database::new(data_directory));
    db.initialize().await?;

    let (message_tx, _) = broadcast::channel(100);
    let state = AppState {
        db,
        sessions: Arc::new(RwLock::new(HashMap::new())),
        login_attempts: Arc::new(Mutex::new(HashMap::new())),
        online_users: Arc::new(Mutex::new(HashMap::new())),
        message_tx,
    };

    let app = Router::new()
        .route("/api/register", post(auth::register))
        .route("/api/login", post(auth::login))
        .route("/api/logout", post(auth::logout))
        .route("/api/profile", get(auth::profile).patch(auth::update_profile))
        .route("/api/rooms", get(chat::rooms).post(chat::create_room))
        .route(
            "/api/rooms/:id/join",
            post(chat::join_room),
        )
        .route(
            "/api/rooms/:id/invite",
            post(chat::invite_to_room),
        )
        .route(
            "/api/messages",
            get(chat::history).post(chat::create_message),
        )
        .route(
            "/api/messages/:id",
            axum::routing::patch(chat::edit_message).delete(chat::delete_message),
        )
        .route(
            "/api/messages/:id/reactions",
            post(chat::toggle_reaction),
        )
        .route("/ws", get(chat::websocket))
        .fallback_service(ServeDir::new("static").append_index_html_on_directories(true))
        .with_state(state);

    let address: SocketAddr = std::env::var("CHAT_ADDR")
        .unwrap_or_else(|_| "0.0.0.0:3000".to_owned())
        .parse()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Chat server listening on http://{address}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;

    Ok(())
}
