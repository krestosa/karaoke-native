"""Hardware smoke test: real WASAPI and Android UDP, local test only."""
import ctypes as C
import json
import os
import re
import socket
import subprocess
import sys
import time
import urllib.request
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import urlsplit

dll = C.CDLL(str(Path(sys.argv[1]).resolve()))
adb = sys.argv[2] if len(sys.argv) > 2 else None
P = C.c_void_p

def bind(name, args, restype=P):
    fn = getattr(dll, "karaoke_" + name)
    fn.argtypes, fn.restype = args, restype
    return fn

new = bind("new", [])
free = bind("free", [P], None)
release = bind("string_free", [P], None)
snapshot = bind("snapshot", [P])
devices = bind("devices", [P, C.c_int])
pc = bind("pc", [P, C.c_int])
lan = bind("lan", [P, C.c_int])
mode = bind("exclusive_output", [P, C.c_int])
fast = bind("fast", [P, C.c_int], None)
select = bind("select", [P, C.c_size_t, C.c_size_t])
controls = bind("controls", [P, C.c_uint64, C.c_float])
qr = bind("qr", [P])

def read(fn, *args):
    p = fn(*args)
    try:
        return json.loads(C.string_at(p))
    finally:
        release(p)

def ok(fn, *args):
    r = read(fn, *args)
    assert r.get("ok"), r

def sh(*args):
    return subprocess.check_output([adb, "shell", *args], encoding="utf-8", errors="replace", timeout=20)

def ui():
    name = "/sdcard/karaoke-live-test.xml"
    sh("uiautomator", "dump", name)
    try:
        return ET.fromstring(sh("cat", name))
    finally:
        sh("rm", "-f", name)

def tap(root, *labels):
    for n in root.iter("node"):
        if n.get("text") not in labels and n.get("content-desc") not in labels:
            continue
        a, b, c, d = map(int, re.findall(r"\d+", n.get("bounds")))
        sh("input", "tap", str((a+c)//2), str((b+d)//2))
        return True
    return False

def wait(fn, timeout=6):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        value = fn()
        if value:
            return value
        time.sleep(.15)
    raise AssertionError("timed out")

def listening(host, port):
    with socket.socket() as sock:
        sock.settimeout(.5)
        return sock.connect_ex((host, port)) == 0

def udp_free(host, port):
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
            sock.bind((host, port))
            return True
    except OSError:
        return False

def state(e, p, l, exclusive=None):
    s = read(snapshot, e)
    assert s["pc"] == p and s["lan"] == l and not s["error"], s
    if exclusive is not None:
        if p:
            assert s["metrics"]["pc_output_exclusive"] == exclusive, s
        if l:
            assert s["metrics"]["exclusive_output"] == exclusive, s
    return s

def peer(e):
    return next((s for s in read(snapshot, e)["sources"] if s["id"] != 0), None)

def alive(e, key, host, port):
    assert read(qr, e)["url"] == key, "session key changed"
    assert listening(host, port), "HTTP stopped during audio reconfiguration"

e = new()
started = False
try:
    ok(controls, e, 0, 0.0)
    d = read(devices, e, 0)
    assert d["inputs"] and d["outputs"]
    print("DEVICES", len(d["inputs"]), len(d["outputs"]), flush=True)
    ok(mode, e, 1)  # Exercise explicit exclusive mode, not the shared default.
    ok(lan, e, 1)
    key = read(qr, e)["url"]
    u = urlsplit(key)
    host, port = u.hostname, u.port
    assert listening(host, port) and not udp_free(host, port)
    with urllib.request.urlopen(f"http://{host}:{port}/KaraokeMic.apk", timeout=4) as r:
        assert r.read() == Path("KaraokeMic.apk").read_bytes()
    state(e, False, True, 1)
    print("LAN_EXCLUSIVE_HTTP=PASS", flush=True)
    if adb:
        sh("am", "force-stop", "com.karaoke.mic")
        native = f"karaokemic://join?host={host}&port={port}&key={u.fragment}"
        sh("am start -W -a android.intent.action.VIEW -d '" + native + "' -n com.karaoke.mic/.MainActivity")
        time.sleep(.7)
        assert tap(ui(), "Activar micrófono")
        started = True
        time.sleep(.6)
        if "granted=true" not in "\n".join(x for x in sh("dumpsys", "package", "com.karaoke.mic").splitlines() if "android.permission.RECORD_AUDIO:" in x):
            assert tap(ui(), "While using the app", "Mientras se usa la app", "Mientras usas la app", "Allow", "Permitir")
        first = wait(lambda: peer(e))
        ok(controls, e, first["id"], 0.0)
        print("ANDROID_PEER=PASS", flush=True)
    ok(pc, e, 1)
    state(e, True, True, 0)
    alive(e, key, host, port)
    if adb:
        assert wait(lambda: peer(e))["id"] == first["id"]
        assert abs(peer(e)["gain"]) < 1e-6
    print("LAN_THEN_USB_SHARED=PASS", flush=True)
    ok(mode, e, 0)
    fast(e, 0)
    fast(e, 1)
    ok(select, e, 1, 0)
    state(e, True, True, 0)
    assert read(devices, e, 0)["input"] == 1
    ok(select, e, 0, 0)
    # Select the current explicit output when identifiable; at least one output is available.
    ok(select, e, 0, 1)
    state(e, True, True, 0)
    ok(select, e, 0, 0)
    ok(mode, e, 1)
    state(e, True, True, 0)
    alive(e, key, host, port)
    if adb:
        assert wait(lambda: peer(e))["id"] == first["id"]
    print("LIVE_DEVICE_AND_MODE_CHANGE=PASS", flush=True)
    ok(pc, e, 0)
    state(e, False, True, 1)
    alive(e, key, host, port)
    if adb:
        assert wait(lambda: peer(e))["id"] == first["id"]
    print("USB_OFF_LAN_EXCLUSIVE_RESTORED=PASS", flush=True)
    ok(pc, e, 1)
    state(e, True, True, 0)
    ok(lan, e, 0)
    state(e, True, False, 1)
    assert not listening(host, port) and udp_free(host, port)
    print("STOP_WIFI_CLOSES_TCP_UDP_USB_REMAINS=PASS", flush=True)
    if started:
        sh("am", "force-stop", "com.karaoke.mic")
        started = False
    ok(lan, e, 1)
    state(e, True, True, 0)
    assert read(qr, e)["url"] != key
    print("USB_THEN_LAN_NEW_SESSION=PASS", flush=True)
    free(e)
    e = None
    assert not listening(host, port) and udp_free(host, port)
    print("ENGINE_DISPOSE_CLOSES_TCP_UDP=PASS", flush=True)
finally:
    if e:
        free(e)
    if started:
        sh("am", "force-stop", "com.karaoke.mic")
