use crate::{
    models::{ApiResponse, AuthResponse, Credentials, Profile, ProfileUpdate, Session, User},
    AppState,
};
use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    Json,
};
use std::{net::SocketAddr, time::{SystemTime, UNIX_EPOCH}};
use uuid::Uuid;

const SESSION_TTL_SECONDS: u64 = 12 * 60 * 60;
const LOGIN_WINDOW_SECONDS: u64 = 15 * 60;
const MAX_LOGIN_ATTEMPTS: usize = 5;

pub async fn register(
    State(state): State<AppState>,
    Json(credentials): Json<Credentials>,
) -> Result<Json<AuthResponse>, (StatusCode, Json<ApiResponse>)> {
    validate_credentials(&credentials)?;

    let password_hash = bcrypt::hash(&credentials.password, bcrypt::DEFAULT_COST).map_err(|error| {
        eprintln!("Password hashing failed: {error}");
        internal_error()
    })?;
    let created = state
        .db
        .create_user(
            &credentials.username,
            User {
                password_hash,
                display_name: credentials.username.clone(),
                avatar_url: None,
            },
        )
        .await
        .map_err(db_error)?;

    if !created {
        return Err(error(StatusCode::CONFLICT, "Username sudah digunakan"));
    }
    create_session(&state, credentials.username).await
}

pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(address): ConnectInfo<SocketAddr>,
    Json(credentials): Json<Credentials>,
) -> Result<Json<AuthResponse>, (StatusCode, Json<ApiResponse>)> {
    validate_credentials(&credentials)?;

    if is_rate_limited(&state, address).await? {
        return Err(error(
            StatusCode::TOO_MANY_REQUESTS,
            "Terlalu banyak percobaan login. Coba lagi dalam 15 menit.",
        ));
    }

    let user = state
        .db
        .get_user(&credentials.username)
        .await
        .map_err(db_error)?;
    let valid = match user {
        Some(user) => bcrypt::verify(&credentials.password, &user.password_hash).map_err(|error| {
            eprintln!("Password verification failed: {error}");
            internal_error()
        })?,
        None => false,
    };
    if !valid {
        record_failed_login(&state, address).await?;
        return Err(error(
            StatusCode::UNAUTHORIZED,
            "Username atau password salah",
        ));
    }

    state.login_attempts.lock().await.remove(&address);
    create_session(&state, credentials.username).await
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, (StatusCode, Json<ApiResponse>)> {
    let token = token_from_headers(&headers).ok_or_else(unauthorized)?;
    state.sessions.write().await.remove(token);
    Ok(StatusCode::NO_CONTENT)
}

pub async fn profile(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Profile>, (StatusCode, Json<ApiResponse>)> {
    let username = require_user(&state, &headers).await?;
    let profile = state
        .db
        .profile(&username)
        .await
        .map_err(db_error)?
        .ok_or_else(unauthorized)?;
    Ok(Json(profile))
}

pub async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(update): Json<ProfileUpdate>,
) -> Result<Json<Profile>, (StatusCode, Json<ApiResponse>)> {
    let username = require_user(&state, &headers).await?;
    let display_name = update.display_name.trim();
    if display_name.is_empty() || display_name.chars().count() > 40 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Nama tampilan harus memiliki panjang 1-40 karakter",
        ));
    }
    let avatar_url = update
        .avatar_url
        .filter(|url| !url.trim().is_empty());
    if avatar_url.as_ref().is_some_and(|url| {
        url.len() > 2048
            || !(url.starts_with("https://")
                || (url.starts_with('/') && !url.starts_with("//")))
    }) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "URL avatar harus menggunakan HTTPS atau path lokal",
        ));
    }
    let profile = state
        .db
        .update_profile(&username, display_name.to_owned(), avatar_url)
        .await
        .map_err(db_error)?
        .ok_or_else(unauthorized)?;
    Ok(Json(profile))
}

