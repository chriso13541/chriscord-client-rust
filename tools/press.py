#!/usr/bin/env python3
"""Clicks things in the client by what they do, not where they are: the client
is run with CHRISCORD_SHOT=/tmp/shot.png, which also writes shot.png.hits.

  press.py 'Gate(Online)' type "hello" key Return shot /tmp/a.png right 'Row' over 'Row' wheel -3
Anything that isn't a word drive.py knows is looked for in the hits (the last
one that has it; `first X` for the first) and clicked."""
import os, re, shutil, subprocess, sys, time
here = os.path.dirname(os.path.abspath(__file__)); shot = os.environ.get("CHRISCORD_SHOT", "/tmp/shot.png")
def drive(*a): subprocess.run([sys.executable, here + "/drive.py", *map(str, a)], check=True); time.sleep(.25)
def find(what, first=False):
    for _ in range(20):
        v = [l.split(" ", 2) for l in open(shot + ".hits", errors="replace").read().splitlines() if what in l]
        if v: return (v[0] if first else v[-1])[:2]
        time.sleep(.15)
    sys.exit(f"nothing does {what!r}; there's:\n" + "\n".join(sorted({l.split(' ', 2)[2][:70] for l in open(shot + '.hits').read().splitlines()})))
a = sys.argv[1:]
while a:
    c = a.pop(0)
    if c in ("type", "key", "wheel", "sleep"): drive(c, a.pop(0))
    elif c in ("click", "move", "at"): x, y = a.pop(0), a.pop(0); drive("click" if c == "click" else "move", x, y)
    elif c in ("down", "up"): drive(c)
    elif c == "shot": time.sleep(.3); shutil.copy(shot, a.pop(0))
    elif c == "right": drive("right", *find(a.pop(0)))
    elif c == "over": drive("move", *find(a.pop(0)))
    elif c == "first": drive("click", *find(a.pop(0), True))
    else: drive("click", *find(c))
