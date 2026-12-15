# What's in, next to the Go client

## Works

- Accounts: unlock existing ones, create new ones (same files), switch between them
- Servers: add, connect, remove, the server rail, reconnecting by itself
- TLS with the same certificate pinning, join v2, never falling back to plain HTTP
- The signed member list: checked in full, with the same refusals and warnings
- Encrypted text: reading, sending, new keys when someone loses access, sharing keys with
  newcomers, message signatures (forged and unsigned ones are marked)
- Messages: history and scrolling back, replies, editing, deleting, copying, links, mentions,
  adding to or taking back reactions that are there, imported history, system lines
- Pictures in chat (decrypted here), saving files, profile pictures (kept on disk)
- Sending files: the + button, drag and drop, pasting pictures and copied files; several at
  once, with progress, spoilers, retrying and the server's size limit. Sent while they're still
  uploading, messages wait their turn. Encrypted here, sizes padded, names only in the message
- The emoji picker, for messages and reactions, with search and recents, and a server's own
  emoji everywhere (animated ones show their first frame)
- Members: online, away, invisible, games and custom status text, nicknames
- Unread channels and mention counts, typing, who's in each voice channel
- Right-click menus: messages, pictures, files, links, members, people in voice channels,
  channels and categories, servers, the picker's server emoji, and every text box (with
  spelling suggestions); the … button on messages
- What they lead to: pinning, nicknames, kicking and banning, making, editing and deleting
  channels and categories, server mute, deafen and moving people, renaming and deleting emoji,
  several files as one .zip, reading a text file here, auto-join
- Profile cards; your own picture, banner, bio, colour and nickname, sent to servers that ask
- Settings, all eleven pages. Themes, background pictures and servers' own themes; spell
  checking; bots; converting videos before sending; "Playing …"; downloads; starting at sign-in
- A sound when you're mentioned
- Zoom (Ctrl + − 0), its own title bar, HiDPI

## Not yet

Buttons for these are there, so the layout matches, and say so when clicked.

- **Voice, camera and screen sharing.** Their settings are there and saved, and say they're
  waiting for this. So do the volume and mute in the menu for people in voice. With calls come
  the menus for call tiles, the screen share and noise buttons, and a call's encryption
- Stickers, and `:name` suggestions while typing (a full `:name:` of a server's own does work)
- Search, the list of pinned messages, the downloads list, notification settings

And with no button yet:

- "Keep me signed in", importing and exporting an account
- Putting an account online at chriscord.app, and syncing it. (Changing one that's online is in:
  username, email, password, recovery key, computers, deleting.) The Go client syncs what's
  changed here the next time it runs
- The windows for managing a server's emoji and stickers
- Invite links, accepting a member list that was started over, approving changes to one
- Plugins and bots' panels, roles' colours and groups, server icons and banners, server settings
- Link previews, video and audio in chat, selecting part of a message's text
- Setting a custom status (one set in the Go client is kept)
- The plugin clock warning, the updater, the tray

For those, use the Go client; it's the same account and the same folder.

## Order that makes sense

1. Voice. `webrtc-rs` (the server uses it already) or calling the same libraries the Go client
   does; the call's key exchange is in e2ee.go and e2ee_frame.go.
2. Screen sharing and camera. Video wants the graphics card where there is one: `wgpu` for the
   video tiles alone, with the CPU as the fallback.
3. Keep me signed in, search, notifications.
4. Windows and Mac: `src/ui/x11.rs` is the only file that knows about X11. A window made with
   `winit` and filled through `softbuffer` can take its place on every system, without needing
   a graphics card; Cairo and Pango's builds for each draw the same pixels; `net/ws.rs` (poll) and
   `util.rs` (file permissions, local time) need small Windows versions too.

## Why not GPUI-CE or WGPUI

Looked at in December 2026. WGPUI (a fork of GPUI-CE, itself a fork of Zed's GPUI) draws
everything with wgpu in a winit window, so one program runs everywhere, but every window then
needs a working graphics driver and the memory that goes with it. Its own hello-world (0.3.5,
one coloured square) here, with a software driver: it stopped at start-up on X11 with OpenGL
until patched (it makes its wgpu instance without the X display; 0.4.1 still does), then used
241 MB. This client uses about 50. A real card would take some of that into its own memory;
integrated graphics, which is what older machines have, share the computer's.

## Keeping it looking the same

Sizes and colours were measured in the Go client's page: `frontend/index.html` opened in
Chrome with a stand-in for `window.go`, then each element's box and style read off. Text is
set by the same fonts at the same sizes, so lines wrap at the same words.
