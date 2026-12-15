#!/bin/sh
# Checks the online account against the Go client's own code: an account put
# online by either client has to be one the other can sign in to, sync with
# and recover, through tools/devserver.py's pretend chriscord.app.
#   tools/gocheck/cloud/run.sh ../chriscord-client-go      (after cargo build --release)
# Needs Go, Python 3 with `cryptography`, and golang.org/x/crypto (Debian's
# golang-golang-x-crypto-dev does).
set -e
go_client=$(cd "${1:?where is chriscord-client-go?}" && pwd); here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d); trap 'rm -rf "$t"; [ -z "$pid" ] || kill $pid' EXIT
s="$t/gp/src"; mkdir -p "$s/gocloud" "$s/github.com/wailsapp/wails/v2/pkg/runtime" "$s/github.com/cloudflare/circl/sign/mldsa/mldsa65"; ln -s /usr/share/gocode/src/golang.org "$s/golang.org"
cp "$here/runtime.go.txt" "$s/github.com/wailsapp/wails/v2/pkg/runtime/r.go"; cp "$here/mldsa65.go.txt" "$s/github.com/cloudflare/circl/sign/mldsa/mldsa65/m.go"
for f in cloud cloudproto account storage pqsign; do cp "$go_client/$f.go" "$s/gocloud"; done
cp "$here/main.go.txt" "$s/gocloud/main.go"; python3 "$here/parts.py" "$go_client" > "$s/gocloud/parts.go"
(cd "$s/gocloud" && GOTOOLCHAIN=local GO111MODULE=off GOPATH="$t/gp" go build -o "$t/gocloud" .)
DEV_LOOSE_PQ=1 python3 "$here/../../devserver.py" --port 17181 --cloud 17182 --dir "$t/dev" > "$t/service" 2>&1 & pid=$!
sleep 3
python3 "$here/check.py" "$t/gocloud" "$here/../../../target/release/chriscord-rust" http://127.0.0.1:17182 "$t" || { tail -20 "$t/service"; exit 1; }
