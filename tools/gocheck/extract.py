"""Prints a Go file holding the functions and types gocheck needs, cut out of a
chriscord-client-go checkout (the files themselves pull in the whole app)."""
import re, sys
S = sys.argv[1]
def cut(f, kind, n):
    p = r"^(func (?:\([^)]*\) )?%s\(.*?^})" if kind == "func" else r"^(type %s struct \{.*?^})"
    m = re.search(p % re.escape(n), open(f"{S}/{f}").read(), re.M | re.S)
    return m.group(1) if m else sys.exit(f"{f} has no {kind} {n} any more")
o = ["package main", 'import ("bytes";"crypto/cipher";"crypto/ed25519";"crypto/mlkem";"crypto/rand";"crypto/sha256";"encoding/base64";"encoding/binary";"encoding/hex";"encoding/json";"errors";"fmt";"io";"math/bits";"strconv";"strings";"golang.org/x/crypto/chacha20poly1305";"golang.org/x/crypto/curve25519";"golang.org/x/crypto/hkdf")',
     'const textPrefix = "e2ee:1:"; const pqSigSuite = "ed25519+mldsa65"; const msgSigContext = "chriscord-e2ee-v1/msg-sig\\x00"; const fileChunk = 64*1024; const fileHeaderLen = 8; const filePadMin = 4<<10; const joinContext = "chriscord-join-v2"',
     "var fileMagic = [fileHeaderLen]byte{67, 67, 69, 50, 1, 0, 0, 0}; var _ = bytes.NewReader"]
for f, n in [("textcrypt.go", "textIdentity"), ("textcrypt.go", "textPlain"), ("textcrypt.go", "textImport"), ("linkpreview.go", "textLinkPreview"), ("msgsig.go", "msgSigFile"), ("filecrypt.go", "fileMeta")]: o.append(cut(f, "type", n))
for f, ns in [("textcrypt.go", "encKeyFromSeed encKeyMessage boxContext boxCipher sealBox openBox textAAD sealPlain parseText openText"), ("msgsig.go", "msgSigMessage msgSigFiles msgSigPreviewOf signPlain"), ("pqsign.go", "pqIDBindMessage pqIDBundleMessage boxSigMessage"),
              ("filecrypt.go", "fileChunks fileCipherSize padmeLen paddedCipherSize chunkNonce chunkPlainLen encryptFile decryptChunks"), ("servertls.go", "joinMessage")]: o += [cut(f, "func", n) for n in ns.split()]
print("\n\n".join(o))
