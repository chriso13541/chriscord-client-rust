#!/usr/bin/env python3
"""End-to-end test of the client's engine (`chriscord-rust --cli`) against
tools/devserver.py. Run after `cargo build --release`."""
import hashlib, json, os, queue, re, shutil, subprocess, sys, tempfile, threading, time
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id
here = os.path.dirname(os.path.abspath(__file__)); exe = os.path.join(here, "..", "target", "release", "chriscord-rust")
tmp = tempfile.mkdtemp(); PORT = 17071; DOM = f"localhost:{PORT}"
class Proc:
    def __init__(s, cmd, **env):
        s.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env={**os.environ, **env}); s.q = queue.Queue(); s.log = []
        def rd():
            for l in s.p.stdout: s.q.put(l.rstrip("\n"))
            s.q.put(None)
        threading.Thread(target=rd, daemon=True).start()
    def say(s, l): s.p.stdin.write(l + "\n"); s.p.stdin.flush()
    def wait(s, pat, t=12):
        end = time.time() + t
        while True:
            try: l = s.q.get(timeout=max(.01, end - time.time()))
            except queue.Empty: l = None
            if l is None: print("\n".join(s.log[-25:])); other = c if s is srv else srv; time.sleep(.3); print("--- the other side:", *(other.log + [x for x in other.q.queue if x])[-25:], sep="\n"); sys.exit(f"FAILED waiting for {pat!r}")
            s.log.append(l); m = re.search(pat, l)
            if m: return m
    def all(s, *pats):
        """All of these, in any order."""
        from_ = len(s.log)
        for p in pats:
            if not any(re.search(p, l) for l in s.log[from_:]): s.wait(p)
    def stop(s): s.p.kill(); s.p.wait()
