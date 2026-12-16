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
# An online account from before: what it synced stays, and nobody else's servers (or their join keys) go with it.
f = R("re"); f.say("create bob passphrase1"); f.wait("^servers "); f.p.kill(); f = R("rf"); f.say("signin rusty fourth-password"); f.wait("synced Ok"); f.p.kill(); p = f"{t}/rf/accounts/{slug}"; mine = json.load(open(f"{p}/servers.json")); assert [s["domain"] for s in mine] == ["rust.example.com"], mine
os.remove(f"{p}/servers.json"); shutil.copytree(f"{t}/re/accounts", f"{t}/rf/accounts", dirs_exist_ok=True); json.dump([S("bobs-secret.net", "bob"), S("extra.net", "rusty")], open(f"{t}/rf/chriscord_servers.json", "w"))
f = R("rf"); f.wait("unlocked rusty"); f.wait("synced Ok"); f.p.kill(); got = sorted(s["domain"] for s in json.load(open(f"{p}/servers.json"))); assert got == ["extra.net", "rust.example.com"], got
g = G("g9", "signin", "rusty", "fourth-password"); assert sorted(s["domain"] for s in json.loads(g["servers"])) == got and "secret" not in g["servers"], g["servers"]; ok("an online account keeps what it synced, and never gets another account's servers")
# Put online by the Go client; signed in to here.
g = G("g5", "link", "passphrase2", "gopher", "go@example.com", "first-password"); key = g["account"].split()[0]
d = R("rd"); d.say("signin go@example.com wrong-password"); d.wait("failed That username and password don't match"); d.say("signin go@example.com first-password"); d.wait(f"slug {key}"); d.wait("unlocked gopher"); d.wait("synced Ok")
assert d.file("client-settings.json")["notes"]["a"] == [1, 2.5, "<&>"] and d.file("servers.json")[0]["domain"] == "go.example.com"; ok("one made online by the Go client signs in here, with its settings and servers")
# A change here reaches the Go client and nothing of its own is lost.
p = f"{t}/rd/accounts/{key[:16]}/client-settings.json"; j = json.load(open(p)); j["spellcheck"] = True; time.sleep(1.1); json.dump(j, open(p, "w")); d.say("sync"); d.wait("synced Ok")
g = G("g5", "signin", "gopher", "first-password"); s = json.loads(g["settings"]); assert s["spellcheck"] is True and s["notes"]["a"] == [1, 2.5, "<&>"], s; ok("a setting changed here reaches the Go client, the rest untouched"); d.p.kill()
# Accounts in one folder each have their own servers, and both clients make the same of the list they used to share.
old = [S("a.net", "Ann"), S("https://b.net", "bob"), S("c.net", ""), S("A.net/", "bob"), {**S("e.net", "ann"), "custom_name": "Mine"}]
two = f"{t}/two/chriscord"; e = R("two/chriscord"); e.say("create ann passphrase1"); ann = e.wait("slug (.*)").group(1)[:16]; e.say("create bob passphrase1"); bob = e.wait("slug (.*)").group(1)[:16]; e.wait("unlocked bob"); e.wait("^servers "); e.p.kill()
for a_ in (ann, bob): os.remove(f"{two}/accounts/{a_}/servers.json")
json.dump(old, open(f"{two}/chriscord_servers.json", "w")); shutil.copytree(f"{t}/two", f"{t}/two2"); want = {}
for who, slug_ in (("ann", ann), ("bob", bob)):
    g = G("two", "lists", slug_); want[who] = ([s["domain"] for s in json.loads(g["servers"])], [s["domain"] for s in json.loads(g["old"]) or []])
    r = R("two2/chriscord"); r.say(f"unlock {slug_} passphrase1"); m = r.wait(r"^servers (.*) \| old (.*)"); assert (m[1].split(), m[2].split()) == want[who], (m[0], want[who])
    r.p.kill(); assert json.load(open(f"{two}/accounts/{slug_}/servers.json")) == json.load(open(f"{two}2/accounts/{slug_}/servers.json".replace("/two/chriscord2", "/two2/chriscord"))), "the files differ"
ok(f"a shared list's split the same way by both: {want}")
r = R("two/chriscord"); r.say(f"unlock {ann} passphrase1"); r.wait("^servers "); r.say("oldservers https://b.net"); m = r.wait(r"^servers (.*) \| old (.*)"); assert m[1].split() == want["ann"][0] + ["https://b.net"] and not m[2]; assert os.path.exists(f"{two}/chriscord_servers.json"); r.say("logout"); r.wait("accounts"); r.p.kill()
g = G("two", "lists", ann); assert json.loads(g["servers"])[-1]["server_key"] == "key-https://b.net" and not json.loads(g["old"]), g; assert json.loads(G("two", "lists", bob)["old"]); assert json.loads(g["servers"])[-1]["last_username"] == ""; r = R("two/chriscord"); r.say(f"unlock {bob} passphrase1"); r.wait("^servers "); r.say("oldservers"); r.wait("^servers .*old $"); r.p.kill(); assert not os.path.exists(f"{two}/chriscord_servers.json"); ok("what's added back or turned down here is so for the Go client, and only for that account")
print("All passed")
