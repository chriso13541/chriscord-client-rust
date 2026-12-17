# What's ready for the updater

Nothing here updates itself yet. This is what an updater and installer can count on, and what's left,
compared with the Go client (`update.go`, `system.go`, `desktop_linux.go`).

## Ready

- **One copy at a time** (`src/once.rs`). Starting the program again brings the open window to the front and
  exits with 0. The lock is `chriscord_rust.lock` in the config folder; it's let go of when the program ends.
  It's separate from the Go client's, so the two can run side by side.
  A second start waits up to 4 seconds for a copy that's closing, then opens.
  `once::listen` (Linux, macOS) and `SHOW` in `ui/tray.rs` (Windows) hear a second start: they're the place
  to look for a newer build on disk, as Go's `onSecondLaunch` does.
- **Closing for real**: `App::quit` leaves the call, signs off, takes the tray icon away and exits with 0,
  whatever "Minimize to tray" says. The window's X goes through `App::to_tray` first.
- **Opening at sign-in** (`src/prefs.rs`). `prefs::launcher()` finds the launcher in the Go client's layout:

      <install>/Chriscord(.exe)      the launcher
      <install>/state.json
      <install>/app/<this program>

  and the sign-in entry then starts that instead of this program. The entry is called `Chriscord Rust` on
  Windows and `chriscord-rust.desktop` on Linux.
- **Options**: `--startup` (opened at sign-in, so "Start minimized" counts), `--remove-startup` (for an
  uninstaller: takes the sign-in entry out and exits), `--version`.
- **The Windows program has its icon** (`assets/windows.rc`, put in by `build.rs`).

## Left to do

- The watcher: the first check a minute after starting, then hourly, with the ETag; `state.json` again after a
  second start. The address is `https://chriscord.app/dl/client/<channel>/latest.json`, or `CHRISCORD_UPDATE_URL`.
- **Its own place in that manifest.** It names builds by system (`windows-amd64`, `linux-amd64`), and those
  are the Go client's. Published under the same names, this would replace it for everyone on that channel.
- The green arrow in the title bar, and Updates in Settings › About.
- Restart to update: start the launcher with `--wait-pid <this one's>`, then `App::quit`.
- The launcher passing `--startup` on. It isn't given it now, as it might not take an option it doesn't know.
  Without it, Windows still works it out from how long ago the desktop started; Linux can't, so there
  "Start minimized" has no effect through a launcher.
- Linux: the app menu entry and icon (`desktop_linux.go`), under a name of its own.
- The version: `Cargo.toml` says 0.1.0, and About shows that.
