const authPanel = document.querySelector("#auth-panel");
const chatPanel = document.querySelector("#chat-panel");
const authForm = document.querySelector("#auth-form");
const authError = document.querySelector("#auth-error");
const sidebarError = document.querySelector("#sidebar-error");
const chatError = document.querySelector("#chat-error");
const messagesList = document.querySelector("#messages");
const messageInput = document.querySelector("#message-input");
const roomList = document.querySelector("#room-list");
const onlineList = document.querySelector("#online-users");

let token = null;
let socket = null;
let profile = null;
let rooms = [];
let onlineUsers = [];
let selected = { kind: "room", id: "lobby", name: "Lobby" };
let replyTo = null;
let searchTerm = "";
let typingTimer = null;
let lastTypingAt = 0;
let notificationEnabled = false;
let messagesById = new Map();

async function apiRequest(path, options = {}) {
  const headers = new Headers(options.headers || {});
  headers.set("Authorization", `Bearer ${token}`);
  if (options.body && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }
  const response = await fetch(path, { ...options, headers });
  const body = response.status === 204 ? null : await response.json();
  if (!response.ok) throw new Error(body?.error || "Permintaan gagal");
  return body;
}

async function authenticate(action) {
  authError.textContent = "";
  const formData = new FormData(authForm);
  try {
    const response = await fetch(`/api/${action}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        username: formData.get("username"),
        password: formData.get("password"),
      }),
    });
    const result = await response.json();
    if (!response.ok) throw new Error(result.error || "Autentikasi gagal");

    token = result.token;
    authPanel.classList.add("hidden");
    chatPanel.classList.remove("hidden");
    profile = await apiRequest("/api/profile");
    showProfile();
    await loadRooms();
    await openRoom("lobby", "Lobby");
    connectWebSocket();
  } catch (error) {
    if (token) {
      let cleanupWarning = "";
      try {
        await apiRequest("/api/logout", { method: "POST" });
      } catch {
        cleanupWarning = " Sesi server mungkin masih aktif sampai kedaluwarsa.";
      }
      token = null;
      chatPanel.classList.add("hidden");
      authPanel.classList.remove("hidden");
      authError.textContent = `${error.message}${cleanupWarning}`;
      return;
    }
    authError.textContent = error.message;
  }
}

function showProfile() {
  document.querySelector("#welcome").textContent =
    profile.display_name || profile.username;
  document.querySelector("#display-name").value =
    profile.display_name || profile.username;
  document.querySelector("#avatar-url").value = profile.avatar_url || "";
  const avatar = document.querySelector("#profile-avatar");
  avatar.replaceChildren();
  if (profile.avatar_url) {
    const image = document.createElement("img");
    image.src = profile.avatar_url;
    image.alt = "";
    avatar.append(image);
  } else {
    avatar.textContent = (profile.display_name || profile.username)
      .slice(0, 1)
      .toUpperCase();
  }
}

async function loadRooms() {
  rooms = await apiRequest("/api/rooms");
  roomList.replaceChildren();
  rooms.forEach((room) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "room-button";
    button.dataset.roomId = room.id;
    button.textContent = `${room.name}${room.is_private ? " 🔒" : ""}`;
    if (selected.kind === "room" && selected.id === room.id) {
      button.classList.add("active");
    }
    roomList.append(button);
  });
  updateInviteControl();
}

async function openRoom(id, name) {
  try {
    const joined = await apiRequest(`/api/rooms/${encodeURIComponent(id)}/join`, {
      method: "POST",
    });
    selected = { kind: "room", id: joined.id, name: joined.name };
    replyTo = null;
    updateReplyContext();
    searchTerm = "";
    document.querySelector("#search-input").value = "";
    await loadRooms();
    await loadMessages();
    document.querySelector("#conversation-title").textContent = joined.name || name;
    document.querySelector("#conversation-subtitle").textContent =
      joined.is_private ? "Ruang privat" : "Pesan umum";
    updateInviteControl();
    sidebarError.textContent = "";
  } catch (error) {
    sidebarError.textContent = error.message;
  }
}

async function openDirectMessage(username) {
  if (!username || username === profile.username) {
    sidebarError.textContent = "Masukkan username pengguna lain.";
    return;
  }
  selected = { kind: "direct", username };
  replyTo = null;
  updateReplyContext();
  searchTerm = "";
  document.querySelector("#search-input").value = "";
  try {
    await loadMessages();
    document.querySelector("#conversation-title").textContent = username;
    document.querySelector("#conversation-subtitle").textContent =
      "Pesan pribadi";
    updateInviteControl();
    sidebarError.textContent = "";
  } catch (error) {
    sidebarError.textContent = error.message;
  }
}

async function loadMessages() {
  const params = new URLSearchParams();
  if (selected.kind === "room") {
    params.set("room_id", selected.id);
  } else {
    params.set("to", selected.username);
  }
  if (searchTerm) params.set("q", searchTerm);

  const messages = await apiRequest(`/api/messages?${params}`);
  messagesList.replaceChildren();
  messagesById = new Map();
  messages.forEach(addMessage);
  messagesList.scrollTop = messagesList.scrollHeight;
}

function connectWebSocket() {
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  socket = new WebSocket(`${protocol}//${window.location.host}/ws`);
  const status = document.querySelector("#connection-status");
  socket.addEventListener("open", () => {
    socket.send(JSON.stringify({ type: "authenticate", token }));
  });
  socket.addEventListener("close", () => {
    status.textContent = "Terputus";
    status.classList.remove("connected");
    if (token) chatError.textContent = "Koneksi chat terputus. Login kembali.";
  });
  socket.addEventListener("error", () => {
    chatError.textContent = "Tidak dapat terhubung ke server chat.";
  });
  socket.addEventListener("message", (event) => {
    try {
      handleChatEvent(JSON.parse(event.data));
    } catch {
      chatError.textContent = "Server mengirim data chat yang tidak valid.";
    }
  });
}

function handleChatEvent(event) {
  if (event.type === "authenticated") {
    const status = document.querySelector("#connection-status");
    status.textContent = "Terhubung";
    status.classList.add("connected");
    return;
  }
  if (event.error) {
    chatError.textContent = event.error;
    return;
  }
  const data = event.data;
  switch (event.type) {
    case "message":
      if (matchesSelected(data)) {
        addMessage(data);
        messagesList.scrollTop = messagesList.scrollHeight;
      } else {
        notify(data);
      }
      break;
    case "message_updated":
    case "message_deleted":
    case "read_receipt":
      if (matchesSelected(data)) {
        if (searchTerm && (data.deleted ||
            !data.content.toLowerCase().includes(searchTerm.toLowerCase()))) {
          removeMessage(data.id);
        } else {
          addMessage(data);
        }
      } else {
        removeMessage(data.id);
      }
      break;
    case "presence":
      onlineUsers = data.online_users || [];
      renderOnlineUsers();
      break;
    case "typing":
      if (matchesTypingContext(data) && data.username !== profile.username) {
        document.querySelector("#typing-status").textContent =
          `${data.username} sedang mengetik…`;
        clearTimeout(typingTimer);
        typingTimer = setTimeout(() => {
          document.querySelector("#typing-status").textContent = "";
        }, 2200);
      }
      break;
    default:
      break;
  }
}

function matchesSelected(message) {
  if (selected.kind === "direct") {
    return message.recipient &&
      ((message.username === profile.username &&
        message.recipient === selected.username) ||
       (message.username === selected.username &&
        message.recipient === profile.username));
  }
  return !message.recipient && message.room_id === selected.id;
}

function matchesTypingContext(data) {
  return selected.kind === "direct"
    ? data.to === selected.username || data.username === selected.username
    : data.room_id === selected.id && !data.to;
}

function addMessage(message) {
  messagesById.set(message.id, message);
  const oldItem = messagesList.querySelector(`[data-message-id="${CSS.escape(message.id)}"]`);
  const item = document.createElement("li");
  item.className = `message${message.deleted ? " deleted" : ""}`;
  item.dataset.messageId = message.id;

  const heading = document.createElement("div");
  heading.className = "message-heading";
  const avatar = document.createElement("span");
  avatar.className = "message-avatar";
  if (message.avatar_url) {
    const image = document.createElement("img");
    image.src = message.avatar_url;
    image.alt = "";
    avatar.append(image);
  } else {
    avatar.textContent = (message.display_name || message.username)
      .slice(0, 1)
      .toUpperCase();
  }
  const author = document.createElement("strong");
  author.textContent = message.display_name || message.username;
  const time = document.createElement("time");
  time.dateTime = new Date(Number(message.timestamp) * 1000).toISOString();
  time.textContent = new Date(Number(message.timestamp) * 1000).toLocaleTimeString();
  heading.append(avatar, author, time);
  if (message.edited && !message.deleted) {
    const edited = document.createElement("span");
    edited.className = "edited";
    edited.textContent = "(diubah)";
    heading.append(edited);
  }
  item.append(heading);

  if (message.reply_to) {
    const parent = messagesById.get(message.reply_to);
    const quote = document.createElement("div");
    quote.className = "reply-quote";
    quote.textContent = parent
      ? `Membalas ${parent.display_name || parent.username}: ${parent.content.slice(0, 100)}`
      : "Membalas pesan sebelumnya";
    item.append(quote);
  }

  const content = document.createElement("p");
  content.className = "message-content";
  content.textContent = message.deleted ? "Pesan ini telah dihapus." : message.content;
  item.append(content);

  const reactions = document.createElement("div");
  reactions.className = "reactions";
  Object.entries(message.reactions || {}).forEach(([emoji, users]) => {
    const button = document.createElement("button");
    button.type = "button";
    button.dataset.action = "react";
    button.dataset.emoji = emoji;
    button.dataset.id = message.id;
    button.textContent = `${emoji} ${users.length}`;
    reactions.append(button);
  });
  ["👍", "❤️", "😂"].forEach((emoji) => {
    const button = document.createElement("button");
    button.type = "button";
    button.dataset.action = "react";
    button.dataset.emoji = emoji;
    button.dataset.id = message.id;
    button.textContent = emoji;
    button.setAttribute("aria-label", `Beri reaksi ${emoji}`);
    reactions.append(button);
  });
  if (!message.deleted) item.append(reactions);

  const actions = document.createElement("div");
  actions.className = "message-actions";
  if (!message.deleted) {
    addAction(actions, "Balas", "reply", message.id);
  }
  if (message.username === profile.username && !message.deleted) {
    addAction(actions, "Edit", "edit", message.id);
    addAction(actions, "Hapus", "delete", message.id);
  }
  item.append(actions);

  const readers = (message.read_by || []).filter((name) => name !== message.username);
  if (readers.length) {
    const receipt = document.createElement("span");
    receipt.className = "read-receipt";
    receipt.textContent = `Dibaca oleh ${readers.join(", ")}`;
    item.append(receipt);
  }

  if (oldItem) oldItem.replaceWith(item);
  else messagesList.append(item);
}

function addAction(parent, label, action, id) {
  const button = document.createElement("button");
  button.type = "button";
  button.dataset.action = action;
  button.dataset.id = id;
  button.textContent = label;
  parent.append(button);
}

function removeMessage(id) {
  messagesById.delete(id);
  messagesList.querySelector(`[data-message-id="${CSS.escape(id)}"]`)?.remove();
}

function renderOnlineUsers() {
  onlineList.replaceChildren();
  onlineUsers.forEach((username) => {
    const item = document.createElement("li");
    item.textContent = username;
    onlineList.append(item);
  });
}

function updateInviteControl() {
  const form = document.querySelector("#invite-form");
  const activeRoom = rooms.find((room) =>
    selected.kind === "room" && room.id === selected.id
  );
  form.classList.toggle(
    "hidden",
    !activeRoom || activeRoom.created_by !== profile?.username,
  );
}

function updateReplyContext() {
  const context = document.querySelector("#reply-context");
  if (!replyTo) {
    context.classList.add("hidden");
    context.replaceChildren();
    return;
  }
  const message = messagesById.get(replyTo);
  context.textContent = `Membalas ${message?.display_name || message?.username || "pesan"}: ${message?.content || ""}`;
  const cancel = document.createElement("button");
  cancel.type = "button";
  cancel.className = "secondary";
  cancel.textContent = "Batal";
  cancel.addEventListener("click", () => {
    replyTo = null;
    updateReplyContext();
  });
  context.append(" ", cancel);
  context.classList.remove("hidden");
}

async function notify(message) {
  if (notificationEnabled && document.hidden &&
      "Notification" in window && Notification.permission === "granted" &&
      message.username !== profile.username) {
    const notification = new Notification(
      message.display_name || message.username,
      { body: message.content.slice(0, 160) },
    );
    notification.onclick = () => window.focus();
  }
}

authForm.addEventListener("submit", (event) => {
  event.preventDefault();
  authenticate("login");
});

document.querySelector("#register-button").addEventListener("click", () => {
  authenticate("register");
});

roomList.addEventListener("click", (event) => {
  const button = event.target.closest("[data-room-id]");
  if (!button) return;
  const room = rooms.find((item) => item.id === button.dataset.roomId);
  if (room) openRoom(room.id, room.name);
});

document.querySelector("#create-room-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const nameInput = document.querySelector("#room-name");
  try {
    const room = await apiRequest("/api/rooms", {
      method: "POST",
      body: JSON.stringify({
        name: nameInput.value,
        is_private: document.querySelector("#room-private").checked,
      }),
    });
    nameInput.value = "";
    document.querySelector("#room-private").checked = false;
    await loadRooms();
    await openRoom(room.id, room.name);
    sidebarError.textContent = "";
  } catch (error) {
    sidebarError.textContent = error.message;
  }
});

document.querySelector("#invite-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const username = document.querySelector("#invite-username").value.trim();
  try {
    await apiRequest(`/api/rooms/${encodeURIComponent(selected.id)}/invite`, {
      method: "POST",
      body: JSON.stringify({ username }),
    });
    document.querySelector("#invite-username").value = "";
    sidebarError.textContent = `Undangan dikirim ke ${username}.`;
  } catch (error) {
    sidebarError.textContent = error.message;
  }
});