pub async fn require_user(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<String, (StatusCode, Json<ApiResponse>)> {
    let token = token_from_headers(headers).ok_or_else(unauthorized)?;
    user_for_token(state, token).await.ok_or_else(unauthorized)
}

pub async fn user_for_token(state: &AppState, token: &str) -> Option<String> {
    let now = match now_seconds() {
        Ok(now) => now,
        Err(error) => {
            eprintln!("System clock is before UNIX epoch: {error}");
            return None;
        }
    };
    let mut sessions = state.sessions.write().await;
    sessions.retain(|_, session| session.expires_at > now);
    sessions.get(token).map(|session| session.username.clone())
}

fn token_from_headers(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

async fn create_session(
    state: &AppState,
    username: String,
) -> Result<Json<AuthResponse>, (StatusCode, Json<ApiResponse>)> {
    let now = now_seconds().map_err(clock_error)?;
    let expires_at = now + SESSION_TTL_SECONDS;
    let token = Uuid::new_v4().to_string();
    let mut sessions = state.sessions.write().await;
    sessions.retain(|_, session| session.expires_at > now);
    sessions.insert(
        token.clone(),
        Session {
            username: username.clone(),
            expires_at,
        },
    );
    Ok(Json(AuthResponse {
        token,
        username,
        expires_at,
    }))
}

async fn is_rate_limited(
    state: &AppState,
    address: SocketAddr,
) -> Result<bool, (StatusCode, Json<ApiResponse>)> {
    let now = now_seconds().map_err(clock_error)?;
    let mut attempts = state.login_attempts.lock().await;
    attempts.retain(|_, timestamps| {
        timestamps.retain(|timestamp| now.saturating_sub(*timestamp) < LOGIN_WINDOW_SECONDS);
        !timestamps.is_empty()
    });
    Ok(attempts
        .get(&address)
        .is_some_and(|timestamps| timestamps.len() >= MAX_LOGIN_ATTEMPTS))
}

async fn record_failed_login(
    state: &AppState,
    address: SocketAddr,
) -> Result<(), (StatusCode, Json<ApiResponse>)> {
    let now = now_seconds().map_err(clock_error)?;
    state
        .login_attempts
        .lock()
        .await
        .entry(address)
        .or_default()
        .push(now);
    Ok(())
}

fn validate_credentials(
    credentials: &Credentials,
) -> Result<(), (StatusCode, Json<ApiResponse>)> {
    let valid_username = !credentials.username.is_empty()
        && credentials.username.len() <= 32
        && credentials
            .username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
    if !valid_username {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Username harus 1-32 karakter: huruf, angka, _ atau -",
        ));
    }
    if credentials.password.len() < 8 || credentials.password.len() > 72 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Password harus memiliki panjang 8-72 byte",
        ));
    }
    Ok(())
}

fn now_seconds() -> Result<u64, std::time::SystemTimeError> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn clock_error(error: std::time::SystemTimeError) -> (StatusCode, Json<ApiResponse>) {
    eprintln!("System clock is before UNIX epoch: {error}");
    internal_error()
}

fn error(status: StatusCode, message: &str) -> (StatusCode, Json<ApiResponse>) {
    (
        status,
        Json(ApiResponse {
            error: message.to_owned(),
        }),
    )
}

pub fn internal_error() -> (StatusCode, Json<ApiResponse>) {
    error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Terjadi kesalahan pada server",
    )
}

pub fn db_error(error: std::io::Error) -> (StatusCode, Json<ApiResponse>) {
    eprintln!("JSON storage operation failed: {error}");
    internal_error()
}

pub fn unauthorized() -> (StatusCode, Json<ApiResponse>) {
    error(StatusCode::UNAUTHORIZED, "Autentikasi diperlukan")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Database, models::ChatEvent};
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio::sync::{broadcast, Mutex, RwLock};

    fn test_state() -> AppState {
        let (message_tx, _) = broadcast::channel::<ChatEvent>(10);
        AppState {
            db: Arc::new(Database::new(std::env::temp_dir())),
            sessions: Arc::new(RwLock::new(HashMap::new())),
            login_attempts: Arc::new(Mutex::new(HashMap::new())),
            online_users: Arc::new(Mutex::new(HashMap::new())),
            message_tx,
        }
    }

    #[tokio::test]
    async fn expired_sessions_are_removed_and_rejected() {
        let state = test_state();
        state.sessions.write().await.insert(
            "expired-token".to_owned(),
            Session {
                username: "alice".to_owned(),
                expires_at: 0,
            },
        );

        assert!(user_for_token(&state, "expired-token").await.is_none());
        assert!(state.sessions.read().await.is_empty());
    }

    #[tokio::test]
    async fn login_attempts_are_limited_within_the_window() {
        let state = test_state();
        let address = "127.0.0.1:4321".parse().unwrap();
        let now = now_seconds().unwrap();
        state
            .login_attempts
            .lock()
            .await
            .insert(address, vec![now; MAX_LOGIN_ATTEMPTS]);

        assert!(matches!(is_rate_limited(&state, address).await, Ok(true)));
    }
}
