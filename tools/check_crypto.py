#!/usr/bin/env python3
"""Checks the client's own Argon2id, ML-KEM-768 and ML-DSA-65 against OpenSSL's
(through the `cryptography` package, 47 or later), in both directions.
Run after `cargo build --release`."""
import os, subprocess, sys
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.mlkem import MLKEM768PrivateKey, MLKEM768PublicKey
from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey, MLDSA65PublicKey
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id

exe = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "target", "release", "chriscord-rust")
p = subprocess.Popen([exe, "--crypto-vectors"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
def ask(op, *a):
    p.stdin.write(" ".join([op] + [x.hex() if isinstance(x, bytes) else str(x) for x in a]) + "\n"); p.stdin.flush()
    return p.stdout.readline().strip()
n = int(sys.argv[1]) if len(sys.argv) > 1 else 100
for t, m, l in [(3, 65536, 4), (1, 64, 1), (2, 1000, 3), (3, 256, 4), (4, 32, 2)]:
    pw, salt = os.urandom(13), os.urandom(16)
    want = Argon2id(salt=salt, length=32, iterations=t, lanes=l, memory_cost=m).derive(pw).hex()
    assert ask("argon2", pw, salt, t, m, l) == want, ("argon2", t, m, l)
print("argon2id: ok")
for _ in range(n):
    seed = os.urandom(64); k = MLKEM768PrivateKey.from_seed_bytes(seed); ek = k.public_key().public_bytes_raw()
    assert ask("kem-ek", seed) == ek.hex()
    ss, ct = MLKEM768PublicKey.from_public_bytes(ek).encapsulate()
    assert ask("kem-dec", seed, ct) == ss.hex()
    bad = bytearray(ct); bad[os.urandom(1)[0]] ^= 1
    assert ask("kem-dec", seed, bytes(bad)) == k.decapsulate(bytes(bad)).hex()  # implicit rejection
    s2, c2 = ask("kem-enc", ek).split(); assert k.decapsulate(bytes.fromhex(c2)).hex() == s2
print(f"ml-kem-768: ok ({n} keys, both directions)")
for _ in range(n):
    seed, msg, ctx = os.urandom(32), os.urandom(50), b"chriscord-v1"
    k = MLDSA65PrivateKey.from_seed_bytes(seed); pk = k.public_key().public_bytes_raw()
    assert ask("dsa-pk", seed) == pk.hex()
    assert ask("dsa-verify", pk, ctx, msg, k.sign(msg, ctx)) == "true"
    sig = bytes.fromhex(ask("dsa-sign", seed, ctx, msg)); MLDSA65PublicKey.from_public_bytes(pk).verify(sig, msg, ctx)
    i = int.from_bytes(os.urandom(2), "big") % len(sig); bad = bytearray(sig); bad[i] ^= 1
    try: MLDSA65PublicKey.from_public_bytes(pk).verify(bytes(bad), msg, ctx); ok = "true"
    except InvalidSignature: ok = "false"
    assert ask("dsa-verify", pk, ctx, msg, bytes(bad)) == ok
print(f"ml-dsa-65: ok ({n} keys, both directions, tampered signatures)")
