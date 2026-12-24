"""Real Android screen-off audio + authenticated metadata, with synthetic media fixture."""
import ctypes as C, json, re, subprocess, sys, time, xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import urlsplit
dll=C.CDLL(str(Path(sys.argv[1]).resolve()))
adb=sys.argv[2]
P=C.c_void_p
def bind(name,args,restype=P):
    f=getattr(dll,"karaoke_"+name);f.argtypes=args;f.restype=restype;return f
new=bind("new",[]);free=bind("free",[P],None);release=bind("string_free",[P],None)
lan=bind("lan",[P,C.c_int]);mode=bind("exclusive_output",[P,C.c_int]);controls=bind("controls",[P,C.c_uint64,C.c_float])
snapshot=bind("snapshot",[P]);qr=bind("qr",[P]);media=bind("media",[P,C.c_char_p,C.c_size_t],None)
def read(f,*args):
    p=f(*args)
    try:return json.loads(C.string_at(p))
    finally:release(p)
def ok(f,*args):
    x=read(f,*args);assert x.get("ok"),x
def sh(*args):
    return subprocess.check_output([adb,"shell",*args],encoding="utf-8",errors="replace",timeout=20)
def ui():
    file="/sdcard/karaoke-media-lock-test.xml"
    sh("uiautomator","dump",file)
    try:return ET.fromstring(sh("cat",file))
    finally:sh("rm","-f",file)
def texts(root):return " ".join(n.get("text","")+" "+n.get("content-desc","") for n in root.iter("node"))
def tap(root,*labels):
    for n in root.iter("node"):
        if n.get("text") not in labels and n.get("content-desc") not in labels:continue
        a,b,c,d=map(int,re.findall(r"\d+",n.get("bounds")));sh("input","tap",str((a+c)//2),str((b+d)//2));return True
    return False
def wait(fn,timeout=10):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        v=fn()
        if v:return v
        time.sleep(.25)
    raise AssertionError("timeout")
def packet_count(pid):
    logs=subprocess.check_output([adb,"logcat","-d","--pid="+pid,"-s","KaraokeMic:I","*:S"],encoding="utf-8",errors="replace",timeout=15)
    counts=re.findall(r"En directo.*?enviados (\d+)",logs)
    return int(counts[-1]) if counts else 0
def active(e):return next((x for x in read(snapshot,e)["sources"] if x["id"]!=0 and x["active"]),None)
e=new();locked=False;started=False
try:
    # Use shared WASAPI so the user's music can continue.
    ok(mode,e,0);ok(lan,e,1)
    u=urlsplit(read(qr,e)["url"])
    data=json.dumps(dict(title="Karaoke test title",artist="Test artist",album="Test album",app="Test source",status="Playing",art="")).encode()
    media(e,data,len(data))
    sh("am","force-stop","com.karaoke.mic")
    uri=f"karaokemic://join?host={u.hostname}&port={u.port}&key={u.fragment}"
    sh("am start -W -a android.intent.action.VIEW -d '"+uri+"' -n com.karaoke.mic/.MainActivity")
    def visible():
        root=ui();return root if "Karaoke test title" in texts(root) and "Test artist" in texts(root) and "Test album" in texts(root) and "Test source" in texts(root) else None
    root=wait(visible,15)
    print("ANDROID_METADATA_FROM_PC=PASS",flush=True)
    # Allow at least one unchanged conditional request, then change the track.
    time.sleep(3)
    updated=json.dumps(dict(title="Karaoke updated title",artist="Test artist",album="Test album",app="Test source",status="Paused",art="")).encode()
    media(e,updated,len(updated))
    def changed():
        r=ui();return r if "Karaoke updated title" in texts(r) else None
    root=wait(changed,12)
    print("ANDROID_METADATA_UPDATE=PASS",flush=True)
    assert tap(root,"Activar micrófono");started=True
    def capture():
        root=ui()
        tap(root,"While using the app","Mientras se usa la app","Mientras usas la app","Allow","Permitir")
        return active(e)
    first=wait(capture,20);ok(controls,e,first["id"],0.0)
    pid=sh("pidof","com.karaoke.mic").strip()
    before=wait(lambda:packet_count(pid),8)
    print("FOREGROUND_AUDIO=PASS",flush=True)
    sh("input","keyevent","223");locked=True
    time.sleep(4)
    power=sh("dumpsys","power")
    assert re.search(r"mWakefulness=(Asleep|Dozing)",power), "Screen not asleep"
    policy=sh("dumpsys","window","policy")
    assert "mInputRestricted=true" in policy or "mIsShowing=true" in policy,"Keyguard not engaged"
    before=packet_count(pid)
    time.sleep(12)
    after=packet_count(pid)
    service=sh("dumpsys","activity","services","com.karaoke.mic")
    assert "CaptureService" in service and "isForeground=true" in service,"No foreground service"
    assert active(e) and active(e)["id"]==first["id"],"Peer lost"
    assert after-before>2000, f"Audio stopped/too few packets: {before} -> {after}"
    print(f"LOCKED_SCREEN_AUDIO=PASS packets_delta={after-before} keyguard=active foreground_service=true",flush=True)
    # With the phone locked, Windows stops its server. Capture should end automatically.
    ok(lan,e,0)
    time.sleep(7)
    service=sh("dumpsys","activity","services","com.karaoke.mic")
    assert "isForeground=true" not in service,"Capture service remained after server stop"
    print("LOCKED_PC_STOP_RELEASES_SERVICE=PASS",flush=True)
finally:
    if started:sh("am","force-stop","com.karaoke.mic")
    if locked:sh("input","keyevent","224")
    free(e)
