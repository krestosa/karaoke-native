"""Physical Android identity/reconnect and persistent profiles (isolated LOCALAPPDATA)."""
import ctypes as C, json, os, re, subprocess, sys, time, xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import urlsplit
os.environ["LOCALAPPDATA"]=str(Path(os.environ.get("KARAOKE_TEST_PROFILE_DIR","target/device-profiles-r1/profile-test")).resolve())
dll=C.CDLL(str(Path(sys.argv[1]).resolve())); adb=sys.argv[2]; phase=sys.argv[3]
local_only="--local-only" in sys.argv
P=C.c_void_p
def bind(name,args,restype=P):
    f=getattr(dll,"karaoke_"+name);f.argtypes=args;f.restype=restype;return f
new=bind("new",[]);free=bind("free",[P],None);release=bind("string_free",[P],None)
lan=bind("lan",[P,C.c_int]);controls=bind("controls",[P,C.c_uint64,C.c_float])
snapshot=bind("snapshot",[P]);qr=bind("qr",[P]);rename=bind("rename",[P,C.c_uint64,C.c_char_p,C.c_size_t])
devices=bind("devices",[P,C.c_int]);select=bind("select",[P,C.c_size_t,C.c_size_t])
def read(f,*args):
    p=f(*args)
    try:return json.loads(C.string_at(p))
    finally:release(p)
def ok(f,*args):
    x=read(f,*args);assert x.get("ok"),x
def sh(*args):
    return subprocess.check_output([adb,"shell",*args],encoding="utf-8",errors="replace",timeout=20)
def ui():
    p="/sdcard/karaoke-profile-qa.xml";sh("uiautomator","dump",p)
    try:return ET.fromstring(sh("cat",p))
    finally:sh("rm","-f",p)
def tap(root,*labels):
    for n in root.iter("node"):
        if n.get("text") not in labels and n.get("content-desc") not in labels:continue
        a,b,c,d=map(int,re.findall(r"\d+",n.get("bounds")));sh("input","tap",str((a+c)//2),str((b+d)//2));return True
    return False
def wait(fn,timeout=15):
    end=time.monotonic()+timeout
    while time.monotonic()<end:
        x=fn()
        if x:return x
        time.sleep(.1)
    raise AssertionError("timeout")
e=new()
try:
    d=read(devices,e,0)
    assert d["inputs"] and d["outputs"]
    if phase=="write":
        ok(select,e,1,1)
    else:
        assert d["input"]==1 and d["output"]==1, d
    before=read(devices,e,0);after=read(devices,e,1)
    assert before["inputs"][before["input"]-1]==after["inputs"][after["input"]-1] and after["input"]>0
    assert before["outputs"][before["output"]-1]==after["outputs"][after["output"]-1] and after["output"]>0
    print("DEVICE_REFRESH_PRESERVES_SELECTION=PASS",flush=True)
    local=read(snapshot,e)["sources"][0]
    assert local["key"].startswith("pc:") and local["device"]
    if phase=="write":
        ok(controls,e,0,0.31)
    else:
        assert abs(local["gain"]-.31)<1e-6
        print("USB_PROFILE_AFTER_PROCESS_RESTART=PASS",flush=True)
    if local_only:
        print("LOCAL_PROFILE=PASS",flush=True)
        raise SystemExit(0)
    ok(lan,e,1);u=urlsplit(read(qr,e)["url"])
    sh("am","force-stop","com.karaoke.mic")
    sh("am start -W -a android.intent.action.VIEW -d '"+u.geturl()+"' -n com.karaoke.mic/.MainActivity")
    root=wait(lambda: (r if any(n.get("content-desc")=="Activar micrófono" for n in r.iter("node")) else None) if (r:=ui()) is not None else None)
    assert tap(root,"Activar micrófono")
    first=wait(lambda:next((s for s in read(snapshot,e)["sources"] if s["id"]!=0 and s["key"].startswith(("android:", "android-key:"))),None))
    model=sh("getprop","ro.product.model").strip()
    assert model[:20].casefold() in first["device"].casefold(),first["device"]
    print("REAL_PHONE_MODEL=PASS",first["device"],flush=True)
    if "--require-signed" in sys.argv:
        assert first["key"].startswith("android-key:"), "Expected signed phone identity"
        print("SIGNED_PHONE_IDENTITY=PASS",flush=True)
    if phase=="write":
        alias="QA móvil".encode();ok(rename,e,first["id"],alias,len(alias))
        ok(controls,e,first["id"],0.0)
        p=read(snapshot,e)["sources"][1]
        assert p["name"]=="QA móvil" and p["gain"]==0
        assert Path(os.environ["LOCALAPPDATA"],"Karaoke","devices.json").is_file()
        print("ALIAS_AND_SENSITIVITY_SAVED=PASS",flush=True)
    else:
        assert first["name"]=="QA móvil" and first["gain"]==0, (first["name"],first["gain"])
        print("PHONE_ALIAS_AND_GAIN_AFTER_RECONNECT_AND_RESTART=PASS",flush=True)
    assert not read(snapshot,e)["error"]
finally:
    if not local_only: sh("am","force-stop","com.karaoke.mic")
    free(e)
