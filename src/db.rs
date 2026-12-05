use crate::models::{Message, Profile, Room, User};
use std::{collections::HashMap, io, path::PathBuf};
use tokio::{fs, sync::Mutex};
use uuid::Uuid;

pub struct Database {
    users_path: PathBuf,
    messages_path: PathBuf,
    rooms_path: PathBuf,
    lock: Mutex<()>,
}

impl Database {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        let directory = directory.into();
        Self {
            users_path: directory.join("users.json"),
            messages_path: directory.join("messages.json"),
            rooms_path: directory.join("rooms.json"),
            lock: Mutex::new(()),
        }
    }

    pub async fn initialize(&self) -> io::Result<()> {
        fs::create_dir_all(
            self.users_path
                .parent()
                .expect("users file must have a parent directory"),
        )
        .await?;
        let _guard = self.lock.lock().await;
        if fs::metadata(&self.users_path).await.is_err() {
            write_json(&self.users_path, &HashMap::<String, User>::new()).await?;
        }
        if fs::metadata(&self.messages_path).await.is_err() {
            write_json(&self.messages_path, &Vec::<Message>::new()).await?;
        }
        if fs::metadata(&self.rooms_path).await.is_err() {
            write_json(&self.rooms_path, &Vec::<Room>::new()).await?;
        }

        let mut rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        if !rooms.iter().any(|room| room.id == "lobby") {
            rooms.push(Room {
                id: "lobby".to_owned(),
                name: "Lobby".to_owned(),
                created_by: "system".to_owned(),
                members: Vec::new(),
                is_private: false,
                created_at: unix_timestamp()?,
            });
            write_json(&self.rooms_path, &rooms).await?;
        }

        let mut messages: Vec<Message> = read_json(&self.messages_path).await?;
        let mut messages_changed = false;
        for message in &mut messages {
            if message.id.is_empty() {
                message.id = Uuid::new_v4().to_string();
                messages_changed = true;
            }
            if message.room_id.is_empty() {
                message.room_id = "lobby".to_owned();
                messages_changed = true;
            }
        }
        if messages_changed {
            write_json(&self.messages_path, &messages).await?;
        }
        Ok(())
    }

    pub async fn create_user(&self, username: &str, user: User) -> io::Result<bool> {
        let _guard = self.lock.lock().await;
        let mut users: HashMap<String, User> = read_json(&self.users_path).await?;
        if users.contains_key(username) {
            return Ok(false);
        }
        users.insert(username.to_owned(), user);
        write_json(&self.users_path, &users).await?;
        Ok(true)
    }

    pub async fn get_user(&self, username: &str) -> io::Result<Option<User>> {
        let _guard = self.lock.lock().await;
        let users: HashMap<String, User> = read_json(&self.users_path).await?;
        Ok(users.get(username).cloned())
    }

    pub async fn profile(&self, username: &str) -> io::Result<Option<Profile>> {
        let _guard = self.lock.lock().await;
        let users: HashMap<String, User> = read_json(&self.users_path).await?;
        Ok(users.get(username).map(|user| Profile {
            username: username.to_owned(),
            display_name: display_name(username, &user.display_name),
            avatar_url: user.avatar_url.clone(),
        }))
    }

    pub async fn update_profile(
        &self,
        username: &str,
        display_name: String,
        avatar_url: Option<String>,
    ) -> io::Result<Option<Profile>> {
        let _guard = self.lock.lock().await;
        let mut users: HashMap<String, User> = read_json(&self.users_path).await?;
        let Some(user) = users.get_mut(username) else {
            return Ok(None);
        };
        user.display_name = display_name.clone();
        user.avatar_url = avatar_url.clone();
        write_json(&self.users_path, &users).await?;
        Ok(Some(Profile {
            username: username.to_owned(),
            display_name,
            avatar_url,
        }))
    }

    pub async fn rooms(&self, username: &str) -> io::Result<Vec<Room>> {
        let _guard = self.lock.lock().await;
        let rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        Ok(rooms
            .into_iter()
            .filter(|room| !room.is_private || room.members.iter().any(|member| member == username))
            .collect())
    }

    pub async fn create_room(
        &self,
        name: String,
        username: &str,
        is_private: bool,
    ) -> io::Result<Room> {
        let _guard = self.lock.lock().await;
        let mut rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        let room = Room {
            id: Uuid::new_v4().to_string(),
            name,
            created_by: username.to_owned(),
            members: vec![username.to_owned()],
            is_private,
            created_at: unix_timestamp()?,
        };
        rooms.push(room.clone());
        write_json(&self.rooms_path, &rooms).await?;
        Ok(room)
    }

    pub async fn join_room(&self, id: &str, username: &str) -> io::Result<Option<Room>> {
        let _guard = self.lock.lock().await;
        let mut rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        let Some(index) = rooms.iter().position(|room| room.id == id) else {
            return Ok(None);
        };
        let room = &mut rooms[index];
        if room.is_private && !room.members.iter().any(|member| member == username) {
            return Ok(None);
        }
        let changed = !room.members.iter().any(|member| member == username);
        if changed {
            room.members.push(username.to_owned());
        }
        let joined = room.clone();
        if changed {
            write_json(&self.rooms_path, &rooms).await?;
        }
        Ok(Some(joined))
    }

    pub async fn invite_to_room(
        &self,
        id: &str,
        actor: &str,
        invitee: &str,
    ) -> io::Result<Option<Room>> {
        let _guard = self.lock.lock().await;
        let users: HashMap<String, User> = read_json(&self.users_path).await?;
        if !users.contains_key(invitee) {
            return Ok(None);
        }
        let mut rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        let Some(index) = rooms
            .iter()
            .position(|room| room.id == id && room.created_by == actor)
        else {
            return Ok(None);
        };
        let room = &mut rooms[index];
        let changed = !room.members.iter().any(|member| member == invitee);
        if changed {
            room.members.push(invitee.to_owned());
        }
        let invited = room.clone();
        if changed {
            write_json(&self.rooms_path, &rooms).await?;
        }
        Ok(Some(invited))
    }

    pub async fn can_send_to_room(&self, id: &str, username: &str) -> io::Result<bool> {
        let _guard = self.lock.lock().await;
        let rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        Ok(rooms.iter().any(|room| {
            room.id == id && room.members.iter().any(|member| member == username)
        }))
    }

    pub async fn can_view_room(&self, id: &str, username: &str) -> io::Result<bool> {
        let _guard = self.lock.lock().await;
        let rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        Ok(rooms.iter().any(|room| {
            room.id == id
                && (!room.is_private || room.members.iter().any(|member| member == username))
        }))
    }

    pub async fn can_message_user(&self, username: &str) -> io::Result<bool> {
        let _guard = self.lock.lock().await;
        let users: HashMap<String, User> = read_json(&self.users_path).await?;
        Ok(users.contains_key(username))
    }

    pub async fn add_message(&self, mut message: Message) -> io::Result<Message> {
        let _guard = self.lock.lock().await;
        let users: HashMap<String, User> = read_json(&self.users_path).await?;
        if let Some(user) = users.get(&message.username) {
            message.display_name = display_name(&message.username, &user.display_name);
            message.avatar_url = user.avatar_url.clone();
        }
        let mut messages: Vec<Message> = read_json(&self.messages_path).await?;
        messages.push(message.clone());
        write_json(&self.messages_path, &messages).await?;
        Ok(message)
    }

    pub async fn messages(
        &self,
        username: &str,
        room_id: Option<&str>,
        recipient: Option<&str>,
        search: Option<&str>,
    ) -> io::Result<Vec<Message>> {
        let _guard = self.lock.lock().await;
        let mut messages: Vec<Message> = read_json(&self.messages_path).await?;
        let rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        let q = search.map(str::to_lowercase);
        let selected_room = room_id.unwrap_or("lobby");
        let private_room = rooms
            .iter()
            .find(|room| room.id == selected_room)
            .filter(|room| room.is_private);
        if let Some(room) = private_room {
            if !room.members.iter().any(|member| member == username) {
                return Ok(Vec::new());
            }
        }

        let mut changed = false;
        let visible: Vec<Message> = messages
            .iter_mut()
            .filter(|message| {
                let context_matches = match recipient {
                    Some(other) => {
                        message.recipient.as_deref() == Some(other)
                            && message.username == username
                            || message.recipient.as_deref() == Some(username)
                                && message.username == other
                    }
                    None => {
                        message.recipient.is_none() && message.room_id == selected_room
                    }
                };
                let query_matches = q
                    .as_ref()
                    .map_or(true, |query| message.content.to_lowercase().contains(query));
                context_matches && query_matches
            })
            .map(|message| {
                if message.username != username && !message.read_by.iter().any(|u| u == username)
                {
                    message.read_by.push(username.to_owned());
                    changed = true;
                }
                message.clone()
            })
            .collect();
        if changed {
            write_json(&self.messages_path, &messages).await?;
        }
        Ok(visible)
    }

    pub async fn edit_message(
        &self,
        id: &str,
        username: &str,
        content: String,
    ) -> io::Result<Option<Message>> {
        let _guard = self.lock.lock().await;
        let mut messages: Vec<Message> = read_json(&self.messages_path).await?;
        let Some(message) = messages.iter_mut().find(|message| {
            message.id == id && message.username == username && !message.deleted
        }) else {
            return Ok(None);
        };
        message.content = content;
        message.edited = true;
        let updated = message.clone();
        write_json(&self.messages_path, &messages).await?;
        Ok(Some(updated))
    }

    pub async fn delete_message(
        &self,
        id: &str,
        username: &str,
    ) -> io::Result<Option<Message>> {
        let _guard = self.lock.lock().await;
        let mut messages: Vec<Message> = read_json(&self.messages_path).await?;
        let Some(message) = messages
            .iter_mut()
            .find(|message| message.id == id && message.username == username)
        else {
            return Ok(None);
        };
        message.content.clear();
        message.deleted = true;
        let updated = message.clone();
        write_json(&self.messages_path, &messages).await?;
        Ok(Some(updated))
    }

    pub async fn toggle_reaction(
        &self,
        id: &str,
        username: &str,
        emoji: &str,
    ) -> io::Result<Option<Message>> {
        let _guard = self.lock.lock().await;
        let mut messages: Vec<Message> = read_json(&self.messages_path).await?;
        let Some(message) = messages.iter_mut().find(|message| message.id == id) else {
            return Ok(None);
        };
        if message.deleted {
            return Ok(None);
        }
        let rooms: Vec<Room> = read_json(&self.rooms_path).await?;
        if !message_accessible(message, username, &rooms) {
            return Ok(None);
        }
        let users = message.reactions.entry(emoji.to_owned()).or_default();
        if let Some(index) = users.iter().position(|user| user == username) {
            users.remove(index);
        } else {
            users.push(username.to_owned());
        }
        if users.is_empty() {
            message.reactions.remove(emoji);
        }
        let updated = message.clone();
        write_json(&self.messages_path, &messages).await?;
        Ok(Some(updated))
    }
}

