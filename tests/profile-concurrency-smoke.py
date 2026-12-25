"""Real engine persistence: deferred slider changes and cross-process field merge."""
import ctypes as C
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

dll_path=str(Path(sys.argv[1]).resolve())
if len(sys.argv)==2:
    with tempfile.TemporaryDirectory(prefix="karaoke-concurrency-") as temp:
        env=dict(os.environ,LOCALAPPDATA=temp)
        root=Path(temp)
        for phase in ("deferred","verify"):
            subprocess.run([sys.executable,__file__,dll_path,phase],env=env,check=True)
        children=[subprocess.Popen([sys.executable,__file__,dll_path,p],env=env) for p in ("alias","gain")]
        try:
            deadline=time.monotonic()+10
            while not all((root/(p+".ready")).exists() for p in ("alias","gain")):
                assert time.monotonic()<deadline,"writer readiness timeout"
                time.sleep(.01)
            (root/"start").touch()
            for child in children:assert child.wait(timeout=10)==0
        finally:
            for child in children:
                if child.poll() is None:child.kill();child.wait()
        subprocess.run([sys.executable,__file__,dll_path,"merged"],env=env,check=True)
        print("DEFERRED_AND_CROSS_PROCESS_MERGE=PASS")
    raise SystemExit(0)
dll=C.CDLL(dll_path)
P=C.c_void_p
def bind(name,types,result=P):
    f=getattr(dll,"karaoke_"+name);f.argtypes=types;f.restype=result;return f
new=bind("new",[])
free=bind("free",[P],None)
release=bind("string_free",[P],None)
snapshot=bind("snapshot",[P])
live=bind("controls_live",[P,C.c_uint64,C.c_float])
volume=bind("volume",[P,C.c_uint64,C.c_float])
save=bind("controls",[P,C.c_uint64,C.c_float])
rename=bind("rename",[P,C.c_uint64,C.c_char_p,C.c_size_t])
flush=bind("profiles_flush",[])
def read(f,*args):
    p=f(*args)
    try:return json.loads(C.string_at(p))
    finally:release(p)
def ok(f,*args):
    r=read(f,*args);assert r["ok"],r
e=new()
try:
    phase=sys.argv[2]
    source=lambda:read(snapshot,e)["sources"][0]
    root=Path(os.environ["LOCALAPPDATA"])
    if phase=="deferred":
        file=root/"Karaoke"/"devices.json"
        assert source()["volume"]==1
        for i in range(100):
            ok(live,e,0,i/100)
            ok(volume,e,0,(99-i)/100)
        assert source()["volume"]==0
        ok(volume,e,0,.35)
        assert abs(source()["volume"]-.35)<1e-6
        assert not read(volume,e,0,1.1)["ok"]
        assert abs(source()["gain"]-.99)<1e-6
        assert not file.exists(),"slider unexpectedly wrote to disk"
        ok(flush)
        assert file.is_file()
        assert abs(json.loads(file.read_text())[source()["key"]]["sensitivity"]-.99)<1e-6
        print("100_LIVE_CHANGES_NO_DISK_UNTIL_FLUSH=PASS")
    elif phase=="verify":
        assert abs(source()["gain"]-.99)<1e-6
        assert abs(source()["volume"]-.35)<1e-6
        print("VOLUME_PERSISTENCE_INDEPENDENT=PASS")
    elif phase in ("alias","gain"):
        source()
        (root/(phase+".ready")).touch()
        deadline=time.monotonic()+10
        while not (root/"start").exists():
            assert time.monotonic()<deadline
            time.sleep(.01)
        if phase=="alias":
            a=b"Concurrent alias";ok(rename,e,0,a,len(a))
        else:ok(save,e,0,.42)
    elif phase=="merged":
        assert source()["name"]=="Concurrent alias" and abs(source()["gain"]-.42)<1e-6,source()
        assert abs(source()["volume"]-.35)<1e-6
finally:free(e)
