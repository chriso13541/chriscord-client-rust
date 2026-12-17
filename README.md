# chriscord-client-rust

A native desktop client for Chriscord servers, in Rust. No web view and no
JavaScript: the window is drawn directly, to the Go client's measurements.

It works with existing servers and uses the Go client's files (`~/.config/chriscord`),
so your accounts, servers and everything remembered about people's keys are there.

![The client](docs/screenshot.png)

It's a separate program from the Go client: its own name (`chriscord-rust`), icon, window
and start-up entry, and a small RUST by the logo so you can tell which one you're in.

**Text chat, voice calls, cameras and screen sharing are in.**
[docs/PARITY.md](docs/PARITY.md) lists what's in and what isn't.

It draws with the processor, so it needs no graphics card or driver, and it draws the same
pixels on every system: it brings its own fonts, emoji and icons.

## Building

Needs Rust 1.92+ and a C compiler (for the crypto library, aws-lc, and RNNoise, which is in
`rnnoise/`). Cargo fetches the rest.

    cargo build --release
    ./target/release/chriscord-rust

On Linux the window needs libX11, libXcursor, libXi, libxkbcommon and libxkbcommon-x11,
which desktops have. Calls need
PulseAudio or PipeWire (with pipewire-pulse) running, and nothing installed to build. On Wayland it runs through XWayland; `--features wayland` adds speaking
Wayland itself, with `CHRISCORD_WAYLAND=1` (files can't be dropped on it there).

Optional, and only that feature is missing without them: GTK 3, `zenity` or `kdialog` to choose
files; Enchant 2 and a dictionary for spelling; `pw-play`, `paplay`
or `aplay` for sounds; a keyring (GNOME Keyring, KWallet) to keep "Keep me signed in" in.

FFmpeg, for playing and converting videos, is built into the app from `ffmpeg/` on 64-bit Windows and
Linux. It's there ready made; `ffmpeg/build-ffmpeg.sh` makes it again. It's under the GPL: the
licence and where its source is are beside it.

**Windows** builds and has been run under Wine, where its window is pixel for pixel the Linux
one; it hasn't been tried on a real Windows machine. **macOS** has the code it needs but has
never been compiled. Neither finds games or checks spelling yet.

## Trying it safely

Don't run it at the same time as the Go client on the same folder: each saves what it
knows about keys and member lists, and the last one to save wins. To try it on a copy:

    cp -r ~/.config/chriscord /tmp/chriscord-try
    CHRISCORD_CONFIG=/tmp/chriscord-try ./target/release/chriscord-rust

Or against a pretend server with pretend people (needs Python's `cryptography`, 47+):

    python3 tools/devserver.py          # then add the server localhost:7071

It has pictures, pins, stickers, a pretend plugin and 1,200 old messages to search.
`--pictures FOLDER` has bob post what's in there (GIFs, say). `--theme` gives it a look of its own, `--member` gives you only the usual permissions.

## How it's put together

    src/session.rs   the engine: connection, keys, messages (its own thread, no drawing)
    src/roster.rs    the signed member list; the same rules as the Go client's roster.go
    src/e2ee.rs      message, key-box and file formats
    src/files.rs     sending and fetching files, encrypted as they go
    src/pins.rs      what's remembered about people's keys
    src/crypto/      aws-lc, and RustCrypto's Argon2id, ML-KEM-768 and ML-DSA-65
    src/net/         TLS (rustls) with certificate pinning, HTTP, WebSocket
    src/prefs.rs     where settings are kept, and which file each is in
    src/cloud.rs     the chriscord.app account: signing in, syncing, changing it
    src/remember.rs  "Keep me signed in": the same saved sign-in as the Go client's
    src/session/voice.rs  calls: joining, who's in them, getting one back after a drop
    src/session/list.rs   running the signed member list: approvals, invites, starting one
    src/player/      videos and sound in chat: FFmpeg, and the server it reads them from
    src/call/        their sound and pictures: crypt.rs (keys and sealed frames), rtc.rs (WebRTC, by str0m),
                     audio.rs (volumes, speech detection, smooth playback), codec.rs (Opus and
                     RNNoise), sound.rs (microphone and speakers), frames.rs (packets into
                     pictures), video.rs (cameras and screens: opening and decoding them),
                     camera.rs (yours)
    src/share/       sharing your screen: linux.rs, portal.rs (Wayland), windows.rs, echo.rs (leaving
                     the call out of its sound); capture/ has the C they use
    src/lanes.rs     encrypted connections to plugins
    src/official.rs  whether a server runs an official version (assets/server-commits.txt)
    src/once.rs      one copy at a time; ui/tray.rs: the icon by the clock
    src/pdf.rs       PDFs, drawn by a second copy of this program; outbox.rs: messages waiting on files
    src/search.rs    reading a search, and matching messages to it; preview.rs: link previews
    src/bots.rs      making bots; games.rs: "Playing …"
    src/ui/          gfx.rs draws, win.rs is the window, the rest is the app:
                     signin.rs, chat.rs, suggest.rs (@, : and / while typing), results.rs
                     (search and pins), profile.rs, server.rs (banner and card),
                     plugins.rs, popups.rs (downloads, stickers,
                     status, the picture viewer), menu.rs, settings.rs, motion.rs (fades and movement),
                     moving.rs (GIFs), list.rs (the member list and invites),
                     calls.rs (the call bar and who's talking), stage.rs (cameras and
                     screens), share.rs (sharing yours), camera.rs (yours, and its settings), keys.rs (keybinds)
    vendor/str0m/    str0m with one number changed; its README says why

`call/crypt.rs`, `roster.rs`, `e2ee.rs`, `pins.rs`, `cloud.rs`, `lanes.rs`, `remember.rs` and `bots.rs` have to stay in step with the Go
client. Settings the two share are in the Go client's files; ones it keeps inside its web
page (audio devices, keybinds, per-person volume, auto-join) are in `chriscord_rust.json`.

## Tests

    cargo test --release
    python3 tools/check_crypto.py                        # against OpenSSL's, both ways
    python3 tools/test_engine.py                         # the engine against the dev server
    tools/server-commits.sh                              # the official server versions, before a release
    tools/gocheck/run.sh ../chriscord-client-go          # against the Go client's own code
    tools/gocheck/cloud/run.sh ../chriscord-client-go    # online accounts, made and used by each

`CHRISCORD_TIMING=1` prints how long each frame took; `CHRISCORD_SHOT=x.png` saves each one, with
what can be clicked where, which `tools/press.py` uses to work the window from a script.
