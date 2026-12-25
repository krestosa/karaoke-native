"""Exercise corrupt-profile recovery and atomic selection via the real engine, without audio hardware."""
import ctypes as C
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

if len(sys.argv) == 2:
    with tempfile.TemporaryDirectory(prefix="karaoke-profile-") as directory:
        root = Path(directory) / "Karaoke"
        root.mkdir()
        file = root / "devices.json"
        file.write_text(json.dumps({"selection:input": 42, "selection:output": None, "invalid": [],
                                    "untouched": {"alias": "Preserved", "sensitivity": 0.4}}), encoding="utf-8")
        env = dict(os.environ, LOCALAPPDATA=directory)
        for phase in ("write", "read"):
            subprocess.run([sys.executable, __file__, sys.argv[1], phase], env=env, check=True)
        saved = json.loads(file.read_text(encoding="utf-8"))
        assert saved["untouched"]["alias"] == "Preserved" and "invalid" not in saved
        assert saved["selection:input"]["alias"] == saved["selection:output"]["alias"] == ""
        assert not list(root.glob("*.tmp"))
        print("MALFORMED_PROFILE_RECOVERY_ATOMIC_SELECTION=PASS")
        for original in (b'{"truncated":', b'[]', b' '*(1024*1024+1)):
            file.write_bytes(original)
            subprocess.run([sys.executable,__file__,sys.argv[1],"preserve"],env=env,check=True)
            assert file.read_bytes()==original
            assert not list(root.glob("*.tmp"))
        print("UNREADABLE_PROFILE_NOT_OVERWRITTEN=PASS")
    raise SystemExit(0)

dll = C.CDLL(str(Path(sys.argv[1]).resolve()))
P = C.c_void_p
def bind(name, types, result=P):
    f = getattr(dll, "karaoke_" + name)
    f.argtypes, f.restype = types, result
    return f
new = bind("new", [])
free = bind("free", [P], None)
release = bind("string_free", [P], None)
snapshot = bind("snapshot", [P])
controls = bind("controls", [P, C.c_uint64, C.c_float])
select = bind("select", [P, C.c_size_t, C.c_size_t])
rename = bind("rename", [P, C.c_uint64, C.c_char_p, C.c_size_t])
def read(f, *args):
    p = f(*args)
    try:
        return json.loads(C.string_at(p))
    finally:
        release(p)
def ok(f, *args):
    result = read(f, *args)
    assert result["ok"], result
e = new()
try:
    if sys.argv[2] == "preserve":
        assert not read(controls,e,0,0.5)["ok"]
        assert not read(select,e,0,0)["ok"]
        raise SystemExit(0)
    if sys.argv[2] == "write":
        ok(select, e, 0, 0)
        ok(controls, e, 0, 0.37)
        alias = "QA recovered".encode()
        ok(rename, e, 0, alias, len(alias))
    source = read(snapshot, e)["sources"][0]
    assert source["name"] == "QA recovered" and abs(source["gain"] - 0.37) < 1e-6
    print("PROFILE_" + sys.argv[2].upper() + "=PASS")
finally:
    free(e)
