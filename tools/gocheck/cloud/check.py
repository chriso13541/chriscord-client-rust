import json, os, queue, re, shutil, subprocess, sys, threading, time
go, rust, cloud, t = sys.argv[1:]; n = 0
def G(home, *a):
    r = subprocess.run([go, *a], env={**os.environ, "XDG_CONFIG_HOME": f"{t}/{home}", "CHRISCORD_CLOUD": cloud}, capture_output=True, text=True, timeout=90)
    o = dict(l.split(" ", 1) for l in r.stdout.splitlines() if " " in l); assert "error" not in o, o["error"] + r.stderr; assert r.returncode == 0, r.stderr; return o
class R:
    def __init__(s, home):
        s.dir = f"{t}/{home}"; s.p = subprocess.Popen([rust, "--cli"], env={**os.environ, "CHRISCORD_CONFIG": s.dir, "XDG_CACHE_HOME": f"{t}/c", "CHRISCORD_CLOUD": cloud}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True); s.q = queue.Queue(); s.log = []
        threading.Thread(target=lambda: [s.q.put(l.rstrip("\n")) for l in s.p.stdout], daemon=True).start()
    def say(s, l): s.p.stdin.write(l + "\n"); s.p.stdin.flush()
    def wait(s, pat, secs=40):
        end = time.time() + secs
        while True:
            try: l = s.q.get(timeout=max(.01, end - time.time()))
            except queue.Empty: sys.exit(f"FAILED waiting for {pat!r}:\n" + "\n".join(s.log))
            s.log.append(l); m = re.search(pat, l)
            if m: return m
    def file(s, n, slug=None): return json.load(open(f"{s.dir}/accounts/{slug or os.listdir(s.dir + '/accounts')[0]}/{n}"))