fn message_accessible(message: &Message, username: &str, rooms: &[Room]) -> bool {
    if let Some(recipient) = &message.recipient {
        return message.username == username || recipient == username;
    }
    rooms
        .iter()
        .find(|room| room.id == message.room_id)
        .is_some_and(|room| {
            !room.is_private || room.members.iter().any(|member| member == username)
        })
}

fn display_name(username: &str, display_name: &str) -> String {
    if display_name.trim().is_empty() {
        username.to_owned()
    } else {
        display_name.to_owned()
    }
}

fn unix_timestamp() -> io::Result<String> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs().to_string())
        .map_err(|error| io::Error::other(error.to_string()))
}

async fn read_json<T: serde::de::DeserializeOwned>(path: &PathBuf) -> io::Result<T> {
    let contents = fs::read(path).await?;
    serde_json::from_slice(&contents)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

async fn write_json<T: serde::Serialize>(path: &PathBuf, value: &T) -> io::Result<()> {
    let contents = serde_json::to_vec_pretty(value)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let temporary_path = path.with_extension("tmp");
    fs::write(&temporary_path, contents).await?;
    fs::rename(temporary_path, path).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_directory() -> PathBuf {
        std::env::temp_dir().join(format!("rust-chat-{}", Uuid::new_v4()))
    }

    #[tokio::test]
    async fn loads_legacy_json_and_assigns_message_defaults() {
        let directory = temporary_directory();
        fs::create_dir_all(&directory).await.unwrap();
        fs::write(
            directory.join("users.json"),
            br#"{"alice":{"password_hash":"legacy-hash"}}"#,
        )
        .await
        .unwrap();
        fs::write(
            directory.join("messages.json"),
            br#"[{"username":"alice","content":"hello","timestamp":"100"}]"#,
        )
        .await
        .unwrap();

        let db = Database::new(&directory);
        db.initialize().await.unwrap();

        let profile = db.profile("alice").await.unwrap().unwrap();
        assert_eq!(profile.display_name, "alice");
        let messages = db
            .messages("alice", Some("lobby"), None, None)
            .await
            .unwrap();
        assert_eq!(messages.len(), 1);
        assert!(!messages[0].id.is_empty());
        assert_eq!(messages[0].room_id, "lobby");

        drop(db);
        fs::remove_dir_all(directory).await.unwrap();
    }

    #[tokio::test]
    async fn private_room_access_and_reactions_follow_membership() {
        let directory = temporary_directory();
        let db = Database::new(&directory);
        db.initialize().await.unwrap();
        db.create_user(
            "alice",
            User {
                password_hash: "hash".to_owned(),
                display_name: "Alice".to_owned(),
                avatar_url: None,
            },
        )
        .await
        .unwrap();
        db.create_user(
            "bob",
            User {
                password_hash: "hash".to_owned(),
                display_name: "Bob".to_owned(),
                avatar_url: None,
            },
        )
        .await
        .unwrap();

        let room = db
            .create_room("secret".to_owned(), "alice", true)
            .await
            .unwrap();
        let message = db
            .add_message(Message {
                id: Uuid::new_v4().to_string(),
                username: "alice".to_owned(),
                display_name: String::new(),
                avatar_url: None,
                content: "private".to_owned(),
                timestamp: "100".to_owned(),
                room_id: room.id.clone(),
                recipient: None,
                reply_to: None,
                edited: false,
                deleted: false,
                reactions: HashMap::new(),
                read_by: Vec::new(),
            })
            .await
            .unwrap();

        assert!(db
            .toggle_reaction(&message.id, "bob", "👍")
            .await
            .unwrap()
            .is_none());
        db.invite_to_room(&room.id, "alice", "bob")
            .await
            .unwrap()
            .unwrap();
        let reacted = db
            .toggle_reaction(&message.id, "bob", "👍")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reacted.reactions["👍"], vec!["bob"]);

        drop(db);
        fs::remove_dir_all(directory).await.unwrap();
    }
}