def ok(x): print("ok  ", x)
def server(d="srv"): s = Proc([sys.executable, os.path.join(here, "devserver.py"), "--port", str(PORT), "--dir", os.path.join(tmp, d), "--cloud", str(PORT + 1)]); s.wait("Dev server on"); return s
def client(d="cfg"): return Proc([exe, "--cli"], CHRISCORD_CONFIG=os.path.join(tmp, d), XDG_CACHE_HOME=os.path.join(tmp, "cache"), HOME=os.path.join(tmp, "home"))
try:
    srv, c = server(), client()
    c.say("create chris hunter2"); c.wait("unlocked chris")
    slug = os.listdir(os.path.join(tmp, "cfg", "accounts"))[0]; d = os.path.join(tmp, "cfg", "accounts", slug)
    j = json.load(open(os.path.join(d, "identity.json"))); h = bytes.fromhex
    k = Argon2id(salt=h(j["kdf_salt"]), length=32, iterations=j["kdf_time"], lanes=j["kdf_threads"], memory_cost=j["kdf_memory_kib"]).derive(b"hunter2")
    seed = AESGCM(k).decrypt(h(j["nonce"]), h(j["ciphertext"]), None); assert Ed25519PrivateKey.from_private_bytes(seed).public_key().public_bytes_raw().hex() == j["public_key"] and slug == j["public_key"][:16]
    assert oct(os.stat(os.path.join(d, "identity.json")).st_mode)[-3:] == "600"; ok("account file opens with other crypto")
    c.say("unlock " + slug + " wrong"); c.wait("failed Incorrect passphrase"); ok("wrong passphrase refused")
    c.say(f"connect {DOM}"); c.wait("connected .*as chris"); srv.wait("verified join"); srv.wait("verified published keys"); ok("join v2 and published keys verified")
    c.wait(r"people .*bob~"); srv.all("verified status of chris: online", "verified key shared by chris with erin \\(@presence"); c.wait('warning ""'); ok("statuses: bob's away shows, ours verified")
    c.say("open b1"); c.wait(r"history b1 50"); c.wait("locked=0 ok=49"); ok("history opens")
    c.say("send b1 hello 🦀 <b>&"); srv.wait(r"verified message from chris in b1 \(generation 1\): 'hello 🦀 <b>&'"); mid = c.wait(r"message (\S+) chris Ok").group(1); c.wait("message .* alice Ok"); ok("message verified, answer opens")
    c.say(f"edit b1 {mid} changed"); srv.wait("verified message .*'changed'"); c.wait(f"edited {mid} Ok \"changed\""); ok("edit")
    c.say(f"react {mid} 👍"); c.wait(f"reaction {mid} 👍 chris true"); c.say(f"del {mid}"); c.wait(f"deleted {mid}"); ok("reaction, delete")
    for n in (0, 1, 65536, 65537, 5_000_001):
        f = os.path.join(tmp, f"né {n}.png"); open(f, "wb").write(os.urandom(n)); h8 = hashlib.sha256(open(f, "rb").read()).hexdigest()[:16]
        c.say("upload " + f); m = c.wait(r"uploaded 1 (\{.*\})", 30).group(1); d = json.loads(m); assert d["n"] == f"né {n}.png" and d["m"] == "image/png" and d["z"] == n
        c.say("sendfiles b1 " + json.dumps([d], separators=(",", ":"), ensure_ascii=False).replace("né ", "né\u00a0") + " here"); srv.wait(f"verified file .* {n} bytes .*sha={h8}"); c.wait("message .* chris Ok files=1")
        home = os.path.join(tmp, "home"); os.makedirs(os.path.join(home, "Downloads"), exist_ok=True); c.say("save " + m); p = c.wait("saving (.*)").group(1); c.wait("^saved"); assert open(p, "rb").read() == open(f, "rb").read(); os.remove(p)
    assert os.listdir(os.path.join(home, "Downloads")) == []; ok("files: sent, opened by the server's crypto, saved back the same")
    f = os.path.join(tmp, "big.bin"); open(f, "wb").truncate(21 << 20); c.say("upload " + f); c.wait("uploadfailed 1 Too large: “big.bin” is 21 MB — this server takes files up to 20 MB"); c.say("upload " + tmp); c.wait("uploadfailed 1 .*folder"); ok("too large and folders refused")
    c.wait("emoji ferris gopher", .1) if any("emoji ferris" in l for l in list(c.q.queue) if l) else None; assert any("emoji ferris gopher" in l for l in c.log); c.say("emojipicture 11111111-2222-4333-8444-555555555555"); c.wait("emojipicture 1111.* [0-9]+"); ok("server emoji")
    c.say("send b1 !rotate"); srv.wait("!rotate"); c.say("send b1 after"); srv.wait(r"verified new key \(generation 2\) for b1 by chris, 4 boxes"); srv.wait(r"generation 2\): 'after'"); ok("new key after someone loses access")
    c.say("send b1 !pending"); srv.wait("verified key shared by chris with erin"); ok("keys shared with a newcomer")
    c.say("open b2"); c.wait("alice Forged .*signature doesn't check out"); ok("forged message flagged")
    # Searching: page by page, newest first, until there are 25 or that's all.
    c.say("search pelican"); seen = []
    while True:
        seen.append(c.wait(r"found (\d+) searched=(\d+)/(-?\d+) busy=(\w+) done=(\w+)").groups())
        if seen[-1][3] == "false": break
    assert sum(int(x[0]) for x in seen) == 12 and seen[-1][4] == "true" and len(seen) >= 3, seen
    c.say("search from:erin pelican before:2020-01-01"); assert c.wait(r"found (\d+) .*done=true"); c.say("search old message"); assert c.wait(r"found (\d+) .*busy=(\w+) done=(\w+)").group(3) == "false"; c.say("search has:nope"); c.wait("badsearch has:nope isn"); ok("search: by words and filters, in steps")
    c.say("search pelican project from:alice"); old = c.wait(r"^  (\S+) alice Ok").group(1); c.say(f"around b1 {old}"); assert int(c.wait(rf"around {old} (\d+)").group(1)) == 51; c.say("pins b1"); assert int(c.wait(r"pins (\d+)").group(1)) == 2; ok("jumping to an old message, pins")
    c.say('command music play {"board":"b1","args":{"song":"a b"}}'); srv.wait('plugin command .*"data": {"song": "a b"}'); c.wait('reply music b1 false "Ran play'); ok("plugin command and its answer")
    # What the menus and settings ask for.
    ans = lambda ok="ok": c.wait(rf"answer (\S+) (\S*) {ok} ?(.*)")
    c.say("api GET /api/roles"); assert json.loads(ans().group(3))["permissions_version"] == 5
    c.say(f"api PUT /api/messages/erin-joins-4/pin"); ans(); c.say('api POST /api/manage/boards {"room_id":"r1","name":"new-one","private":false,"role_ids":[]}'); srv.wait("manage POST boards .*new-one"); ans(); c.wait("rooms General:b1,b2,.{36} "); ok("roles, pins, making a channel")
    c.say('say {"type":"set_nickname","nickname":"Chris N"}'); srv.wait("nickname of chris: 'Chris N'"); c.say('say {"type":"voice_move","target":"bob","board_id":"v2"}'); srv.wait("voice order .*v2.*bob"); ok("nicknames, moving people")
    c.say("zip " + json.dumps([json.loads(m), {**json.loads(m), "z": 5000001}], ensure_ascii=False)); p = c.wait("toast Saved to (.*zip)", 30).group(1); import zipfile; z = zipfile.ZipFile(p); assert z.testzip() is None and [(i.filename, i.file_size) for i in z.infolist()] == [("né 5000001.png", 5000001), ("né 5000001 (2).png", 5000001)], z.infolist(); assert hashlib.sha256(z.read(z.namelist()[1])).hexdigest()[:16] == h8; os.remove(p); ok("several files as one .zip")
    b64u = lambda t: __import__("base64").urlsafe_b64decode(t + "=" * (-len(t) % 4))
    c.say('bots bot-new {"name":"Crab & <Co>","about":"Says hi. Keeps nothing. “ok”","perms":257}'); j = json.loads(c.wait("answer bot-new .*ok (.*)").group(1)); raw = b64u(j["token"].removeprefix("ccbot_1_")); cert = json.loads(raw[32:]); bot = Ed25519PrivateKey.from_private_bytes(raw[:32])
    assert cert["bot_key"] == bot.public_key().public_bytes_raw().hex() and j["bot"]["permissions"] == 1, j; me = Ed25519PrivateKey.from_private_bytes(seed).public_key()
    me.verify(h(cert["sig"]), b"chriscord-bot-v1/cert\0" + "\0".join([cert["bot_key"], cert["name"], cert["description"], cert["maker_key"], str(cert["created"])]).encode()); assert "ccbot" not in open(os.path.join(tmp, "cfg", "accounts", slug, "bots.json")).read()
    c.say(f'bots bot-forget {{"key":"{cert["bot_key"]}"}}'); ans("error"); c.say(f'bots bot-revoke {{"key":"{cert["bot_key"]}"}}'); srv.wait("verified the end of bot"); c.wait("answer bot-revoke .*One server dropped it"); c.say(f'bots bot-forget {{"key":"{cert["bot_key"]}"}}'); ans(); ok("bots: made, certified, revoked, forgotten")
    # The online account.
    from urllib.request import Request, urlopen
    net = lambda p, j: json.load(urlopen(Request(f"http://127.0.0.1:{PORT + 1}/api/v1{p}", json.dumps(j).encode())))
    net("/test/make", {"seed": seed.hex(), "username": "chris", "email": "c@example.com", "password": "first password"}); ad = os.path.join(tmp, "cfg", "accounts", slug); json.dump({"server": f"http://127.0.0.1:{PORT + 1}", "username": "chris"}, open(os.path.join(ad, "cloud.json"), "w"))
    on = lambda w, j, want="ok": (c.say(f"online {w} {json.dumps(j)}"), c.wait(rf"answer online {w} {want} ?(.*)", 30).group(1))[1]
    r = json.loads(on("status", {})); assert len(r["devices"]) == 2 and r["account"]["email"] == "c@example.com"; assert len(json.loads(on("devices.remove", {"id": 1}))["devices"]) == 1
    on("password", {"old": "wrong", "new": "second password"}, "error"); on("password", {"old": "first password", "new": "second password"}); rec = json.loads(on("recovery", {"password": "second password"}))["said"]; assert net("/test/open", {"password": "second password", "recovery": rec}) == {"password": True, "recovery": True}
    on("username", {"name": "taken"}, "error"); on("username", {"name": "no spaces"}, "error"); on("username", {"name": "chris2"}); assert json.load(open(os.path.join(ad, "account.json")))["username"] == "chris2"; on("email", {"email": "nope"}, "error"); on("email", {"email": "New@Example.com"}); on("username", {"name": "chris"})
    on("delete", {"password": "wrong"}, "error"); on("delete", {"password": "second password"}); assert not os.path.exists(os.path.join(ad, "cloud.json")); ok("online account: name, email, password and recovery key open with other crypto")
    c.say("send b1 !drop"); c.wait("dropped"); c.wait("connected"); c.say("send b1 back"); srv.wait("'back'"); ok("reconnects after the connection drops")
    pins = json.load(open(os.path.join(tmp, "cfg", "server_certs.json"))); assert list(pins) == [DOM]
    keys = json.load(open(os.path.join(tmp, "cfg", "pq_identities.json"))); assert len(keys["keys"]) == 4 and keys["servers"] == {DOM: True}; ok("pins saved")
    c.say("send b1 !kick"); c.wait("failed You were removed from this server: testing"); ok("a kick says why")
    # Its key, as a folder and as a .zip, opens on another computer — with the right passphrase.
    import zipfile as zf; z = os.path.join(tmp, "key.zip"); w = zf.ZipFile(z, "w"); [w.write(os.path.join(ad, f), "acct/" + f) for f in ("identity.json", "account.json")]; w.close()
    for i, src in enumerate((z, ad)):
        c.stop(); c = client(f"imp{i}"); c.say(f"import {src} wrong"); c.wait("failed Incorrect passphrase"); assert not os.path.exists(os.path.join(tmp, f"imp{i}", "accounts")); c.say(f"import {src} hunter2"); c.wait("unlocked chris")
        c.stop(); c = client(f"imp{i}"); c.wait("unlocked chris"); c.say("logout"); c.wait("accounts"); c.stop(); c = client(f"imp{i}"); c.wait("accounts"); c.say("quit")
    ok("importing an account; staying signed in until you log out")
    c.stop(); srv.stop()
    # The same certificate, but a member list that was started over.
    srv, c = server(), client(); c.say(f"unlock {slug} hunter2"); c.wait("unlocked"); c.say(f"connect {DOM}"); c.wait("warning .*member list was started over"); c.say("open b1"); c.wait("history")
    c.say("send b1 secret"); c.wait("sendfailed Couldn't encrypt the message: this server's member list was started over"); ok("replaced member list: nothing is sent"); c.stop(); srv.stop()
    # A different certificate on the same address.
    srv, c = server("other"), client(); c.say(f"unlock {slug} hunter2"); c.wait("unlocked"); c.say(f"connect {DOM}"); c.wait("failed .*certificate has changed"); ok("changed certificate refused")
    c.say(f"connect http://{DOM}"); c.wait("failed .*certificate has changed"); ok("no falling back to plain http"); c.stop(); srv.stop()
    print("All passed")
finally: shutil.rmtree(tmp, ignore_errors=True); [x.stop() for x in (globals().get("srv"), globals().get("c")) if x]
