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
cp "$go_client/pqcrypt.go" "$go_client/roster.go" "$go_client/botproto.go" "$go_client/lane.go" "$go_client/e2ee_frame.go" "$t"; cp "$here/main.go.txt" "$t/main.go"
python3 "$here/extract.py" "$go_client" > "$t/parts.go"
cd "$t"; go mod init gocheck >/dev/null 2>&1
if go mod tidy >/dev/null 2>&1; then go build -o gx .
else # no Go module proxy: Debian's and Ubuntu's golang-golang-x-crypto-dev does as well
  rm -f go.mod; mkdir -p gp/src/gocheck; cp -- *.go gp/src/gocheck; ln -s /usr/share/gocode/src/golang.org gp/src/golang.org
  (cd gp/src/gocheck && GO111MODULE=off GOPATH="$t/gp" go build -o "$t/gx" .)
fi
export CHRISCORD_CONFIG="$t/config"
for i in 1 2 3; do
  ./gx > vectors; "$here/../../target/release/chriscord-rust" --go-vectors < vectors > sealed 2> log || { tail -5 log; exit 1; }
  tail -1 log; ./gx open < sealed
done
# A bot made here must be one the Go client (and the servers, which share its
# rules) takes: its certificate, token and link.
{ echo "create tester passphrase1"; sleep 2; printf '%s\n' 'bots bot-new {"name":"Crab & <Co>","about":"Says “hi” — keeps nothing.\nSee https://example.com/?a=1&b=2","perms":65541}'; sleep 1; } | "$here/../../target/release/chriscord-rust" --cli 2>/dev/null | sed -n 's/^answer bot-new *ok //p' > bot
./gx bot < bot
# A plugin's encrypted lane, opened from here and taken by lane.go's own
# plugin side, and its answer opened here.
mkfifo back; "$here/../../target/release/chriscord-rust" --go-lane < back | ./gx lane > back
# Calls: each side's hello, sending key, sound and picture frames opened by the other.
rm back; mkfifo back; "$here/../../target/release/chriscord-rust" --go-call < back | ./gx call > back
# A member list started, changed and turned down from here.
"$here/../../target/release/chriscord-rust" --go-list | ./gx list
