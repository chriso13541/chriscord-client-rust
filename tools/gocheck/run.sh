#!/bin/sh
# Checks this client against the Go client's own source: its functions are
# taken from a checkout, built into a small program, and the two open each
# other's messages, key boxes and files, and work out random member lists.
#   tools/gocheck/run.sh ../chriscord-client-go      (after cargo build --release)
# Run it whenever the Go client's crypto or roster.go changes. Needs Go 1.24+,
# Python 3 and, the first time, the network (golang.org/x/crypto).
set -e
go_client=$(cd "${1:?where is chriscord-client-go?}" && pwd); here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
cp "$go_client/pqcrypt.go" "$go_client/roster.go" "$go_client/botproto.go" "$t"; cp "$here/main.go.txt" "$t/main.go"
python3 "$here/extract.py" "$go_client" > "$t/parts.go"
cd "$t"; go mod init gocheck >/dev/null 2>&1; go mod tidy >/dev/null 2>&1; go build -o gx .
export CHRISCORD_CONFIG="$t/config"
for i in 1 2 3; do
  ./gx > vectors; "$here/../../target/release/chriscord-rust" --go-vectors < vectors > sealed 2> log || { tail -5 log; exit 1; }
  tail -1 log; ./gx open < sealed
done
# A bot made here must be one the Go client (and the servers, which share its
# rules) takes: its certificate, token and link.
{ echo "create tester passphrase1"; sleep 2; echo 'bots bot-new {"name":"Crab & <Co>","about":"Says “hi” — keeps nothing.\nSee https://example.com/?a=1&b=2","perms":65541}'; sleep 1; } | "$here/../../target/release/chriscord-rust" --cli 2>/dev/null | sed -n 's/^answer bot-new *ok //p' > bot
./gx bot < bot
