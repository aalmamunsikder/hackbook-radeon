# ser.py <seconds to listen> [line to type ...]   the text console of the virtual Mac; prints what comes back
import socket,sys,time,select
s=socket.socket(socket.AF_UNIX); s.connect("ser")
def hear(t,quiet=None):
    end=time.time()+t; out=b""; last=time.time()
    while time.time()<end:
        if select.select([s],[],[],.3)[0]: out+=s.recv(65536); last=time.time()
        elif quiet and time.time()-last>quiet: break
    return out.decode(errors="replace").replace("\r","")
t=float(sys.argv[1])
if len(sys.argv)==2: print(hear(t))
for l in sys.argv[2:]:
    for ch in l+"\n": s.sendall(ch.encode()); time.sleep(.01)
    print(hear(t,4),end="")
