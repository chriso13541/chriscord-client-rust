# What's in, next to the Go client

## Works

- Accounts: create, unlock, switch, import from an account key; signing in with a chriscord.app
  account (with the email step on a new computer) or its recovery key; putting an account online;
  syncing profile, appearance and servers; "Keep me signed in", shared with the Go client
- Servers: add by address or invite link (signed invites too), connect, remove, the server rail
  with icons, reconnecting by itself
- TLS with the same certificate pinning, join v2, never falling back to plain HTTP
- The signed member list: checked in full, with the same refusals and warnings
- Encrypted text: reading, sending, new keys when someone loses access, sharing keys with
  newcomers, message signatures (forged and unsigned ones are marked)
- Messages: history and scrolling back, replies, editing, deleting, picking out and copying text, over several messages too,
  links, links to messages, reactions, stickers, link previews (made here, carried encrypted),
  imported history, system lines, plugins' notices
- While typing: @members, `:emoji`, and plugins' commands (`/music play …`) coloured and
  checked as you go, with what each argument is for; mentions lit up
- Plugins: their buttons, panels and answers, pinning and blocking; encrypted connections to them
- Search, with from:, has:, in:, date:, before: and after:, suggestions, and jumping to what's
  found; pinned messages; reading an old part of a channel and back to the present
- Text and code files in the chat: their first lines, in colour, to expand, copy or open whole;
  Markdown as it's meant to look or as its text. Nothing in one is fetched or run by looking at it
- PDFs: the first page in the chat, and a viewer (pages, fit to width or height, zoom, the same keys)
- A paste of over 500 characters is offered as a .txt file; Up and Down go through what you've sent
- Messages waiting on their files, at the bottom of the chat: kept in the Go client's own outbox until
  they're sent, so changing servers or closing the app doesn't lose them, with Retry
- Going back to a server shows it as you left it at once, and one that can't be reached leaves the one
  on screen alone. Servers dragged into order; panels made wider or narrower
- Pictures: sharp at any size, spoilers (one you've opened stays open), linked pictures, and a viewer with zooming, dragging,
  saving and copying. Saving files, with the downloads list
- GIFs, animated WebP and animated PNG, of any length: in the chat, the viewer, stickers, a
  server's emoji, banners and profile pictures. In the chat they go round five times and then
  rest until you point at them, as in the Go client. Someone's picture plays in their card, and
  when you point at it by a message or in the member list
- Animations: a picture flies out of the chat into the viewer and back, the search box grows
  and shrinks, side panels slide, and dialogs, menus, settings and screens fade. Appearance has
  a switch for it
- Videos and sound playing in the chat: skipping, volume, fullscreen, and the same keys (Space or
  K, ← →, J L, M, F). FFmpeg, which comes with the app, decodes them (see below)
- Who's behind a reaction, when it's pointed at; past fourteen of them the rest fold away
- The connection: how quickly the server answers (now, lately, how steady, how many lost), and
  what encrypts it, from the shield beside your name
- Sending files: the + button, drag and drop, pasting; several at once, with progress, spoilers,
  retrying and the server's size limit. Encrypted here, names only in the message
- The emoji picker with search and recents, a server's own emoji, the sticker picker
- Members: online, away, invisible, games, custom statuses (and setting yours), nicknames
- The server rail, and putting it away
- The server's banner (animated too) and its card: what it's about, its owner, its version
- Profile cards: banner, colour, bio with links, what they're doing, their key and what
  chriscord.app says about it, imported people, your status and server nickname
- Unread channels and mention counts, a mention sound and its mute per server, typing, who's in
  each voice channel
- Voice calls, end-to-end encrypted, with people on either client: joining, moving and leaving;
  mute and deafen; who's talking (and who already was when you came in); noise suppression (RNNoise), automatic volume and speech
  detection; input and output volume and devices, live; each person's volume, or muting them just for
  you; push to talk and the other keybinds from any window; a mic test; getting the call back
  after a drop; the code to compare. Keybinds don't work on macOS, and on Wayland only while an
  XWayland window (this one, say) is in front
- Watching other people's cameras and shared screens, from either client: tiles above the messages
  or the call on its own page, one large or several side by side, fullscreen, each stream's volume,
  LIVE by who's sharing, and the most you want sent from Settings › Screen Sharing. Not while another
  server's on screen (a stream's sound goes on)
