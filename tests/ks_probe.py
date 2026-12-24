"""Capability-only WDM-KS probe. Does not start or record a stream."""
import argparse
import ctypes as C
from pathlib import Path
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument("dll",type=Path)
parser.add_argument("input_name",help="Unique substring of capture endpoint name")
parser.add_argument("output_name",help="Exact render endpoint name")
args=parser.parse_args()
pa=C.CDLL(str(args.dll.resolve(strict=True)))
class Dev(C.Structure):
    _fields_=[("version",C.c_int),("name",C.c_char_p),("hostApi",C.c_int),("maxInput",C.c_int),("maxOutput",C.c_int),("lowInput",C.c_double),("lowOutput",C.c_double),("highInput",C.c_double),("highOutput",C.c_double),("rate",C.c_double)]
class Host(C.Structure):
    _fields_=[("version",C.c_int),("type",C.c_int),("name",C.c_char_p),("count",C.c_int),("input",C.c_int),("output",C.c_int)]
class Params(C.Structure):
    _fields_=[("device",C.c_int),("channels",C.c_int),("format",C.c_ulong),("latency",C.c_double),("host",C.c_void_p)]
class KS(C.Structure):
    _fields_=[("size",C.c_ulong),("host",C.c_int),("version",C.c_ulong),("flags",C.c_ulong),("packets",C.c_uint),("mask",C.c_uint)]
class Info(C.Structure):
    _fields_=[("version",C.c_int),("input",C.c_double),("output",C.c_double),("rate",C.c_double)]
pa.Pa_GetDeviceInfo.restype=C.POINTER(Dev)
pa.Pa_GetHostApiInfo.restype=C.POINTER(Host)
pa.Pa_GetStreamInfo.argtypes=[C.c_void_p];pa.Pa_GetStreamInfo.restype=C.POINTER(Info)
pa.Pa_GetErrorText.argtypes=[C.c_int];pa.Pa_GetErrorText.restype=C.c_char_p
CB=C.CFUNCTYPE(C.c_int,C.c_void_p,C.c_void_p,C.c_ulong,C.c_void_p,C.c_ulong,C.c_void_p)
@CB
def cb(i,o,n,t,f,u):
    if o:C.memset(o,0,n*2*4)
    return 0
pa.Pa_OpenStream.argtypes=[C.POINTER(C.c_void_p),C.POINTER(Params),C.POINTER(Params),C.c_double,C.c_ulong,C.c_ulong,CB,C.c_void_p]
pa.Pa_CloseStream.argtypes=[C.c_void_p]
def err(n):return pa.Pa_GetErrorText(n).decode("utf-8","replace")
def run():
    devices=[]
    for i in range(pa.Pa_GetDeviceCount()):
        d=pa.Pa_GetDeviceInfo(i).contents
        name=d.name.decode("utf-8","replace")
        print(i,name,"input",d.maxInput,"output",d.maxOutput,"default rate",d.rate, "low",d.lowInput,d.lowOutput,flush=True)
        if pa.Pa_GetHostApiInfo(d.hostApi).contents.type==11:devices.append((i,name,d))
    inputs=[(i,d) for i,n,d in devices if d.maxInput and args.input_name in n]
    outputs=[(i,d) for i,n,d in devices if d.maxOutput and n==args.output_name]
    if len(inputs)!=1 or len(outputs)!=1:
        raise RuntimeError("No unique matching pair; no stream opened")
    i,di=inputs[0];o,do=outputs[0]
    for rate in (44100,48000,96000,192000):
        for override in (False,True):
            frames=max(1,rate//2000)
            ks=KS(C.sizeof(KS),11,1,int(override),2,0)
            a=Params(i,1,1,frames/rate,C.cast(C.pointer(ks),C.c_void_p) if override else None)
            b=Params(o,2,1,frames/rate,None)
            stream=C.c_void_p()
            r=pa.Pa_OpenStream(C.byref(stream),C.byref(a),C.byref(b),float(rate),frames,0,cb,None)
            if r:print("rate",rate,"override",override,"request",frames,"rejected",r,err(r),flush=True);continue
            try:
                info=pa.Pa_GetStreamInfo(stream).contents
                print("rate",rate,"override",override,"request",frames,"input_ms",info.input*1000,"output_ms",info.output*1000,flush=True)
            finally:pa.Pa_CloseStream(stream)
r=pa.Pa_Initialize()
if r:raise RuntimeError(err(r))
try:run()
finally:pa.Pa_Terminate()
