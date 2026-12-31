<p align="center">
  <img src="public/app-logo.png" alt="SSH Tunnel Logo" width="112" height="112" />
</p>

<h1 align="center">SSH Tunnel</h1>

<p align="center">
  Desktop client ringan untuk manajemen SSH tunnel yang berfokus langsung pada file <code>~/.ssh/config</code>.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Tauri-v2-FFC131?style=flat-square&logo=tauri&logoColor=black" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/React-TypeScript-61DAFB?style=flat-square&logo=react&logoColor=black" alt="React TypeScript" />
  <img src="https://img.shields.io/badge/Backend-Rust-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Rust" />
  <img src="https://img.shields.io/badge/Platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey?style=flat-square" alt="Platform" />
</p>

---

## Fitur Utama

* **Safe `~/.ssh/config` Editor**: Parser & writer yang menjaga komentar, indentasi, dan block `Host *`, dilengkapi *diff preview*, auto-backup (retensi 5 versi), atomic write (`700`/`600`), dan deteksi perubahan eksternal.
* **Tunnel Runner & Auth Popup**: Menjalankan `ssh -N` sistem dengan pemantauan PID/status/port real-time, log `stderr`, serta popup password/passphrase/host-key (`SSH_ASKPASS`).
* **Port Recommendation & Collision Inspector**: Rekomendasi port lokal kosong berdasarkan preset layanan (`postgres`, `mysql`, `redis`, `mongo`, `http`, `socks`) dan deteksi proses pemilik port (`lsof`).
* **Auto-Reconnect & Group Batch**: Reconnect otomatis dengan *exponential backoff* dan tombol *Connect/Disconnect Group*.
* **System Tray & Launch at Login**: Quick-toggle tunnel favorit dari Menu Bar dan opsi autostart macOS (`LaunchAgents`).
* **SSH Key & `Include` Support**: Cek status key di `ssh-agent` (`ssh-add -l`) dan dukungan membaca host dari direktif `Include` (read-only).

---

## Prerequisites

* **Node.js** (v20+ / LTS) & **npm**
* **Rust & Cargo** (`rustup`)
* **OpenSSH** (`ssh`, `ssh-add`, `ssh-keygen`)
* **Platform dependencies**:
  * **macOS**: Xcode Command Line Tools (`xcode-select --install`)
  * **Linux (Ubuntu/Debian)**:
    ```bash
    sudo apt-get update && sudo apt-get install -y \
      libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libssl-dev
    ```
  * **Windows**: Microsoft C++ Build Tools & WebView2

Pastikan permission folder/file SSH Anda aman:

```bash
chmod 700 ~/.ssh && chmod 600 ~/.ssh/config
```

---

## Setup Development

1. Install dependencies frontend:
   ```bash
   npm install
   ```
2. Jalankan aplikasi dalam mode development:
   ```bash
   npm run tauri dev
   ```
3. Menjalankan unit test backend Rust & typecheck frontend:
   ```bash
   cargo test --manifest-path src-tauri/Cargo.toml
   npm run build
   ```

---

## Build Lokal

Gunakan script build yang sudah disediakan agar test dan bundling berjalan otomatis:

```bash
# Build native sesuai OS saat ini
./scripts/build.sh
# atau via npm script:
npm run build:app

# Build macOS Universal Binary (Apple Silicon + Intel)
./scripts/build.sh --universal
# atau:
npm run build:universal
```

Opsi tambahan pada `./scripts/build.sh`:
* `--skip-tests` — lewati `cargo test` sebelum build
* `--debug` — buat bundle mode debug

Hasil installer akan tersimpan di `src-tauri/target/release/bundle/` (atau `src-tauri/target/universal-apple-darwin/release/bundle/` untuk Universal macOS).

---

## Release

### 1. Release Lokal (macOS via GitHub CLI `gh`)

```bash
# Bump versi, test, build .dmg, commit, tag, push, dan buat GitHub Release
./scripts/release.sh 0.1.0

# Dengan Universal Binary & status Draft
./scripts/release.sh 0.1.0 --universal --draft

# Jika tag sudah dibuat sebelumnya
./scripts/release.sh 0.1.0 --existing-tag
```

### 2. Release Otomatis (GitHub Actions)

Workflow di [release.yml](.github/workflows/release.yml) otomatis mem-build **macOS Universal**, **Linux x64**, dan **Windows x64** lalu mengunggah hasilnya sebagai Draft Release saat Anda push tag `v*`:

```bash
git tag v0.1.0
git push origin v0.1.0
```