def ok(x): print("ok  ", x)
# Put online here; signed in to by the Go client.
a = R("ra"); a.say("create rusty passphrase1"); slug = a.wait("slug (.*)").group(1)[:16]; key = a.log[-1].split()[1]; a.wait("^servers ")
json.dump([{"domain": "rust.example.com", "server_key": "jk", "display_name": "From Rust", "last_username": "rusty"}], open(f"{t}/ra/accounts/{slug}/servers.json", "w"))
json.dump({"spellcheck": False, "appearance": {"accent": "#e0703a"}, "later": [1, 2.5, "<&>"]}, open(f"{t}/ra/accounts/{slug}/client-settings.json", "w"))
a.say("goonline rusty Rusty@Example.com first-password"); rec = a.wait(r'recovery Ok\("(.*)"\)').group(1); a.wait("synced Ok"); ok("made online by this client")
g = G("g1", "signin", "rusty", "first-password"); assert g["account"].split()[0] == key
assert json.loads(g["settings"])["appearance"]["accent"] == "#e0703a" and json.loads(g["settings"])["later"] == [1, 2.5, "<&>"], g["settings"]
assert [s["domain"] for s in json.loads(g["servers"])] == ["rust.example.com"], g["servers"]; ok("the Go client signs in to it, after the email, and has its settings and servers")
g = G("g2", "recover", "rusty@example.com", rec, "second-password"); assert g["account"].split()[0] == key; ok("the Go client recovers it with the recovery key made here")
a.say("sync"); a.wait("synced Ok"); a.p.kill()
# …and back here with the key and password the Go client made.
b = R("rb"); b.say("signin rusty second-password"); b.wait("waiting "); b.wait("unlocked rusty"); b.wait("synced Ok"); assert b.file("client-settings.json")["later"] == [1, 2.5, "<&>"]; b.p.kill()
b = R("rb"); b.wait("unlocked rusty"); ok("signed in here again with the password the Go client set — and still signed in after a restart")
b.say("logout"); b.wait("accounts"); b.p.kill(); b = R("rb"); b.wait("accounts"); time.sleep(1); assert not any("unlocked" in l for l in b.q.queue); ok("logging out ends that"); b.p.kill()
c = R("rc"); c.say(f"signin rusty third-password {g['recovery']}"); r3 = c.wait(r'recovery Ok\("(.*)"\)').group(1); c.wait("unlocked rusty"); ok("recovered here with the key the Go client made")
g = G("g3", "signin", "rusty", "third-password"); assert g["account"].split()[0] == key and G("g4", "recover", "rusty", r3, "fourth-password")["account"].split()[0] == key; ok("the Go client takes the new password, and the new recovery key"); c.p.kill()
S = lambda d, u, k="key": {"domain": d, "server_key": k + "-" + d, "display_name": d.title(), "last_username": u}
# An online account from before lists were per account: what it synced comes back, and nothing from the shared list (or its join keys) goes with it.
f = R("re"); f.say("create bob passphrase1"); f.wait("^servers "); f.p.kill(); f = R("rf"); f.say("signin rusty fourth-password"); f.wait("synced Ok"); f.p.kill(); p = f"{t}/rf/accounts/{slug}"; mine = json.load(open(f"{p}/servers.json")); assert [s["domain"] for s in mine] == ["rust.example.com"], mine
os.remove(f"{p}/servers.json"); shutil.copytree(f"{t}/re/accounts", f"{t}/rf/accounts", dirs_exist_ok=True); json.dump([S("bobs-secret.net", "bob"), S("extra.net", "rusty")], open(f"{t}/rf/chriscord_servers.json", "w"))
f = R("rf"); f.wait("unlocked rusty"); f.wait("synced Ok"); f.p.kill(); got = sorted(s["domain"] for s in json.load(open(f"{p}/servers.json"))); assert got == ["rust.example.com"] and not os.path.exists(f"{t}/rf/chriscord_servers.json"), got
g = G("g9", "signin", "rusty", "fourth-password"); assert sorted(s["domain"] for s in json.loads(g["servers"])) == got and "secret" not in g["servers"], g["servers"]; ok("an online account keeps what it synced, and never gets another account's servers")
# Put online by the Go client; signed in to here.
g = G("g5", "link", "passphrase2", "gopher", "go@example.com", "first-password"); key = g["account"].split()[0]
d = R("rd"); d.say("signin go@example.com wrong-password"); d.wait("failed That username and password don't match"); d.say("signin go@example.com first-password"); d.wait(f"slug {key}"); d.wait("unlocked gopher"); d.wait("synced Ok")
assert d.file("client-settings.json")["notes"]["a"] == [1, 2.5, "<&>"] and d.file("servers.json")[0]["domain"] == "go.example.com"; ok("one made online by the Go client signs in here, with its settings and servers")
# A change here reaches the Go client and nothing of its own is lost.
p = f"{t}/rd/accounts/{key[:16]}/client-settings.json"; j = json.load(open(p)); j["spellcheck"] = True; time.sleep(1.1); json.dump(j, open(p, "w")); d.say("sync"); d.wait("synced Ok")
g = G("g5", "signin", "gopher", "first-password"); s = json.loads(g["settings"]); assert s["spellcheck"] is True and s["notes"]["a"] == [1, 2.5, "<&>"], s; ok("a setting changed here reaches the Go client, the rest untouched"); d.p.kill()
# Accounts in one folder each have their own servers, and both clients make the same of the list they used to share.
two = f"{t}/two/chriscord"; e = R("two/chriscord"); e.say("create ann passphrase1"); ann = e.wait("slug (.*)").group(1)[:16]; e.wait("^servers "); e.p.kill()
for who in ("Go", "Rust"):
    if os.path.exists(f"{two}/accounts/{ann}/servers.json"): os.remove(f"{two}/accounts/{ann}/servers.json")
    json.dump([S("a.net", "ann"), S("b.net", "bob")], open(f"{two}/chriscord_servers.json", "w")); open(f"{two}/accounts/{ann}/old_servers_dismissed", "w").write("1")
    if who == "Go": assert json.loads(G("two", "lists", ann)["servers"]) == []
    else: r = R("two/chriscord"); r.say(f"unlock {ann} passphrase1"); assert not r.wait("^servers (.*)").group(1).strip(); r.p.kill()
    assert json.load(open(f"{two}/accounts/{ann}/servers.json")) == [] and not os.path.exists(f"{two}/chriscord_servers.json") and not os.path.exists(f"{two}/accounts/{ann}/old_servers_dismissed"), who
ok("the old shared list goes, and isn't carried over, by either")
print("All passed")
