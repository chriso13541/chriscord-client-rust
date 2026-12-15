"""The few definitions cloud.go needs from files that pull in the whole app."""
import re, sys
S = sys.argv[1]
def cut(f, kind, n):
    p = {"func": r"^(func %s\(.*?^})", "type": r"^(type %s struct \{.*?^})"}[kind]
    m = re.search(p % re.escape(n), open(f"{S}/{f}").read(), re.M | re.S)
    return m.group(1) if m else sys.exit(f"{f} has no {kind} {n} any more")
print('package main\nimport ("bytes";"crypto/rand";"encoding/hex";"encoding/json";"net";"net/url";"os";"path/filepath";"runtime";"strings";"sync")\nvar _ = url.Parse\nvar deviceMu sync.Mutex')
print(re.search(r'^\s*(?:const )?(pqSuite\s*=.*)$', open(f"{S}/pqcrypt.go").read(), re.M).group(1).join(["const ", ""]))
print(re.search(r'deviceFile\s*=\s*("[^"]+")', open(f"{S}/device.go").read()).group(1).join(["const deviceFile = ", ""]))
for f, k, n in [("types.go", "type", "SavedServer"), ("types.go", "type", "AccountView"), ("types.go", "type", "AccountSummary"), ("pqcrypt.go", "func", "encBundleMessage"), ("servertls.go", "func", "hostPortOf"), ("device.go", "func", "thisDevice"), ("device.go", "func", "deviceName")]: print(cut(f, k, n))
