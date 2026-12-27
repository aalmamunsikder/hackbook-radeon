# vm.py <command ...>, one after another:  shot <name> | key <qemu key> | type <text> | click <x> <y> | double <x> <y> | move <x> <y> | wait <s> | mon <text>
# Places are in pixels of the last picture. Pictures go to pictures/<name>.png
import socket,sys,time,os,re,json
from pathlib import Path
from PIL import Image
here=Path(__file__).parent; os.chdir(here)
M={' ':'spc','/':'slash','.':'dot','-':'minus','_':'shift-minus','\n':'ret','"':'shift-apostrophe',"'":'apostrophe',';':'semicolon',':':'shift-semicolon','&':'shift-7','|':'shift-backslash','*':'shift-8','>':'shift-dot','<':'shift-comma','=':'equal','$':'shift-4','(':'shift-9',')':'shift-0','\\':'backslash','~':'shift-grave_accent','!':'shift-1','?':'shift-slash',',':'comma'}
s=socket.socket(socket.AF_UNIX); s.settimeout(60); s.connect("mon")
def prompt():
    b=b""
    while not b.rstrip().endswith(b"(qemu)"):
        d=s.recv(65536)
        if not d: raise SystemExit("the virtual PC is off")
        b+=d
    return b.decode(errors="replace").replace("\r","")
def do(c): s.sendall(c.encode()+b"\n"); return prompt()
W,H=1920,1080
try: W,H=Image.open('s.ppm').size
except OSError: pass
Q=None
def event(*e):  # the tablet needs real places, and only the second monitor can give them
    global Q
    if Q is None:
        Q=socket.socket(socket.AF_UNIX); Q.settimeout(30); Q.connect("qmp"); Q=Q.makefile("rw"); Q.readline(); print('{"execute":"qmp_capabilities"}',file=Q,flush=True); Q.readline()
    print(json.dumps({"execute":"input-send-event","arguments":{"events":list(e)}}),file=Q,flush=True)
    while "return" not in (l:=Q.readline()):
        if "error" in l or not l: raise SystemExit(l)
def move(x,y): event(*({"type":"abs","data":{"axis":a,"value":int(v)}} for a,v in(("x",x*32767/W),("y",y*32767/H)))); time.sleep(.25)
def click():
    for down in(True,False): event({"type":"btn","data":{"button":"left","down":down}}); time.sleep(.12)
def shot(n):
    global W,H
    do("screendump s.ppm"); time.sleep(.6)
    i=Image.open("s.ppm"); i.load(); W,H=i.size; p=here/"pictures"/f"{n}.png" if "/" not in n else Path(n); i.save(p,optimize=True); print(p.name,i.size)
prompt(); a=sys.argv[1:]
while a:
    c=a.pop(0)
    if c=="shot": shot(a.pop(0))
    elif c=="key": do("sendkey "+a.pop(0)); time.sleep(.2)
    elif c=="type":
        for ch in a.pop(0).encode().decode("unicode_escape"):
            do("sendkey "+(M.get(ch) or (ch if ch.islower() or ch.isdigit() else "shift-"+ch.lower()))+" 40"); time.sleep(.1)
    elif c in("click","double","move"):
        move(float(a.pop(0)),float(a.pop(0)))
        if c!="move": click()
        if c=="double": click()
    elif c=="wait": time.sleep(float(a.pop(0)))
    elif c=="mon": print(re.sub(r"^.*\x1b\[[KD]","",do(a.pop(0)).removesuffix("(qemu) "),flags=re.S))
