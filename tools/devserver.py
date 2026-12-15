#!/usr/bin/env python3
"""A pretend Chriscord server to develop and test the client against.

It speaks the real protocol (TLS with a home-made certificate, join v2, the
signed member list, hybrid key boxes, encrypted and signed messages), with two
pretend members, alice (the owner) and bob, whose "apps" run in here too. The
crypto is written separately from the client's, on the `cryptography` package,
so the two check each other: whatever the client signs or seals is verified,
and anything wrong stops the server with an error.

    python3 tools/devserver.py [--port 7071] [--dir /tmp/chriscord-dev]

Needs: pip install cryptography (47 or later)."""
import argparse, base64, hashlib, json, os, random, re, socket, ssl, struct, sys, threading, time, traceback, uuid
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlparse
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey, MLDSA65PublicKey
from cryptography.hazmat.primitives.asymmetric.mlkem import MLKEM768PrivateKey, MLKEM768PublicKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

b64 = lambda b: base64.b64encode(b).decode()
ub64 = base64.b64decode
sha = lambda b: hashlib.sha256(b).digest()
def hkdf(ikm, info, n=32): return HKDF(hashes.SHA256(), n, None, info).derive(ikm)
CTX = b"chriscord-v1"
SUITE = b"x25519+mlkem768+hkdf-sha256+chacha20poly1305"
SIGSUITE = b"ed25519+mldsa65"

# ── Crypto, the server side's own ────────────────────────────────────────────
def hchacha(key, n16):
    s = list(struct.unpack("<4I", b"expand 32-byte k")) + list(struct.unpack("<8I", key)) + list(struct.unpack("<4I", n16))
    rot = lambda x, r: ((x << r) | (x >> (32 - r))) & 0xffffffff
    def q(a, b, c, d):
        s[a] = (s[a] + s[b]) & 0xffffffff; s[d] = rot(s[d] ^ s[a], 16); s[c] = (s[c] + s[d]) & 0xffffffff; s[b] = rot(s[b] ^ s[c], 12)
        s[a] = (s[a] + s[b]) & 0xffffffff; s[d] = rot(s[d] ^ s[a], 8); s[c] = (s[c] + s[d]) & 0xffffffff; s[b] = rot(s[b] ^ s[c], 7)
    for _ in range(10):
        for x in ((0,4,8,12),(1,5,9,13),(2,6,10,14),(3,7,11,15),(0,5,10,15),(1,6,11,12),(2,7,8,13),(3,4,9,14)): q(*x)
    return struct.pack("<8I", *(s[:4] + s[12:]))
def xseal(key, aad, pt):
    n = os.urandom(24); return n + ChaCha20Poly1305(hchacha(key, n[:16])).encrypt(b"\0" * 4 + n[16:], pt, aad)
def xopen(key, aad, b): return ChaCha20Poly1305(hchacha(key, b[:16])).decrypt(b"\0" * 4 + b[16:24], b[24:], aad)

class Person:
    def __init__(self, name, seed=None):
        self.name, self.seed = name, seed or os.urandom(32)
        self.ed = Ed25519PrivateKey.from_private_bytes(self.seed); self.id = self.ed.public_key().public_bytes_raw().hex()
        self.x = X25519PrivateKey.from_private_bytes(hkdf(self.seed, b"chriscord-e2ee-v1/x25519")); self.xpub = self.x.public_key().public_bytes_raw()
        self.kem = MLKEM768PrivateKey.from_seed_bytes(hkdf(self.seed, b"chriscord-e2ee-v2/mlkem768", 64)); self.ek = self.kem.public_key().public_bytes_raw()
        self.dsa = MLDSA65PrivateKey.from_seed_bytes(hkdf(self.seed, b"chriscord-pqsig-v1/mldsa65")); self.dpub = self.dsa.public_key().public_bytes_raw()
    def sign(self, m): return self.ed.sign(m).hex()
    def bind(self): return self.sign(b"chriscord-pqid-v1/bind\0" + SIGSUITE + b"\0" + bytes.fromhex(self.id) + self.dpub)
    def published(self):
        return {"enc_key": self.xpub.hex(), "sig": self.sign(b"chriscord-e2ee-v1/enc-key\0" + self.xpub), "pq_key": self.ek.hex(),
                "pq_sig": self.sign(b"chriscord-e2ee-v2/enc-bundle\0" + SUITE + b"\0" + self.xpub + self.ek), "pq_id": b64(self.dpub), "pq_id_bind": self.bind(),
                "pq_id_sig": b64(self.dsa.sign(b"chriscord-pqid-v1/bundle\0" + SIGSUITE + b"\0" + bytes.fromhex(self.id) + self.dpub + self.xpub + self.ek, CTX))}

def check_published(idhex, k):
    ed, x, ek, d = Ed25519PublicKey.from_public_bytes(bytes.fromhex(idhex)), bytes.fromhex(k["enc_key"]), bytes.fromhex(k["pq_key"]), ub64(k["pq_id"])
    ed.verify(bytes.fromhex(k["sig"]), b"chriscord-e2ee-v1/enc-key\0" + x)
    ed.verify(bytes.fromhex(k["pq_sig"]), b"chriscord-e2ee-v2/enc-bundle\0" + SUITE + b"\0" + x + ek)
    ed.verify(bytes.fromhex(k["pq_id_bind"]), b"chriscord-pqid-v1/bind\0" + SIGSUITE + b"\0" + bytes.fromhex(idhex) + d)
    MLDSA65PublicKey.from_public_bytes(d).verify(ub64(k["pq_id_sig"]), b"chriscord-pqid-v1/bundle\0" + SIGSUITE + b"\0" + bytes.fromhex(idhex) + d + x + ek, CTX)

def box_ctx(board, gen, frm, to, fx, tx): return f"chriscord-e2ee-v2/channel-key\0{board}\0{gen}\0{frm}\0{to}\0".encode() + fx + tx
def box_key(dh, ss, ek, ct, ctx): return hkdf(dh + ss, b"chriscord-e2ee-v2/hybrid\0" + SUITE + b"\0" + sha(ek) + sha(ct) + ctx)
def box_msg(board, gen, frm, to, box): return f"chriscord-e2ee-v2/box-sig\0{SIGSUITE.decode()}\0{board}\0{gen}\0{frm}\0{to}\0".encode() + sha(box.encode())
def seal_box(me, toid, tok, board, gen, key):
    tx, tek = bytes.fromhex(tok["enc_key"]), bytes.fromhex(tok["pq_key"])
    ss, ct = MLKEM768PublicKey.from_public_bytes(tek).encapsulate(); n = os.urandom(12)
    k = box_key(me.x.exchange(X25519PublicKey.from_public_bytes(tx)), ss, tek, ct, box_ctx(board, gen, me.id, toid, me.xpub, tx))
    box = "pq1:" + b64(ct + n + ChaCha20Poly1305(k).encrypt(n, key, None))
    return {"sender": me.id, "box": box, "pq": b64(me.dsa.sign(box_msg(board, gen, me.id, toid, box), CTX))}
def open_box(me, frmid, frmk, board, gen, b):
    MLDSA65PublicKey.from_public_bytes(ub64(frmk["pq_id"])).verify(ub64(b["pq"]), box_msg(board, gen, frmid, me.id, b["box"]), CTX)
    raw, fx = ub64(b["box"][4:]), bytes.fromhex(frmk["enc_key"]); ct, n, c = raw[:1088], raw[1088:1100], raw[1100:]
    return ChaCha20Poly1305(box_key(me.x.exchange(X25519PublicKey.from_public_bytes(fx)), me.kem.decapsulate(ct), me.ek, ct, box_ctx(board, gen, frmid, me.id, fx, me.xpub))).decrypt(n, c, None)

