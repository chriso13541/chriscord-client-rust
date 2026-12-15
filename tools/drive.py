#!/usr/bin/env python3
"""Plays mouse and keyboard into an X display (XTest), for trying the client
on a virtual one:  DISPLAY=:9 drive.py click 640 400 type "hello" key Return sleep 1"""
import ctypes, sys, time
X, T = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6"); X.XOpenDisplay.restype = ctypes.c_void_p; d = ctypes.c_void_p(X.XOpenDisplay(None)); X.XStringToKeysym.restype = ctypes.c_ulong
X.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]; X.XKeycodeToKeysym.restype = ctypes.c_ulong
def sync(): X.XSync(d, 0); time.sleep(.02)
def press(sym, mods=()):
    code = X.XKeysymToKeycode(d, sym); shift = X.XKeycodeToKeysym(d, code, 0) != sym and X.XKeycodeToKeysym(d, code, 1) == sym
    m = [X.XKeysymToKeycode(d, X.XStringToKeysym(n.encode())) for n in list(mods) + (["Shift_L"] if shift else [])]
    for c in m: T.XTestFakeKeyEvent(d, c, 1, 0)
    T.XTestFakeKeyEvent(d, code, 1, 0); T.XTestFakeKeyEvent(d, code, 0, 0)
    for c in m: T.XTestFakeKeyEvent(d, c, 0, 0)
    sync()
a = sys.argv[1:]
while a:
    c = a.pop(0)
    if c == "move": T.XTestFakeMotionEvent(d, -1, int(a.pop(0)), int(a.pop(0)), 0); sync()
    elif c == "click": T.XTestFakeMotionEvent(d, -1, int(a.pop(0)), int(a.pop(0)), 0); sync(); T.XTestFakeButtonEvent(d, 1, 1, 0); T.XTestFakeButtonEvent(d, 1, 0, 0); sync()
    elif c == "right": T.XTestFakeMotionEvent(d, -1, int(a.pop(0)), int(a.pop(0)), 0); sync(); T.XTestFakeButtonEvent(d, 3, 1, 0); T.XTestFakeButtonEvent(d, 3, 0, 0); sync()
    elif c in ("down", "up"): T.XTestFakeButtonEvent(d, 1, c == "down", 0); sync()
    elif c == "wheel": n = int(a.pop(0)); [(T.XTestFakeButtonEvent(d, 4 if n > 0 else 5, 1, 0), T.XTestFakeButtonEvent(d, 4 if n > 0 else 5, 0, 0), sync()) for _ in range(abs(n))]
    elif c == "type": [press(ord(x)) for x in a.pop(0)]
    elif c == "key": *m, k = a.pop(0).split("+"); press(X.XStringToKeysym(k.encode()), [{"ctrl": "Control_L", "shift": "Shift_L", "alt": "Alt_L"}[x] for x in m])
    elif c == "sleep": time.sleep(float(a.pop(0)))