- Your own camera: which one, its size, rate and encoder, with a preview and what each computer can
  do; seen as in a mirror; a button, a keybind and sounds; figures on the tiles if you want them.
  Changing a setting goes over to it at once. It stays on through a dropped connection
- Saved servers of each account's own (`accounts/<fingerprint>/servers.json`); the old shared list is
  deleted, as the Go client does
- Leaving a server for good, and who's left it
- Sharing your screen or one window, with its sound: a picker with thumbnails, size and rate, changed
  or swapped while it goes on; a smaller second version for whoever wants less; who's watching; a
  preview; a warning when a shared window is behind others or minimised. Nobody hears themselves back.
  It stays on through a dropped connection
- Staying in a call while another server's on screen (or the server list): its connection is kept,
  the bar says where the call is and goes back to it, and what was said there meanwhile is kept
- The signed member list: setting one up, approving, proposing and turning down changes, where the
  server and the list disagree, managers, how many approvals it takes, quantum-safe signatures only,
  trusting one that was started over, its history; invite links, signed into it
- Server Settings, for whoever's roles allow it: its name, description, pictures and where joining is
  announced; categories and channels, and who sees the private ones. Channels and categories are dragged
  into order in the sidebar. With a chriscord-server that has it (December 2026), also what the Go client
  leaves to the admin panel: the server's look, what its files take up and, for the owner's own account,
  the upload limit and linking people whose messages came over from Discord
- Whether a server runs an official, current version, told from a list that comes with the app
  (`tools/server-commits.sh` brings it up to date; run it before a release)
