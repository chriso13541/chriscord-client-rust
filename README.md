# chriscord-client-rust

A native desktop client for Chriscord servers, in Rust. No web view and no
JavaScript: the window is drawn directly, to the Go client's measurements.

It works with existing servers and uses the Go client's files (`~/.config/chriscord`),
so your accounts, servers and everything remembered about people's keys are there.

![The client](docs/screenshot.png)

It's a separate program from the Go client: its own name (`chriscord-rust`), icon, window
and start-up entry, and a small RUST by the logo so you can tell which one you're in.

**This is an early version: text chat, files, emoji, menus and settings work, voice doesn't yet.**
[docs/PARITY.md](docs/PARITY.md) lists what's in and what isn't.

## Building (Linux)

Needs Rust 1.87+ and a C linker. There are no crates to download. It links the system's
OpenSSL 3, X11, Cairo, Pango, GDK-PixBuf and Fontconfig, which any GTK desktop has:

    Ubuntu:  sudo apt install build-essential libssl3 libpangocairo-1.0-0 libgdk-pixbuf-2.0-0
    Fedora:  sudo dnf install gcc openssl-libs pango gdk-pixbuf2
    Gentoo:  x11-libs/pango and x11-libs/cairo with USE=X, x11-libs/gdk-pixbuf, dev-libs/openssl

The button for choosing files uses GTK 3 if it's there, or else `zenity` or `kdialog`;
WebP pictures need libwebp, spell checking needs Enchant 2 and a dictionary, converting
videos needs `ffmpeg`, and sounds need `pw-play`, `paplay` or `aplay`. Without one of these
only that feature is missing; none is needed to build.

    cargo build --release
    ./target/release/chriscord-rust

With OpenSSL 3.5 or newer, connections also use the quantum-safe key exchange
(X25519MLKEM768). With an older one it says so when it connects and uses X25519; messages
are end-to-end encrypted with the hybrid scheme either way.

## Trying it safely

Don't run it at the same time as the Go client on the same folder: each saves what it
knows about keys and member lists, and the last one to save wins. To try it on a copy:

    cp -r ~/.config/chriscord /tmp/chriscord-try
    CHRISCORD_CONFIG=/tmp/chriscord-try ./target/release/chriscord-rust

Or against a pretend server with pretend people (needs Python's `cryptography`, 47+):

    python3 tools/devserver.py          # then add the server localhost:7071

`--theme` gives it a look of its own, `--member` gives you only the usual permissions.

## How it's put together

    src/session.rs   the engine: connection, keys, messages (its own thread, no drawing)
    src/roster.rs    the signed member list; the same rules as the Go client's roster.go
    src/e2ee.rs      message, key-box and file formats
    src/files.rs     sending and fetching files, encrypted as they go
    src/pins.rs      what's remembered about people's keys
    src/crypto/      OpenSSL, plus Argon2id, ML-KEM-768 and ML-DSA-65
    src/net/         TLS with certificate pinning, HTTP, WebSocket
    src/prefs.rs     where settings are kept, and which file each is in
    src/cloud.rs     changing a chriscord.app account; bots.rs: making bots; games.rs: "Playing …"
    src/ui/          gfx.rs draws, x11.rs is the window, the rest is the app
                     (menu.rs: right-click menus, settings.rs: the settings pages)

`roster.rs`, `e2ee.rs`, `pins.rs`, `cloud.rs` and `bots.rs` have to stay in step with the Go
client. Settings the two share are in the Go client's files; ones it keeps inside its web
page (audio devices, keybinds, per-person volume, auto-join) are in `chriscord_rust.json`.

## Tests

    cargo test --release
    python3 tools/check_crypto.py                        # against OpenSSL's, both ways
    python3 tools/test_engine.py                         # the engine against the dev server
    tools/gocheck/run.sh ../chriscord-client-go          # against the Go client's own code

`CHRISCORD_TIMING=1` prints how long each frame took; `CHRISCORD_SHOT=x.png` saves each one.