def sig_msg(board, gen, p):
    f = lambda s: f"{len(s.encode())}:{s}"
    out = "chriscord-e2ee-v1/msg-sig\0" + "".join(map(f, [board, str(gen), p["u"], p["t"], str(len(p.get("a", [])))]))
    for a in p.get("a", []): out += "".join(map(f, [a["u"], a["n"], a["m"], str(a["z"]), a["k"], str(a.get("s", False)).lower(), str(a.get("x", False)).lower()]))
    if l := p.get("l"): return (out + "7" + "".join(":" + f(l.get(k, "")) for k in "utdskvi")).encode()
    return (out + "0").encode()
def seal_msg(who, board, gen, key, text, files=None, head="", link=None):
    p = {"u": who.name, "t": text}
    if link: p["l"] = link
    if files: p["a"] = files
    if head: p["rh"] = head
    p["k"], p["s"] = who.id, who.sign(sig_msg(board, gen, p))
    return f"e2ee:1:{gen}:" + b64(xseal(key, f"chriscord-e2ee-v1/msg\0{board}\0{gen}".encode(), json.dumps(p).encode()))
def seal_file(data):
    key, n = os.urandom(32), max(1, -(-len(data) // 65536)); out = b"CCE2\1\0\0\0"
    for i in range(n): out += ChaCha20Poly1305(key).encrypt(struct.pack(">QB3x", i, i == n - 1), data[i * 65536:(i + 1) * 65536], None)
    return key, out + os.urandom(700)

def open_file(key, size, blob):
    """An attachment, checked for everything the format promises."""
    assert blob[:8] == b"CCE2\1\0\0\0", "bad file header"; out, at, n = b"", 8, max(1, -(-size // 65536))
    for i in range(n):
        m = (size - i * 65536 if i == n - 1 else 65536) + 16; out += ChaCha20Poly1305(key).decrypt(struct.pack(">QB3x", i, i == n - 1), blob[at:at + m], None); at += m
    l = at; want = 4096 if l <= 4096 else (l + (1 << ((l.bit_length() - 1) - (l.bit_length() - 1).bit_length())) - 1) & ~((1 << ((l.bit_length() - 1) - (l.bit_length() - 1).bit_length())) - 1)
    assert len(blob) == min(want, max(LIMIT, l)), f"file isn't padded right: {len(blob)}, not {want}"; return out

# ── The server ───────────────────────────────────────────────────────────────
ap = argparse.ArgumentParser(); ap.add_argument("--port", type=int, default=7071); ap.add_argument("--dir", default="/tmp/chriscord-dev")
ap.add_argument("--max-mb", type=int, default=20); ap.add_argument("--fail", type=int, default=0, help="refuse this many uploads first"); ap.add_argument("--slow", action="store_true", help="uploads crawl")
ap.add_argument("--quiet-members", action="store_true", help="alice doesn't answer messages")
ap.add_argument("--theme", action="store_true", help="the server has its own look, with a picture"); ap.add_argument("--member", action="store_true", help="newcomers get only the usual permissions"); ap.add_argument("--cloud", type=int, default=0, help="a pretend chriscord.app on this port, over plain http"); ap.add_argument("--pictures", default="", help="a folder of pictures (GIFs, say) for bob to post; one called pfp.* is his own, banner.* his banner, emoji.*, sticker.* and server.* (its banner) the server's"); ap.add_argument("--real", action="store_true", help="old messages like real ones: long, with emoji, code and characters few fonts have"); args = ap.parse_args()
os.makedirs(args.dir, exist_ok=True); LIMIT = args.max_mb << 20; EMOJI = {"11111111-2222-4333-8444-555555555555": "ferris", "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee": "gopher"}; uploaded = {}; HIDDEN = set()
BOTMSG = lambda kind, *f: f"chriscord-bot-v1/{kind}".encode() + b"".join(b"\0" + x.encode() for x in f)
L = threading.RLock()
alice, bob, erin = Person("alice", b"a" * 32), Person("bob", b"b" * 32), Person("erin", b"e" * 32)
locals_ = {p.id: p for p in (alice, bob, erin)}
keys = {p.id: p.published() for p in (alice, bob, erin)}        # identity → published keys
users = {"alice": alice.id, "bob": bob.id, "erin": erin.id}      # everyone who has joined
rooms = [{"id": "r1", "name": "General", "room_type": "text", "is_private": False}, {"id": "r2", "name": "Voice", "room_type": "voice", "is_private": False}]
boards = {"r1": [{"id": "b1", "room_id": "r1", "name": "general", "is_private": False}, {"id": "b2", "room_id": "r1", "name": "rust-rewrite", "is_private": False}, {"id": "b3", "room_id": "r1", "name": "staff", "is_private": True}],
          "r2": [{"id": "v1", "room_id": "r2", "name": "Lounge", "is_private": False}, {"id": "v2", "room_id": "r2", "name": "Gaming", "is_private": False}]}
ALL, USUAL = (1 << 27) - 1, 1 | 2 | 4 | 16 | 128 | 1 << 14; MINE = USUAL if args.member else ALL
roles = [{"id": "role-mod", "name": "Moderator", "color": "#3fb950", "position": 5, "permissions": ALL}, {"id": "role-crab", "name": "Crab", "color": "#e0703a", "position": 2, "permissions": USUAL}]
profiles = {"bob": {"bio": "Old ThinkPads, new kernels.\nAsk me about trackpoints.", "tint": "#7a3fb9", "nickname": "Bobby"}, "erin": {"bio": "", "tint": "", "nickname": ""}}; nicks = {}; pfps = {"bob": 1700000000}; pics = {}; banners = {}; access = {}
TEXT = ["b1", "b2", "b3"]; SHARED = ["b1", "b2", "@presence"]
chan = {}     # board → {gen: key}, as alice's app knows them
boxes = {}    # (board, gen) → {recipient: box}
rotate = set(); hold = set()  # who hasn't been given keys yet (tests "pending")
msgs = {b: [] for b in TEXT}; files = {}; tokens = {}; nonces = {}; socks = []; blobs = {}; roster = []
def iso(t): return t.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f000+00:00")
def fail():
    traceback.print_exc(); print("DEVSERVER: FAILED a check", flush=True); os._exit(3)

def entry(op, *signers):
    op = {"v": 1, **({"roster": roster_id} if roster else {}), "id": os.urandom(16).hex(), "at": int(time.time()), "by": signers[0].id, **op}
    body = json.dumps(op); m = b"chriscord-roster-v1\0" + body.encode()
    roster.append({"seq": len(roster) + 1, "body": body, "sigs": [{"key": s.id, "sig": s.sign(m), "pq": b64(s.dsa.sign(m, CTX)), "pqk": b64(s.dpub), "pqb": s.bind()} for s in signers]})
    return op["id"]
def head():
    h = b""
    for e in roster: h = sha(h + sha(e["body"].encode()))
    return h.hex()[:16]
roster_id = entry({"op": "start", "policy": {"approvers": "owner", "need": "1"}, "members": [{"key": p.id, "kind": "member", "name": p.name} for p in (alice, bob, erin)],
                   "access": [{"board": "b1", "all": True}, {"board": "b2", "all": True}, {"board": "b3", "readers": [alice.id]}, {"board": "v1", "all": True}]}, alice)
start_at = datetime.now(timezone.utc) - timedelta(days=2)
def new_gen(b, to):
    g = max(chan.get(b, {0: 0})) + 1; k = os.urandom(32); chan.setdefault(b, {})[g] = k; boxes[(b, g)] = {i: seal_box(alice, i, keys[i], b, g, k) for i in to}; return g
for b in TEXT + ["@presence"]: new_gen(b, [alice.id, bob.id] if b != "b3" else [alice.id])

def add_msg(who, board, text, at=None, files_=None, plain=None, **x):
    g = max(chan[board]); at = at or datetime.now(timezone.utc)
    m = {"id": x.pop("id", str(uuid.uuid4())), "board_id": board, "username": who.name, "content": seal_msg(who, board, g, chan[board][g], text, files_, head(), x.pop("link", None)) if text or files_ else "",
         "attachments": [{"url": f["u"], "name": "encrypted", "mime": "application/octet-stream"} for f in files_ or []], "edited": False, "created_at": iso(at), "pinned": False, "reactions": [], **x}
    msgs[board].append(m); return m
def demo():
    now = datetime.now(timezone.utc); say = lambda w, t, mins, **x: add_msg(w, "b1", t, now - timedelta(minutes=mins), **x)
    for i in range(70): say([alice, bob][i // 3 % 2], f"Older message number {i + 1}, so there is something to scroll back to.", 3000 - i * 2)
    say(alice, "Morning! Did anyone try the new build on Linux yet?", 1560); say(alice, "It starts a lot faster here.", 1559)
    m = say(bob, "Yes, running it on my old ThinkPad.\nMemory use is way down.", 95)
    say(alice, "Nice. Next up: voice. https://chriscord.app has the notes", 90, reply_to=m["id"], reply={"id": m["id"], "username": "bob", "content": m["content"], "attachments": 0, "deleted": False}, edited=True)
    say(alice, "This is a longer message that should wrap over more than one line in the chat column so that line height, word spacing and the width of the message area can be compared between the two clients properly.", 12,
        reactions=[{"emoji": "👍", "count": 2, "users": ["bob", "erin"]}, {"emoji": "🦀", "count": 1, "users": ["bob"]}])
    png = make_png(); key, blob = seal_file(png); files["pic.e2ee"] = blob
    say(bob, "Encrypted picture:", 9, files_=[{"u": "/api/files/pic.e2ee", "n": "gradient.png", "m": "image/png", "z": len(png), "k": b64(key), "w": 320, "h": 180}])
    key, blob = seal_file(b"notes\n" * 20000); files["doc.e2ee"] = blob
    say(bob, "", 8, files_=[{"u": "/api/files/doc.e2ee", "n": "release-notes.txt", "m": "text/plain", "z": 120000, "k": b64(key)}])
    say(erin, "", 6, kind="join", id="erin-joins-4"); say(alice, "Emoji test 🎉🦀 done", 2)
    e = list(EMOJI); say(alice, f"And the server's own: <:ferris:{e[0]}> next to <:gopher:{e[1]}>, and one that's gone <:gone:99999999-2222-4333-8444-555555555555>", 1, reactions=[{"emoji": "c:" + e[0], "count": 1, "users": ["bob"]}])
    # Someone with the channel's key pretending to be alice: must show as forged.
    forged = seal_msg(bob, "b2", 1, chan["b2"][1], "I am alice").split(":", 3); p = json.loads(xopen(chan["b2"][1], b"chriscord-e2ee-v1/msg\0b2\x001", ub64(forged[3]))); p["u"] = "alice"
    add_msg(alice, "b2", "x"); msgs["b2"][-1]["content"] = "e2ee:1:1:" + b64(xseal(chan["b2"][1], b"chriscord-e2ee-v1/msg\0b2\x001", json.dumps(p).encode()))
    add_msg(alice, "b2", "The plan: engine first, then the window, then voice.")
    # Further back than the 50 that load at once: something to search for and jump to.
    old = now - timedelta(days=400); l = msgs["b1"]; msgs["b1"] = []
    for i in range(1200): add_msg([alice, bob, erin][i // 4 % 3], "b1", f"Old message {i + 1}" + (" about the pelican project" if i % 100 == 37 else "") + (MORE[i % len(MORE)] if args.real else ""), old + timedelta(hours=i * 7))
    msgs["b1"] += l
    for i in (3, 400): msgs["b1"][i]["pinned"] = True
    p = make_png(1600, 900); key, blob = seal_file(p); files["big.e2ee"] = blob
    say(bob, "A spoiler, and a sticker after it:", .8, files_=[{"u": "/api/files/big.e2ee", "n": "ending.png", "m": "image/png", "z": len(p), "k": b64(key), "w": 1600, "h": 900, "s": True}])
    say(bob, f"<s:Wave:{STICKERS[0][0]}>", .7)
    say(alice, "Worth a read: https://example.com/post", .6, link={"u": "https://example.com/post", "t": "Why old laptops are still good", "d": "A keyboard that lasts, a screen you can fix, and a chat client that doesn't need a graphics card.", "s": "Example Blog"})
    for f in sorted(os.listdir(args.pictures)) if args.pictures else []:
        d = open(os.path.join(args.pictures, f), "rb").read(); n, ext = f.rsplit(".", 1)
        if n == "pfp": pics["bob"] = d; pfps["bob"] = int(time.time())
        elif n in ("emoji", "sticker", "server"): pics["/" + n] = d
        elif n == "banner": banners["bob"] = d; profiles["bob"]["at"] = 1700000000
        else: key, blob = seal_file(d); files[n + ".e2ee"] = blob; w, h = map(int, n.split("_")[1].split("x")); say(bob, f, .55, files_=[{"u": f"/api/files/{n}.e2ee", "n": f, "m": "image/" + ext, "z": len(d), "k": b64(key), "w": w, "h": h}])
    say(alice, f"@chris have a look at https://localhost:{args.port}/channels/b1/{msgs['b1'][5]['id']} when you can", .5)
MORE = ["", "", "\n" + "A longer one, the kind somebody writes when they're explaining how something works and doesn't stop until it's done. " * 5, " 🎉🦀 👍🏽 ❤️", "\n```\nfn main() {\n    println!(\"│ ├── ok ✔\");\n}\n```", "", " こんにちは世界", "\n> a quote\nand **what** somebody `said` to it, with a https://example.com/link in it", " \ue0b0 \uf09b odd ones", ""]
def make_png(w=320, h=180):
    import zlib
    raw = b"".join(b"\0" + bytes(c for x in range(w) for c in (x * 255 // w, 90, y * 255 // h)) for y in range(h))
    ch = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    return b"\x89PNG\r\n\x1a\n" + ch(b"IHDR", struct.pack(">2I5B", w, h, 8, 2, 0, 0, 0)) + ch(b"IDAT", zlib.compress(raw)) + ch(b"IEND", b"")
STICKERS = [("33333333-2222-4333-8444-555555555555", "Wave"), ("44444444-2222-4333-8444-555555555555", "Sunset")]
PANEL = {"title": "Music", "icon": "music_note", "blocks": [
    {"type": "title", "text": "Trackpoint Blues", "sub": "The Kernel Panics · asked for by alice", "link": "https://example.com"}, {"type": "progress", "elapsed_ms": 61000, "duration_ms": 213000, "running": True},
    {"type": "buttons", "buttons": [{"action": "loop", "icon": "repeat", "label": "Loop", "style": "on"}, {"action": "pause", "icon": "pause", "label": "Pause", "style": "primary"}, {"action": "skip", "icon": "skip_next", "label": "Skip"}, {"action": "stop", "icon": "stop", "label": "Stop", "style": "danger"}]},
    {"type": "input", "action": "add", "placeholder": "A song or a link", "button": "Add"}, {"type": "list", "title": "Up next", "items": [{"title": f"Song {i + 1}", "sub": "3:20 · bob", "actions": [{"action": "drop", "value": str(i), "icon": "close"}]} for i in range(14)]}, {"type": "text", "text": "Playing in Lounge", "style": "muted"}]}
PLUGINS = [{"id": "music", "name": "Music", "username": "", "description": "Plays music in voice channels", "connected": True, "panel": {"title": "Music", "icon": "music_note"}, "panels": [{"board_id": "", "panel": PANEL}], "commands": [
    {"name": "play", "description": "Plays a song, or puts it in the queue", "args": [{"name": "song", "type": "text", "required": True, "description": "its name, or a link"}]}, {"name": "volume", "description": "How loud it plays", "args": [{"name": "level", "type": "number", "required": True, "description": "0 to 200"}]},
    {"name": "loop", "description": "Plays it again", "args": [{"name": "mode", "type": "choice", "choices": ["off", "track", "queue"], "required": True}]}, {"name": "skip", "description": "On to the next one", "args": []}]},
    {"id": "dice", "name": "Dice", "username": "", "description": "Rolls dice", "connected": True, "panel": None, "panels": [], "commands": [{"name": "roll", "description": "Rolls some dice", "args": [{"name": "dice", "type": "text", "required": False, "description": "like 2d6"}]}]}]
demo()

def member(i): return {"username": next((u for u, k in users.items() if k == i), ""), "public_key": i, **{k: None for k in ("enc_key", "sig", "pq_key", "pq_sig")}, **keys.get(i, {})}
def allowed(b): return [i for i in users.values() if b != "b3" or i == alice.id]
def broadcast(m):
    d = json.dumps(m)
    for s in list(socks): s.send(d)
def status(p, s): return f"e2ee:1:1:" + b64(xseal(chan["@presence"][1], b"chriscord-e2ee-v1/msg\0@presence\x001", json.dumps({"u": p.name, "t": json.dumps({"s": s, "p": " " * 2000})}).encode()))
fake = {"alice": {"1": status(alice, "online")}, "bob": {"2": status(bob, "idle")}}
def users_msg():
    on = {s.user for s in socks}
    return {"type": "users", "online": ["alice", "bob"] + sorted(on), "all": sorted(users), "owner": "alice", "nicknames": nicks, "global_nicknames": {u: p["nickname"] for u, p in profiles.items() if p["nickname"]}, "bots": {}, "activities": {}, "presence": {}, "presence_devices": {**fake, **{u: dict(b) for u, b in blobs.items() if u in on}}}

def welcome(i):
    """alice's app: a newcomer has published keys — approve them, and share."""
    time.sleep(.3)
    with L:
        if i not in json.dumps([e["body"] for e in roster]):
            entry({"op": "add", "key": i, "kind": "member", "name": member(i)["username"]}, alice); broadcast({"type": "roster_changed"})
        for (b, g), bx in boxes.items():
            if b in SHARED and i not in bx and g in chan[b]: bx[i] = seal_box(alice, i, keys[i], b, g, chan[b][g])
        broadcast({"type": "e2ee_changed"})

def verify_message(user, content, board):
    """What the client sent must open, and be signed by them, for alice."""
    g, c = re.fullmatch(r"e2ee:1:(\d+):(.+)", content).groups(); g = int(g)
    p = json.loads(xopen(chan[board][g], f"chriscord-e2ee-v1/msg\0{board}\0{g}".encode(), ub64(c)))
    assert p["u"] == user and p["k"] == users[user], "wrong writer"
    Ed25519PublicKey.from_public_bytes(bytes.fromhex(p["k"])).verify(bytes.fromhex(p["s"]), sig_msg(board, g, p))
    assert p["rh"] == head(), "the client works the member list out to a different head"
    for f in p.get("a", []):
        if f["u"].split("/")[-1] not in uploaded: continue
        d = open_file(ub64(f["k"]), f["z"], files[f["u"].split("/")[-1]]); print(f"verified file {f['n']!r} {f['m']} {len(d)} bytes {f.get('w', 0)}x{f.get('h', 0)} spoiler={f.get('s', False)} sha={sha(d).hex()[:16]}", flush=True)
    print(f"verified message from {user} in {board} (generation {g}): {p['t']!r} files={len(p.get('a', []))}", flush=True); return p

class Sock:
    def __init__(self, h, user, conn): self.h, self.user, self.conn, self.lock = h, user, conn, threading.Lock()
    def raw(self, op, d):
        n = len(d); f = bytes([0x80 | op]) + (bytes([n]) if n < 126 else b"\x7e" + struct.pack(">H", n) if n < 65536 else b"\x7f" + struct.pack(">Q", n)) + d
        try:
            with self.lock: self.h.wfile.write(f); self.h.wfile.flush()
        except OSError: pass
    def send(self, s): self.raw(1, s.encode())
    def run(self):
        rd = self.h.rfile
        while True:
            h = rd.read(2)
            if len(h) < 2: return
            n = h[1] & 127; assert h[1] & 128, "client frames must be masked"
            if n == 126: n, = struct.unpack(">H", rd.read(2))
            elif n == 127: n, = struct.unpack(">Q", rd.read(8))
            m = rd.read(4); d = rd.read(n); d = bytes(a ^ b for a, b in zip(d, (m * (n // 4 + 1))[:n]))
            if h[0] & 15 == 8: return
            if h[0] & 15 == 9: self.raw(10, d)
            if h[0] & 15 == 1:
                with L: self.msg(json.loads(d))
    def msg(self, m):
        t = m["type"]
        if t == "subscribe": self.send(json.dumps({"type": "history", "board_id": m["board_id"], "messages": msgs[m["board_id"]][-50:]}))
        elif t == "presence":
            assert len(m["blob"]) < 4096; g = int(m["blob"].split(":")[2])
            p = json.loads(xopen(chan["@presence"][g], f"chriscord-e2ee-v1/msg\0@presence\0{g}".encode(), ub64(m["blob"].split(":")[3]))); assert p["u"] == self.user
            print(f"verified status of {self.user}: {json.loads(p['t'])['s']} ({len(m['blob'])} bytes)", flush=True)
            blobs.setdefault(self.user, {})[str(self.conn)] = m["blob"]; broadcast({"type": "presence", "username": self.user, "blob": m["blob"], "conn": self.conn})
        elif t in ("set_nickname", "set_member_nickname"):
            who = m.get("target", self.user); print(f"nickname of {who}: {m['nickname']!r}", flush=True); nicks[who] = m["nickname"]
            if not m["nickname"]: nicks.pop(who)
            broadcast(users_msg())
        elif t == "pfp_info": self.send(json.dumps({"type": "pfp_request"})) if m["pfp_updated_at"] > pfps.get(self.user, 0) else None
        elif t == "pfp_upload": pics[self.user] = ub64(m["pfp_data"]); pfps[self.user] = m["pfp_updated_at"]; print(f"picture of {self.user}: {len(pics[self.user])} bytes", flush=True); broadcast({"type": "pfp_updated", "username": self.user, "updated_at": m["pfp_updated_at"]})
        elif t == "profile_info": self.send(json.dumps({"type": "profile_request"})) if m["profile_updated_at"] > profiles.get(self.user, {}).get("at", 0) else None
        elif t == "profile_upload":
            profiles[self.user] = {"bio": m["bio"], "tint": m["tint"], "nickname": m["nickname"], "at": m["profile_updated_at"]}; banners.pop(self.user, None)
            if m["banner_data"]: banners[self.user] = ub64(m["banner_data"])
            print(f"card of {self.user}: {m['nickname']!r} {m['bio']!r} {m['tint']!r} banner={len(m['banner_data'])}", flush=True); broadcast({"type": "profile_updated", "username": self.user}); broadcast(users_msg())
        elif t == "plugin_command":
            print("plugin command", json.dumps(m, sort_keys=True), flush=True)
            self.send(json.dumps({"type": "plugin_reply", "plugin": m["plugin"], "board_id": m.get("board_id", ""), "content": "You rolled a 4" if m["plugin"] == "dice" else f"Ran {m['command']} with {json.dumps(m.get('data', {}))}", "error": False}))
        elif t == "plugin_action":
            print("plugin action", json.dumps(m, sort_keys=True), flush=True); self.send(json.dumps({"type": "plugin_reply", "plugin": m["plugin"], "board_id": "", "content": f"{m['action']}: done", "error": False}))
        elif t.startswith("voice_"): print("voice order", json.dumps(m, sort_keys=True), flush=True)
        elif t == "typing": broadcast({"type": "typing", "username": self.user, "typing": m["typing"]})
        elif t == "message":
            b = m["board_id"]; p = verify_message(self.user, m["content"], b)
            x = {"id": str(uuid.uuid4()), "board_id": b, "username": self.user, "content": m["content"], "attachments": m["attachments"], "edited": False, "created_at": iso(datetime.now(timezone.utc)), "pinned": False, "reactions": []}
            if m.get("reply_to"): o = next(q for q in msgs[b] if q["id"] == m["reply_to"]); x.update(reply_to=o["id"], reply={"id": o["id"], "username": o["username"], "content": o["content"], "attachments": len(o["attachments"]), "deleted": False})
            msgs[b].append(x); broadcast({"type": "message", "data": x})
            if p["t"] == "!kick": self.send(json.dumps({"type": "kicked", "banned": False, "reason": "testing"})); self.h.connection.shutdown(socket.SHUT_RDWR); return
            if p["t"] == "!drop": self.h.connection.shutdown(socket.SHUT_RDWR)
            elif p["t"] == "!rotate": rotate.add(b)
            elif p["t"] == "!pending": boxes[(b, max(chan[b]))].pop(erin.id, None); broadcast({"type": "e2ee_changed"})
            elif not args.quiet_members: threading.Thread(target=self.answer, args=(b, p["t"])).start()
    def answer(self, b, t):
        broadcast({"type": "typing", "username": "alice", "typing": True}); time.sleep(1.2); broadcast({"type": "typing", "username": "alice", "typing": False})
        with L: broadcast({"type": "message", "data": add_msg(alice, b, f"Got it: “{t[:80]}”")})

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def out(self, j, code=200, raw=None, ct="application/json"):
        d = raw if raw is not None else json.dumps(j).encode(); self.send_response(code); self.send_header("Content-Type", ct); self.send_header("Content-Length", str(len(d))); self.end_headers(); self.wfile.write(d)
    def do(self):
        u = urlparse(self.path); q = parse_qs(u.query); p = [unquote(x) for x in u.path.strip("/").split("/")]
        n = int(self.headers.get("Content-Length") or 0); M = self.command
        if p == ["api", "upload"]: return self.upload(n)
        body = json.loads(self.rfile.read(n)) if n else None
        if p == ["ws"]: return self.ws(q)
        with L:
            if p == ["api", "info"]: return self.out({"name": "Dev Server", "requires_key": False, "icon_updated_at": 1700000000, "banner_updated_at": 1700000000 if "/server" in pics else 0, "description": "A place to try things on.\nNotes: https://chriscord.app", "build": {"name": "chriscord-server", "version": "0.9.1", "commit": "b52a0ea" + "0" * 33, "commit_date": "2026-12-12T10:00:00Z", "modified": False, "repository": "https://github.com/chriso13541/chriscord-server"}, "owner": "alice", "pq_sigs": True, "require_join_v2": False, "max_upload_mb": args.max_mb, "theme": {"base": "#16261d", "accent": "#e0703a", "blur": 20, "dim": 45, "bg_updated_at": 1700000000} if args.theme else None})
            if p == ["api", "bots", "revoke"]:
                Ed25519PublicKey.from_public_bytes(bytes.fromhex(body["maker_key"])).verify(bytes.fromhex(body["sig"]), BOTMSG("revoke", body["bot_key"], body["maker_key"], str(body["at"]))); print(f"verified the end of bot {body['bot_key'][:8]}", flush=True); return self.out({"ok": True, "here": True})
            if p == ["api", "server", "theme", "background"]: return self.out(0, raw=make_png(960, 540), ct="image/png")
            if p == ["api", "challenge"]: x = os.urandom(32).hex(); nonces[x] = body["public_key"]; return self.out({"nonce": x})
            if p == ["api", "join"]:
                pk = body["public_key"]; assert nonces.pop(body["nonce"]) == pk and body["sig_v"] == 2 and body["binding"] == "cert:" + FP, "bad join"
                Ed25519PublicKey.from_public_bytes(bytes.fromhex(pk)).verify(bytes.fromhex(body["signature"]), f"chriscord-join-v2\0{body['binding']}\0{body['nonce']}\0{pk}".encode())
                old = next((a for a, k in users.items() if k == pk), None)
                if old and old != body["username"]: return self.out({"error": f"This key is registered as '{old}'. Use that name."}, 409)
                if users.get(body["username"], pk) != pk: return self.out({"error": "That username is taken"}, 409)
                users[body["username"]] = pk; t = os.urandom(32).hex(); tokens[t] = body["username"]; print(f"verified join of {body['username']}", flush=True)
                return self.out({"token": t, "username": body["username"], "fingerprint": pk[:32], "encrypted_presence": True})
            me = tokens.get(self.headers.get("X-Session-Token", ""))
            if not me: return self.out({"error": "Not signed in"}, 401)
            mid = users[me]
            if p == ["api", "rooms"]: return self.out(rooms)
            if p[1] == "rooms": return self.out([b for b in boards[p[2]] if not b["is_private"] or me == "alice"])
            if p[:2] == ["api", "roster"]: a = int(q.get("after", ["0"])[0]); return self.out({"id": roster_id, "entries": [e for e in roster if e["seq"] > a], "more": False, "proposals": []})
            if p[1] == "emojis" and M == "PATCH": print(f"emoji {p[2][:8]} {body}", flush=True); HIDDEN.discard(p[2]); EMOJI[p[2]] = body["name"]; body["hidden"] and HIDDEN.add(p[2]); broadcast({"type": "emojis_updated"}); return self.out({})
            if p[1] == "emojis" and M == "DELETE": EMOJI.pop(p[2], None); broadcast({"type": "emojis_updated"}); return self.out({})
            if p == ["api", "emojis"]: return self.out([{"id": i, "name": n, "animated": False, "hidden": i in HIDDEN, "created_by": "alice"} for i, n in EMOJI.items()])
            if p[1] == "emojis": return self.out(0, raw=pics.get("/emoji") or make_png(64, 64) if p[2].startswith("1") else make_png(96, 48), ct="image/png")
            if p == ["api", "pfps"]: return self.out({"users": [{"username": a, "key": k, "pfp": pfps.get(a, 0), "banner": 0} for a, k in users.items()], "imported": []})
            if p[1] == "pfp": return self.out(0, raw=pics.get(p[2]) or make_png(), ct="image/png")
            if p[1] == "banner": return self.out(0, raw=banners[p[2]], ct="image/png") if p[2] in banners else self.out({"error": "No banner"}, 404)
            if p[1] == "profile": x = profiles.get(p[2], {}); return self.out({"username": p[2], "nickname": x.get("nickname", ""), "global_nickname": x.get("nickname", ""), "bio": x.get("bio", ""), "tint": x.get("tint", ""), "has_banner": p[2] in banners, "member_since": iso(start_at)})
            if p == ["api", "roles"]: return self.out({"roles": roles, "members": {"alice": ["role-mod"], me: [] if args.member else ["role-mod"], "bob": ["role-crab"]}, "permissions_version": 5, "my_permissions": MINE})
            if p[1] == "members": print(f"{me} {'banned' if body['ban'] else 'kicked'} {p[2]}: {body['reason']!r}", flush=True); users.pop(p[2], None); broadcast(users_msg()); return self.out({})
            if p[1] == "manage":
                all_ = lambda: {"categories": [{"id": r["id"], "name": r["name"], "room_type": r["room_type"], "private": r["is_private"], "role_ids": access.get(r["id"], []), "hidden_channels": 0, "channels": [{"id": b["id"], "name": b["name"], "private": b["is_private"], "role_ids": access.get(b["id"], [])} for b in boards[r["id"]]]} for r in rooms], "roles": roles, "sees_all": True}
                if p[2] == "channels": return self.out(all_())
                print(f"manage {M} {'/'.join(p[2:])} {json.dumps(body)}", flush=True); kind, i = p[2], p[3] if len(p) > 3 else str(uuid.uuid4())
                if body and not body["name"].strip(): return self.out({"error": "Give it a name"}, 400)
                if body: access[i] = body["role_ids"]
                if kind == "rooms":
                    if M == "POST": rooms.append({"id": i, "name": body["name"], "room_type": body["room_type"], "is_private": body["private"]}); boards[i] = []
                    elif M == "PATCH": next(r for r in rooms if r["id"] == i).update(name=body["name"], is_private=body["private"])
                    else: rooms[:] = [r for r in rooms if r["id"] != i]
                elif M == "POST":
                    boards[body["room_id"]].append({"id": i, "room_id": body["room_id"], "name": body["name"], "is_private": body["private"]}); msgs[i] = []
                    if next(r for r in rooms if r["id"] == body["room_id"])["room_type"] == "text": new_gen(i, [k for k in users.values()])
                elif M == "PATCH": next(b for l in boards.values() for b in l if b["id"] == i).update(name=body["name"], is_private=body["private"])
                else:
                    for l in boards.values(): l[:] = [b for b in l if b["id"] != i]
                broadcast({"type": "rooms_updated"}); return self.out({"id": i})
            if p[1] == "files": return self.out(0, raw=files[p[2]], ct="application/octet-stream") if p[2] in files else self.out({"error": "gone"}, 404)
            if p == ["api", "e2ee", "enc-key"]:
                check_published(mid, body); print(f"verified published keys of {me}", flush=True); keys[mid] = body; threading.Thread(target=welcome, args=(mid,)).start(); return self.out({})
            if p == ["api", "e2ee", "pending"]: return self.out({"pending": [{"board_id": b, "generation": g, "recipient": member(i)} for (b, g), bx in boxes.items() if b in SHARED and mid in bx for i in allowed(b) if i not in bx and i in keys]})
            if p == ["api", "e2ee", "boxes"]:
                for b in body["boxes"]:
                    r = locals_[b["recipient"]]; k = open_box(r, mid, keys[mid], b["board_id"], b["generation"], b); assert k == chan[b["board_id"]][b["generation"]], "wrong key shared"
                    boxes[(b["board_id"], b["generation"])][b["recipient"]] = {"sender": mid, "box": b["box"], "pq": b["pq"]}; print(f"verified key shared by {me} with {r.name} ({b['board_id']} generation {b['generation']})", flush=True)
                return self.out({})
            if p[1] == "boards" and p[3] == "keys":
                b = p[2]; have = {g: bx for (c, g), bx in boxes.items() if c == b}
                if M == "GET": return self.out({"latest": max(have), "rotate": b in rotate, "boxes": [{"generation": g, "box": bx[mid]["box"], "pq": bx[mid]["pq"], "sender": member(bx[mid]["sender"])} for g, bx in sorted(have.items()) if mid in bx], "members": [member(i) for i in allowed(b)]})
                g = body["generation"]
                if g != max(have) + 1: return self.out({"error": "someone else just made it"}, 409)
                got = {x["recipient"]: {"sender": mid, "box": x["box"], "pq": x["pq"]} for x in body["boxes"]}; assert set(got) == set(i for i in allowed(b) if i in keys), "wrong recipients"
                ks = {open_box(locals_[i], mid, keys[mid], b, g, x) for i, x in got.items() if i in locals_}; assert len(ks) == 1
                boxes[(b, g)] = got; chan[b][g] = ks.pop(); rotate.discard(b); print(f"verified new key (generation {g}) for {b} by {me}, {len(got)} boxes", flush=True); broadcast({"type": "e2ee_changed"}); return self.out({})
            if p[:2] == ["api", "search"]:
                can = [b for b in TEXT if b != "b3" or me == "alice"]; g = lambda k: q.get(k, [""])[0]; every = sorted((m for b in can for m in msgs[b]), key=lambda m: m["created_at"], reverse=True)
                if p[2] == "authors": last = {}; [last.setdefault(m["username"], m["created_at"]) for m in every]; return self.out({"authors": [{"username": u, "messages": 1, "last_at": t, "imported": False} for u, t in last.items()]})
                every = [m for m in every if (not g("from") or m["username"].lower() == g("from").lower()) and (not g("in") or m["board_id"] == g("in")) and (not g("has") or g("has") == "link" or m["attachments"]) and (not g("after") or m["created_at"] >= g("after")) and (not g("before") or m["created_at"] < g("before"))]
                at = int(g("cursor") or 0); n = int(g("limit")); part = every[at:at + n]; time.sleep(.15 if at else 0); r = {"messages": part, "next": str(at + n) if at + n < len(every) else None}
                if g("count"): r["total"] = len(every)
                return self.out(r)
            if p == ["api", "stickers"]: return self.out([{"id": i, "name": n, "animated": False, "hidden": False, "created_by": "alice"} for i, n in STICKERS])
            if p[1] == "stickers": return self.out(0, raw=pics.get("/sticker") or make_png(320, 320 if p[2][0] == "3" else 200), ct="image/png")
            if p == ["api", "plugins"]: return self.out({"plugins": PLUGINS})
            if p == ["api", "server", "banner"]: return self.out(0, raw=pics["/server"], ct="image/png") if "/server" in pics else self.out({"error": "No banner"}, 404)
            if p == ["api", "server", "icon"]: return self.out(0, raw=make_png(128, 128), ct="image/png")
            if p[1] == "boards" and p[3] == "pins": return self.out([m for m in reversed(msgs[p[2]]) if m["pinned"]])
            if p[1] == "boards" and p[3] == "messages" and len(p) > 4: l = msgs[p[2]]; i = next(i for i, m in enumerate(l) if m["id"] == p[5]); return self.out(l[max(0, i - 25):i + 26])
            if p[1] == "boards" and p[3] == "messages": l = msgs[p[2]]; i = next(i for i, m in enumerate(l) if m["id"] == q["before"][0]); return self.out(l[max(0, i - 50):i])
            if p[1] == "messages":
                b, m = next((b, m) for b, l in msgs.items() for m in l if m["id"] == p[2])
                if p[-1] == "pin": m["pinned"] = M == "PUT"; broadcast({"type": "message_pin", "id": m["id"], "board_id": b, "pinned": m["pinned"]}); return self.out({})
                if M == "DELETE": msgs[b].remove(m); broadcast({"type": "message_delete", "id": m["id"], "board_id": b})
                elif M == "PATCH": verify_message(me, body["content"], b); m.update(content=body["content"], edited=True); broadcast({"type": "message_edit", "id": m["id"], "board_id": b, "content": body["content"]})
                else:
                    r = next((r for r in m["reactions"] if r["emoji"] == body["emoji"]), None)
                    if not r: r = {"emoji": body["emoji"], "count": 0, "users": []}; m["reactions"].append(r)
                    r["users"] = [x for x in r["users"] if x != me] + ([me] if body["on"] else []); r["count"] = len(r["users"]); m["reactions"] = [r for r in m["reactions"] if r["count"]]
                    broadcast({"type": "message_reaction", "id": m["id"], "board_id": b, "emoji": body["emoji"], "username": me, "on": body["on"]})
                return self.out({})
        self.out({"error": "Not found"}, 404)
    def upload(self, n):
        if self.headers.get("X-Session-Token", "") not in tokens: return self.out({"error": "Unauthorized"}, 401)
        mark = b"--" + self.headers["Content-Type"].split("boundary=")[1].encode(); got = b""
        while len(got) < n:
            b = self.rfile.read(min(65536, n - len(got)))
            if not b: return print("upload stopped part way", flush=True)
            got += b
            if args.slow: time.sleep(.12)
        if args.fail > 0: args.fail -= 1; return self.out({"error": "disk full"}, 500)
        head, rest = got.split(b"\r\n\r\n", 1); tail = b"\r\n" + mark + b"--\r\n"
        assert head.startswith(mark + b"\r\n") and rest.endswith(tail), "bad multipart"; assert b'name="file"; filename="attachment.e2ee"' in head, "the file's name leaked"
        with L: i = str(uuid.uuid4()) + ".e2ee"; files[i] = rest[:-len(tail)]; uploaded[i] = True
        print(f"got an upload of {len(files[i])} bytes", flush=True); self.out({"url": "/api/files/" + i, "filename": "attachment.e2ee", "mime": "application/octet-stream"})
    def ws(self, q):
        me = tokens.get(q["token"][0])
        if not me: return self.out({"error": "Not signed in"}, 401)
        self.send_response(101); self.send_header("Upgrade", "websocket"); self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", b64(hashlib.sha1((self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest())); self.end_headers()
        s = Sock(self, me, random.randrange(10, 1 << 30)); self.close_connection = True
        with L: socks.append(s); broadcast(users_msg()); s.send(json.dumps({"type": "voice_state", "channels": {"v1": ["bob"]}}))
        try: s.run()
        finally:
            with L: socks.remove(s); blobs.get(me, {}).pop(str(s.conn), None); broadcast(users_msg())
    def handle_one_request(self):
        try: super().handle_one_request()
        except (ConnectionError, ssl.SSLError, ValueError, OSError): self.close_connection = True
        except Exception: fail()
    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = do

# ── A pretend chriscord.app ──────────────────────────────────────────────────
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
P = "chriscord-cloud-v1"; NET = {"acct": None, "nonces": set(), "fail": False}
def wrapped(key, acct, i, kind): n = os.urandom(12); return (n + AESGCM(key).encrypt(n, acct, f"{P}/wrap\0{kind}\0{i}".encode())).hex()
def stretch(kdf, pw): m = Argon2id(salt=bytes.fromhex(kdf["salt"]), length=32, iterations=kdf["time"], lanes=kdf["threads"], memory_cost=kdf["mem_kib"]).derive(pw.encode()); return hkdf(m, f"{P}/auth".encode()).hex(), hkdf(m, f"{P}/wrap".encode())
LOOSE = bool(os.environ.get("DEV_LOOSE_PQ"))  # tools/gocheck/cloud: its ML-DSA is a stand-in that can't sign
WAIT = {}  # sign-ins waiting for the email: id → [times asked, device]
class C(H):
    def do(self):
        n = int(self.headers.get("Content-Length") or 0); raw = self.rfile.read(n) if n else b""; p = self.path.removeprefix("/api/v1"); a = NET["acct"]; body = {} if p == "/vault" or not raw else json.loads(raw)
        def signed(action, *f):
            NET["nonces"].remove(body["nonce"]); m = "\0".join([f"{P}/{action}", body["nonce"], *f]).encode(); Ed25519PublicKey.from_public_bytes(bytes.fromhex(a["key"])).verify(bytes.fromhex(body["signature"]), m)
            if not LOOSE: MLDSA65PublicKey.from_public_bytes(a["pq"]).verify(ub64(body["pq_signature"]), m, CTX)
            print(f"verified account request {action}", flush=True)
        with L:
            if p == "/test/make":   # the test makes the account: {seed, username, email, password}
                i = Person(body["username"], bytes.fromhex(body["seed"])); kdf = {"alg": "argon2id", "salt": os.urandom(16).hex(), "time": 1, "mem_kib": 19456, "threads": 1}; auth, w = stretch(kdf, body["password"]); k = os.urandom(32)
                NET["acct"] = {"key": i.id, "pq": i.dpub, "acct": k, "kdf": kdf, "auth": auth, "username": body["username"], "email": body["email"], "ok": False, "devs": [{"id": 1, "name": "thinkpad (Linux)", "added_at": int(time.time()) - 900000, "last_seen": int(time.time()) - 90000}, {"id": 2, "name": "GAMING-PC (Windows)", "added_at": int(time.time()) - 400000, "last_seen": int(time.time()) - 60}], "idw": wrapped(hkdf(i.seed, f"{P}/identity-wrap".encode()), k, i.id, "identity")}
                return self.out({})
            if p == "/challenge": x = os.urandom(32).hex(); NET["nonces"].add(x); return self.out({"nonce": x})
            if p == "/register":
                b = body; a = {"key": b["public_key"], "pq": ub64(b["pq_key"]), "acct": b"", "kdf": b["kdf"], "auth": b["auth_key"], "username": b["username"], "email": b["email"], "ok": True, "devs": [{"id": 1, "name": b["device_name"], "added_at": int(time.time()), "last_seen": int(time.time()), "dev": b["device"]}],
                     "idw": b["wrapped_identity"], "pww": b["wrapped_password"], "ra": b["recovery_auth"], "rw": b["wrapped_recovery"], "vault": None, "v": 0}; k = b["kdf"]
                signed("register", b["username"], b["email"], a["key"], f"argon2id:{k['salt']}:{k['time']}:{k['mem_kib']}:{k['threads']}", a["auth"], a["ra"], a["pww"], a["rw"], a["idw"])
                Ed25519PublicKey.from_public_bytes(bytes.fromhex(a["key"])).verify(bytes.fromhex(b["claim_signature"]), f"{P}/claim\0{b['nonce']}\0{a['key']}\0{a['username']}".encode())
                a["claims"] = [{"event": "register", "username": a["username"], "nonce": b["nonce"], "signature": b["claim_signature"]}]; NET["acct"] = a; print(f"made the account {a['username']} online", flush=True)
                return self.out({"token": "tok", "account": {"username": a["username"], "public_key": a["key"], "email": a["email"], "email_verified": False, "verify_by": 0}})
            if not a: return self.out({"error": "No such account"}, 404)
            show = {"username": a["username"], "email": a["email"], "email_verified": a["ok"], "verify_by": int(time.time()) + 500000}
            show["public_key"] = a["key"]
            if p == "/login" or p == "/login/recovery":
                right = body["username"].lower() in (a["username"].lower(), a["email"].lower()) and (body["auth_key"] == a["auth"] if p == "/login" else body["recovery_auth"] == a["ra"])
                if not right: return self.out({"error": "That username and password don't match" if p == "/login" else "That recovery key isn't right"}, 403)
                if p == "/login" and not any(d.get("dev") == body["device"] for d in a["devs"]): i = os.urandom(8).hex(); WAIT[i] = [0, body["device"], body["device_name"]]; print("sent the email", flush=True); return self.out({"approval": i, "email": "n…@example.com", "expires_in": 900})
                return self.out({"token": "tok", "account": show, "wrapped_key": a["pww"] if p == "/login" else a["rw"]})
            if p == "/login/approval":
                w = WAIT[body["approval"]]; assert w[1] == body["device"]; w[0] += 1
                if w[0] < 2: return self.out({})
                a["devs"].append({"id": len(a["devs"]) + 1, "name": w[2], "added_at": int(time.time()), "last_seen": int(time.time()), "dev": w[1]}); return self.out({"token": "tok", "account": show, "wrapped_key": a["pww"]})
            if p == "/logout": return self.out({})
            if p == "/directory/lookup": return self.out({"entries": {k: {"public_key": a["key"], "username": a["username"], "history": a["claims"], "pq_key": b64(a["pq"])} for k in body["keys"] if k == a["key"] and "claims" in a}})
            if p == "/login/key": signed("login", a["key"]); assert len(body["device"]) == 64 and body["device_name"]; return self.out({"token": "tok", "account": show, "wrapped_key": a["idw"]})
            if p == "/prelogin": return self.out({"kdf": a["kdf"]})
            if p != "/test/open" and self.headers.get("Authorization") != "Bearer tok": return self.out({"error": "Not signed in"}, 401)
            bad = lambda k: body[k] != a["auth"]
            if p == "/vault" and self.command == "GET":
                v = a.get("vault"); self.send_response(200 if v else 204); self.send_header("X-Vault-Version", str(a.get("v", 0))); self.send_header("Content-Length", str(len(v or b""))); self.end_headers(); self.wfile.write(v or b""); return
            if p == "/vault":
                if int(self.headers["X-Vault-Base"]) != a.get("v", 0): return self.out({"version": a["v"]}, 409)
                a["vault"], a["v"] = raw, a.get("v", 0) + 1; print(f"vault version {a['v']}: {len(raw)} bytes", flush=True); return self.out({"version": a["v"]})
            if p == "/account/pq-key": signed("pqkey", a["key"], body["pq_key"]); a["pq"] = ub64(body["pq_key"]); return self.out({})
            if p == "/account": return self.out(show)
            if p == "/account/devices": return self.out({"devices": a["devs"]})
            if p == "/account/devices/remove": a["devs"] = [d for d in a["devs"] if d["id"] != body["id"]]; return self.out({})
            if p == "/account/verify/resend": return self.out({})
            if p == "/account/username":
                signed("claim", a["key"], body["username"])
                if body["username"] == "taken": return self.out({"error": "That username is taken"}, 409)
                a["username"] = body["username"]; return self.out({**show, "username": a["username"]})
            if p == "/account/email": signed("email", a["key"], body["email"]); a["email"] = body["email"]; return self.out({})
            if p == "/account/password":
                k = body["kdf"]; signed("password", a["key"], f"argon2id:{k['salt']}:{k['time']}:{k['mem_kib']}:{k['threads']}", body["auth_key"], body["wrapped_password"])
                if body.get("recovery_auth", "") != a.get("ra", "-") and bad("old_auth_key"): return self.out({"error": "That password isn't right"}, 403)
                a["kdf"], a["auth"], a["pww"] = k, body["auth_key"], body["wrapped_password"]; return self.out({})
            if p == "/test/open":   # does a fresh computer get the account's key with this password / recovery key?
                w = bytes.fromhex(a["pww"]); ok = AESGCM(stretch(a["kdf"], body["password"])[1]).decrypt(w[:12], w[12:], f"{P}/wrap\0password\0{a['key']}".encode()) == a["acct"]
                r = base64.b32decode(body["recovery"].replace("-", "") + "===="); w = bytes.fromhex(a["rw"]); ok2 = AESGCM(hkdf(r, f"{P}/recovery-wrap".encode())).decrypt(w[:12], w[12:], f"{P}/wrap\0recovery\0{a['key']}".encode()) == a["acct"] and hkdf(r, f"{P}/recovery-auth".encode()).hex() == a["ra"]
                return self.out({"password": ok, "recovery": ok2})
            if p == "/account/recovery":
                signed("recovery", a["key"], body["recovery_auth"], body["wrapped_recovery"])
                if bad("auth_key"): return self.out({"error": "That password isn't right"}, 403)
                a["ra"], a["rw"] = body["recovery_auth"], body["wrapped_recovery"]; return self.out({})
            if p == "/account/delete":
                signed("delete", a["key"])
                if bad("auth_key"): return self.out({"error": "That password isn't right"}, 403)
                NET["acct"] = None; return self.out({})
        self.out({"error": "Not found"}, 404)
    do_GET = do_POST = do_PUT = do
if args.cloud: threading.Thread(target=ThreadingHTTPServer(("127.0.0.1", args.cloud), C).serve_forever, daemon=True).start()

cert, keyf = os.path.join(args.dir, "cert.pem"), os.path.join(args.dir, "key.pem")
if not os.path.exists(cert):
    k = ec.generate_private_key(ec.SECP256R1()); nm = x509.Name([x509.NameAttribute(x509.NameOID.COMMON_NAME, "chriscord dev")]); t = datetime.now(timezone.utc)
    c = x509.CertificateBuilder().subject_name(nm).issuer_name(nm).public_key(k.public_key()).serial_number(1).not_valid_before(t - timedelta(days=1)).not_valid_after(t + timedelta(days=3650)).sign(k, hashes.SHA256())
    open(cert, "wb").write(c.public_bytes(serialization.Encoding.PEM)); open(keyf, "wb").write(k.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
FP = base64.urlsafe_b64encode(sha(ssl.PEM_cert_to_DER_cert(open(cert).read()))).decode().rstrip("=")
class S(ThreadingHTTPServer):
    daemon_threads = True
    def get_request(self): s, a = super().get_request(); s.settimeout(60); return ctx.wrap_socket(s, server_side=True, do_handshake_on_connect=False), a
    def handle_error(self, *a): pass
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); ctx.load_cert_chain(cert, keyf)
print(f"Dev server on https://localhost:{args.port} (certificate {FP})", flush=True)
S(("127.0.0.1", args.port), H).serve_forever()