- Closing to the tray, on Linux too (which the Go client can't); opening at sign-in, minimised if asked;
  opening where the window was last; and one copy at a time: starting another brings this one to the front
- Right-click menus, and what they lead to: pinning, nicknames, kicking and banning, channels and
  categories, server mute, deafen and moving people, emoji, several files as one .zip, auto-join
- Settings, all eleven pages. Themes, background pictures and servers' own themes; spell
  checking; bots; converting videos before sending; "Playing …"; starting at sign-in
- Zoom (Ctrl + − 0), smooth scrolling, its own title bar, HiDPI

## Not yet

- Managing emoji and stickers, roles' colours and groups, adding a bot
- Exporting an account, a picture when making one
- Searching the Go client's copy of the history: this client asks the server each time
- Online accounts: changes from other computers come every five minutes rather than at once, and
  the directory's public log isn't checked (the names and keys in it are)
- The plugin clock warning, the updater (`docs/UPDATER.md` says what's ready for it), an entry in Linux's app menu

For those, use the Go client; it's the same account and the same folder.

## Order that makes sense

1. Roles' colours, emoji and bots, so a server can be run from here entirely.
2. The updater (`docs/UPDATER.md`).

## Why it draws by itself, and not with GPUI

Looked at again in December 2026. GPUI sends everything through the graphics card. On Linux
that's wgpu since February 2026 ([zed #46758](https://github.com/zed-industries/zed/pull/46758)), and
[Zed's own page](https://zed.dev/docs/linux) says it needs a GPU that Vulkan works with. Older
computers are the ones where that's missing or half there; then a software driver draws
instead. Measured here on a computer without a graphics card (two cores, 1280×800, gpui 0.3.0
from crates.io, Mesa's software driver), each number being that program's own use:

|                                    | gpui, 30 lines of text | this client, in a chat |
|------------------------------------|------------------------|------------------------|
| memory of its own                  | about 125 MB           | 28–60 MB, by how many pictures are open |
| processor time for each frame      | 13 ms                  | under 4 ms, scrolling  |

With a good card gpui would win on frames, but a chat window only has to keep up with the
screen. There's work on drawing GPUI with the CPU
([zed #63936](https://github.com/zed-industries/zed/pull/63936)); it was an unmerged pull request, X11
only, when this was written. If that lands it's worth another look.

So: `winit` makes the window and `softbuffer` puts the pixels in it, on every system. Between
them `gfx.rs` draws shapes (zeno), text (cosmic-text, with Inter, OpenMoji and JetBrains Mono built in) and
pictures (resized once with Lanczos, then copied pixel for pixel). Nothing's drawn unless
something changed. The Windows build's window, run under Wine, matches the Linux one exactly
but for the clock times, which are in each one's own time zone.

## How it moves without a graphics card

`motion.rs` looks at what's open before each frame (screen, dialog, menu, panel). When that's
changed, it keeps the window's last picture and mixes it with the new ones for 90–170 ms, so
nothing that's drawn has to know about fading. The viewer's picture and the search box are
drawn where they've got to. Frames are only made while something moves.

A picture that's changing size is drawn from a copy of about the right size with a quick
scaler (3 ms for 900 × 680), then once with the careful one when it stops. Pictures are
unpacked on a thread of their own, and each GIF's frames on another, two ahead (`moving.rs`),
so a long one takes no more memory than its file and a few frames.

Drawing is never faster than the screen: input that comes quicker (a touchpad's, every few
ms) is added up, and each frame moves as far as that's got to. On Windows each frame waits for
the desktop's. The background picture with the panels' tints on it is drawn once and copied,
message layouts are kept after they've scrolled away, and a page of older messages is measured
over several frames. Scrolling over a background picture, on two cores without a graphics
card: 6 ms a frame at 1920 × 1080, 9 at 2560 × 1440, 18 to 20 at 3840 × 2160.

## How PDFs are drawn

By [hayro](https://github.com/LaurenzV/hayro), which is all Rust, in another process: the app runs itself
with `--draw-pdf`, hands it the file and asks for pages (`src/pdf.rs`). It's ended if a page takes more
than 25 seconds and, on Linux, can't have more than 3 GB. So a PDF made to crash or hang whatever opens it
ends that, and the chat says it couldn't be shown. Links, forms and scripts do nothing. A page takes
about 20 ms, and the process some 20 MB, gone when the viewer's closed. Zoomed far in, only the part on
screen is drawn. Chinese, Japanese and Korean fonts that a PDF names without having inside are stood in for by
the computer's own (`stand_in`): one known by name, or any that has the characters; on a computer with none, those characters are left out. That first page takes
about 0.2 to 0.7 s and the process up to 170 MB, for the fonts.

## How videos play

`src/player/` runs one FFmpeg for what's playing. It reads the file from a small server in the app
(127.0.0.1, a random port and a random word in the address), which fetches the parts it asks for and
decrypts them on the way: nothing's fetched whole and nothing decrypted touches the disk. It gives
back pictures at the size they're shown, and sound over a connection of its own. The sound is the
clock. Pausing stops FFmpeg; skipping starts another. Only its part of the window is drawn again for
each picture. It may only open a list of ordinary formats, so a playlist dressed up as a video can't
have it fetch from elsewhere.

On two cores without a graphics card: 4 % of one for the app and 4 % for FFmpeg with a 640 × 360
video in the chat; 5 and 31 for one of 1920 × 1080 at 60 a second, 27 and 52 for that in fullscreen
at 1280 × 800.

The FFmpeg comes inside the app (`ffmpeg/`, 4 MB of it), and is unpacked into the cache folder the
first time it's needed. It's made by the Go client's recipe, so it has the same capture and
encoders for webcams and screen sharing, and on Windows also what playing needs: reading `http`,
and writing `rawvideo` and `pcm_s16le`. An `ffmpeg` put beside the app is used instead of it, and the one on
the PATH if neither's there. The same one converts videos before they're sent.

## How cameras and screens are watched

`src/call/frames.rs` puts packets together into pictures, `video.rs` opens them, has one FFmpeg per
stream decode them and brings them to the size they're shown at, and `ui/stage.rs` draws the tiles:
only the ones with a new picture, not the window. A shared screen's sound and pictures carry the
same clock; whichever's early waits for the other.

Lost packets are asked for again, and a picture waits up to 250 ms for its own before a keyframe is
asked for instead. That needed three things. The server must read what viewers send back, and take
packets more than 64 behind the newest (both in chriscord-server from December 2026). str0m had a
limit like that too: see `vendor/str0m/README.md`. With a 1080p60 screen and 1 packet in 100 lost,
that's 60 pictures a second where it was 8; with 5 in 100, about 57. Against an older server, losing
packets still means a still picture until the next keyframe.

On two cores without a graphics card, a 1080p60 screen and a camera in the chat take about 40 % of
one for the app and 32 % for FFmpeg; a 360p30 screen 19 and 2.

## How your camera's sent

`src/call/camera.rs` is the Go client's `capture.go`: one FFmpeg opens the camera (V4L2 or
DirectShow) in a size it says it has, and encodes it with NVENC, Quick Sync, Media Foundation or
x264, whichever works, with the same settings. Each picture's sealed and sent, and also decoded by a
second FFmpeg for your own tile, unless that's turned off or out of sight. FFmpeg can't be asked for a
keyframe, so there's one every two seconds: that's the longest someone waits for a first picture.

On two cores without a graphics card, a 1280 × 720 camera at 30 takes about 29 % of one for both
FFmpegs and 26 % for the app with its tile showing.

## How your screen's shared

`src/share/` is the Go client's way of it, with its C (`capture/`). FFmpeg takes the picture
and encodes it, like the camera's:

- Windows: `ddagrab` for a screen and `gfxcapture` for a window. Where those don't work, GDI, with the
  pictures handed to FFmpeg through a pipe
- Linux on X11: `x11grab`
- Linux on Wayland: the desktop's own dialog (the ScreenCast portal), read from PipeWire, through a pipe.
  The desktop's asked for half as many pictures again as are sent, at most: otherwise it copies one off the
  graphics card for every refresh of the screen, which a game pays for

What goes through a pipe is scaled and made NV12 first (`capture/nv12.c`), which is what encoders work in:
190 MB a second at 1080p60, where the Go client's BGRA is 500. On Wayland it's read straight from PipeWire's
own buffers. Each job has a thread: `share-feed` scales and sends to FFmpeg, `share` takes what it's
encoded, `share-sound` the sound and `share-low` looks after the smaller version. On two cores, at 60
pictures a second, the app takes (in % of one core, and what it took done the Go client's way):

| | Now | Before |
|---|---|---|
| A 1080p screen | 33 | 39 |
| A 1440p one at 1080p | 50 | 77 |

Leaving the pictures on the graphics card would save the rest, but FFmpeg can't be handed them by another
program: the app would have to do NVENC's and VA-API's encoding itself.

The smaller version is a second FFmpeg that only runs while someone wants it. The sound is everything
the computer plays but this app: on Windows by leaving the app's process out, on Linux by taking the
call's own sound back out of it (`echo.rs`). When the screen's taken away for a moment (a game going full
screen, a new resolution) it starts again by itself, the same way as before: while a game has the screen,
Desktop Duplication can be refused for a moment, and `gfxcapture` would start but stand
still. And a minimised window on X11, which can't be read, is waited for.

Where the app has the pictures itself (Wayland, and Windows' GDI), your own preview shows those, at the size
they're sent but without what the bitrate costs them, and nothing's decoded (`Fresh` in `call/video.rs`).
Elsewhere only FFmpeg has them, so the preview is the stream as it's sent. It goes on while you're in
another app, at up to 30 pictures a second there to leave a game the graphics card; hidden, it costs
nothing. Shown again after being hidden, it starts from the last keyframe kept, so at once. Nothing's
decoded while the window's minimised, where the system says so.

On two cores without a graphics card, a 1080p60 screen takes about 8 % of one for the app and 90 % for
FFmpeg with x264; 480p30 takes 7 and 21. A graphics card that can encode takes over the second part.

## Keeping it looking the same

Sizes and colours were measured in the Go client's page: `frontend/index.html` opened in
Chrome with a stand-in for `window.go`, then each element's box and style read off. Text is
set by the same font at the same sizes, so lines wrap at the same words.