document.querySelector("#dm-form").addEventListener("submit", (event) => {
  event.preventDefault();
  openDirectMessage(document.querySelector("#dm-username").value.trim());
});

document.querySelector("#profile-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  try {
    profile = await apiRequest("/api/profile", {
      method: "PATCH",
      body: JSON.stringify({
        display_name: document.querySelector("#display-name").value,
        avatar_url: document.querySelector("#avatar-url").value || null,
      }),
    });
    showProfile();
    sidebarError.textContent = "Profil berhasil disimpan.";
  } catch (error) {
    sidebarError.textContent = error.message;
  }
});

document.querySelector("#search-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  searchTerm = document.querySelector("#search-input").value.trim();
  try {
    await loadMessages();
    chatError.textContent = "";
  } catch (error) {
    chatError.textContent = error.message;
  }
});

document.querySelector("#clear-search").addEventListener("click", async () => {
  searchTerm = "";
  document.querySelector("#search-input").value = "";
  try {
    await loadMessages();
    chatError.textContent = "";
  } catch (error) {
    chatError.textContent = error.message;
  }
});

messagesList.addEventListener("click", async (event) => {
  const button = event.target.closest("[data-action]");
  if (!button) return;
  const { action, id } = button.dataset;
  try {
    if (action === "reply") {
      replyTo = id;
      updateReplyContext();
      messageInput.focus();
    } else if (action === "edit") {
      const message = messagesById.get(id);
      const content = window.prompt("Ubah pesan:", message?.content || "");
      if (content === null) return;
      const updated = await apiRequest(`/api/messages/${encodeURIComponent(id)}`, {
        method: "PATCH",
        body: JSON.stringify({ content }),
      });
      addMessage(updated);
    } else if (action === "delete") {
      if (!window.confirm("Hapus pesan ini?")) return;
      const updated = await apiRequest(`/api/messages/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
      addMessage(updated);
    } else if (action === "react") {
      const updated = await apiRequest(
        `/api/messages/${encodeURIComponent(id)}/reactions`,
        {
          method: "POST",
          body: JSON.stringify({ emoji: button.dataset.emoji }),
        },
      );
      addMessage(updated);
    }
    chatError.textContent = "";
  } catch (error) {
    chatError.textContent = error.message;
  }
});

document.querySelector("#message-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const content = messageInput.value.trim();
  if (!content || !socket || socket.readyState !== WebSocket.OPEN) {
    chatError.textContent = "Koneksi belum siap. Coba lagi sebentar.";
    return;
  }
  const message = { type: "send_message", content };
  if (selected.kind === "room") message.room_id = selected.id;
  else message.to = selected.username;
  if (replyTo) message.reply_to = replyTo;
  socket.send(JSON.stringify(message));
  messageInput.value = "";
  replyTo = null;
  updateReplyContext();
  chatError.textContent = "";
});

messageInput.addEventListener("input", () => {
  if (!socket || socket.readyState !== WebSocket.OPEN) return;
  const now = Date.now();
  if (now - lastTypingAt < 1000) return;
  lastTypingAt = now;
  const typing = { type: "typing" };
  if (selected.kind === "room") typing.room_id = selected.id;
  else typing.to = selected.username;
  socket.send(JSON.stringify(typing));
});

document.querySelector("#notifications-button").addEventListener("click", async (event) => {
  if (!("Notification" in window)) {
    sidebarError.textContent = "Browser ini tidak mendukung notifikasi.";
    return;
  }
  const permission = await Notification.requestPermission();
  notificationEnabled = permission === "granted";
  event.currentTarget.textContent = notificationEnabled
    ? "Notifikasi aktif"
    : "Aktifkan notifikasi";
  sidebarError.textContent = notificationEnabled
    ? ""
    : "Izin notifikasi belum diberikan.";
});

document.querySelector("#logout-button").addEventListener("click", async () => {
  let logoutError = "";
  try {
    await apiRequest("/api/logout", { method: "POST" });
  } catch (error) {
    logoutError = ` Server tidak dapat mencabut sesi: ${error.message}`;
  }
  token = null;
  profile = null;
  if (socket) socket.close();
  socket = null;
  messagesById.clear();
  messagesList.replaceChildren();
  chatPanel.classList.add("hidden");
  authPanel.classList.remove("hidden");
  authForm.reset();
  authError.textContent = logoutError;
  document.querySelector("#connection-status").textContent = "Keluar";
});
