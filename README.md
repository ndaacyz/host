# Ruang Chat

Chat server berbasis Rust, Axum, dan WebSocket. Jalankan dari direktori proyek:

```sh
cargo run --locked
```

Server melayani UI dan API pada port `3000`. Atur `CHAT_ADDR` untuk alamat bind dan
`CHAT_DATA_DIR` untuk folder data. Data disimpan dalam `data/users.json`,
`data/messages.json`, dan `data/rooms.json`. Akun lama dengan format
`{"username":{"password_hash":"..."}}` dan pesan lama tetap dapat dibaca; pesan
lama diberi ID dan dimasukkan ke ruang `lobby` saat server dijalankan.

## Fitur

- Registrasi/login dengan hash bcrypt, sesi berlaku 12 jam, logout yang mencabut sesi,
  dan pembatasan percobaan login per alamat koneksi.
- Ruang publik dan privat, bergabung ke ruang publik, undangan anggota ruang privat,
  serta percakapan pribadi.
- Pesan langsung, edit/hapus pesan milik sendiri, balasan, reaksi emoji, tanda baca,
  pencarian, status online, indikator mengetik, dan notifikasi browser.
- Profil dengan nama tampilan dan URL avatar.

Token WebSocket dikirim setelah koneksi terbentuk, bukan melalui URL. Koneksi tanpa
autentikasi ditutup dalam lima detik. Sesi disimpan di memori dan semua sesi berakhir
saat server dimulai ulang.

## Deployment

Server tidak menyediakan TLS sendiri. Letakkan di belakang reverse proxy HTTPS/WSS.
Contoh Caddy:

```caddy
chat.example.com {
    reverse_proxy 127.0.0.1:3000
}
```

Jalankan server hanya pada loopback agar klien tidak bisa melewati proxy:

```sh
CHAT_ADDR=127.0.0.1:3000 cargo run --release --locked
```

Untuk layanan systemd/container, arahkan stdout dan stderr ke sistem logging host.
Karena proxy akan menjadi alamat koneksi yang dilihat server, tambahkan pembatasan
login di proxy juga bila banyak klien mengakses dari balik satu proxy.

## Backup data

Hentikan server sebelum menyalin file agar ketiga file JSON berada pada satu snapshot
konsisten:

```sh
cp -a data "/backup/chat-data-$(date +%F)"
```

Pulihkan dengan menghentikan server, mengembalikan ketiga file ke folder `data/`,
lalu menjalankannya kembali. Penyimpanan JSON dan sesi dalam memori cocok untuk
instalasi kecil satu proses; jangan menjalankan beberapa instance dengan folder data
yang sama.
