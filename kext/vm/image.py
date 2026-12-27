# image.py make <name> <size in bytes>   sticks/<name> (and <name>.area) -> stick-<name>.img : a whole disk with the partitions that Hackbook asks the system for:
#     GPT, partition 1 FAT32 "MACSETUP" at 1 MiB (made by mkfs.fat, as udisks2 does it), partition 2 with the second part byte by byte
# image.py list <image> | get <image> <folder>   reads the first partition again: names, or all files into a new folder
import os,struct,subprocess,sys,hashlib
from pathlib import Path
MIB=1<<20; START=int(os.environ.get("START",1<<20)); KIND1="EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"; KIND2="48465300-0000-11AA-AA11-00306543ECAC"
here=Path(__file__).parent

class Fat:
    """FAT32 in a file that begins at `start`."""
    def __init__(s,path,start,write=False):
        s.f=open(path,"r+b" if write else "rb"); s.start=start; b=s.at(0,512)
        s.spc=b[13]; res=struct.unpack("<H",b[14:16])[0]; s.nf=b[16]; s.fatsz=struct.unpack("<I",b[36:40])[0]; s.root=struct.unpack("<I",b[44:48])[0]
        s.res=res*512; s.data=s.res+s.nf*s.fatsz*512; s.cl=s.spc*512; s.count=(struct.unpack('<I',b[32:36])[0]*512-s.data)//s.cl
        s.fat=list(struct.unpack(f"<{s.fatsz*128}I",s.at(s.res,s.fatsz*512))); s.next=3; s.made=0
    def at(s,o,n): s.f.seek(s.start+o); return s.f.read(n)
    def put(s,o,b): s.f.seek(s.start+o); s.f.write(b)
    def place(s,c): return s.data+(c-2)*s.cl
    # reading
    def chain(s,c):
        while c<0x0ffffff8 and c: yield c; c=s.fat[c]&0x0fffffff
    def read(s,c,size=None):
        left=size
        for c in s.chain(c):
            b=s.at(s.place(c),s.cl)
            if left is not None:
                b=b[:left]; left-=len(b)
            yield b
    def walk(s,c=None,path=""):
        raw=b"".join(s.read(c or s.root)); long=[]
        for i in range(0,len(raw),32):
            e=raw[i:i+32]
            if e[0]==0: break
            if e[0]==0xE5: long=[]; continue
            if e[11]==15:
                long.insert(0,e[1:11]+e[14:26]+e[28:32]); continue
            if e[11]&8: long=[]; continue
            name=b"".join(long).decode("utf-16le").split("\0")[0] if long else (e[:8].decode("latin1").rstrip()+("."+e[8:11].decode("latin1").rstrip() if e[8:11].strip() else "")); long=[]
            if name in(".",".."): continue
            c2=struct.unpack("<H",e[20:22])[0]<<16|struct.unpack("<H",e[26:28])[0]; size=struct.unpack("<I",e[28:32])[0]; p=path+name
            if e[11]&16: yield p+"/",0,0; yield from s.walk(c2,p+"/")
            else: yield p,c2,size
    # writing, only on a fresh volume
    def take(s,n):
        first=s.next
        for i in range(n): s.fat[first+i]=first+i+1 if i<n-1 else 0x0fffffff
        s.next+=n; assert s.next<len(s.fat); return first
    def entries(s,name,attr,cl,size):
        s.made+=1; short=("H%06d~"%s.made).encode()+b"   "
        time=0; date=((2026-1980)<<9)|(12<<5)|27
        if name in(".",".."): return struct.pack("<11sB8xHHHHI",name.ljust(11).encode(),attr,cl>>16,time,date,cl&0xffff,size)
        k=0
        for b in short: k=((k>>1)|((k&1)<<7))+b&255
        u=name.encode("utf-16le"); u+=b"" if len(u)%26==0 else b"\0\0"; u+=b"\xff"*(-len(u)%26); r=b""
        for i in range(len(u)//26,0,-1):
            p=u[(i-1)*26:i*26]; r+=bytes([i|(0x40 if i==len(u)//26 else 0)])+p[:10]+b"\x0f\0"+bytes([k])+p[10:22]+b"\0\0"+p[22:]
        return r+struct.pack("<11sB8xHHHHI",short,attr,cl>>16,time,date,cl&0xffff,size)
    def folder(s,path,parent,start=b""):
        names=sorted(os.listdir(path)); n=len(start)+32*(3+sum(2+len(x)//13 for x in names)); own=s.root if parent is None else s.take(-(-n//s.cl))
        if parent is None:
            more=-(-n//s.cl)-1
            if more: s.fat[own]=s.take(more)
        e=start if parent is None else s.entries(".",16,own,0)+s.entries("..",16,0 if parent==s.root else parent,0)
        for x in names:
            p=Path(path)/x
            if p.is_dir(): e+=s.entries(x,16,s.folder(p,own),0); continue
            size=p.stat().st_size; c=s.take(-(-size//s.cl)) if size else 0
            if size:
                s.f.seek(s.start+s.place(c))
                with open(p,"rb") as g:
                    while b:=g.read(MIB): s.f.write(b)
            e+=s.entries(x,32,c,size)
        for i,c in enumerate(s.chain(own)): s.put(s.place(c),e[i*s.cl:(i+1)*s.cl].ljust(s.cl,b"\0"))
        return own
    def end(s):
        t=struct.pack(f"<{len(s.fat)}I",*s.fat)
        for i in range(s.nf): s.put(s.res+i*s.fatsz*512,t)
        info=bytearray(s.at(512,512)); info[488:496]=struct.pack("<II",s.count+2-s.next,s.next)
        s.put(512,bytes(info)); s.f.close()

def sha(chunks):
    h=hashlib.sha256()
    for b in chunks: h.update(b)
    return h.hexdigest()
def of_file(p):
    with open(p,"rb") as f: return hashlib.file_digest(f,"sha256").hexdigest()

if sys.argv[1]=="make":
    name,size=sys.argv[2],int(sys.argv[3]); out=here/f"stick-{name}.img"; src=here/"sticks"/name; area=here/"sticks"/f"{name}.area"
    words=(here/"sticks"/f"{name}.partition").read_text().split(); a=int(words[1]) if len(words)>1 else 0
    one=min((size//MIB-2-(-(-a//MIB)))*MIB,1<<34)                       # partition_size() in engine/usb/src/rules.rs
    with open(out,"wb") as f: f.truncate(size)
    cmd=["sgdisk","-Z","-a","1","-n",f"1:2048:{(MIB+one)//512-1}","-t",f"1:{KIND1}","-u",f"1:{words[0]}"]
    if a: cmd+=["-n",f"2:{(MIB+one)//512}:{(MIB+one+a)//512-1}","-t",f"2:{KIND2}","-u",f"2:{words[2]}"]
    subprocess.run(cmd+[str(out)],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    subprocess.run(["mkfs.fat","-F","32","-n","MACSETUP","-h","2048","--offset","2048","-I",str(out),str(one//1024)],check=True)
    v=Fat(out,MIB,True); v.folder(src,None,b"".join(v.at(v.place(2),32) for _ in (0,))); v.end()
    if a:
        with open(out,"r+b") as f, open(area,"rb") as g:
            f.seek(MIB+one); assert os.path.getsize(area)==a
            while b:=g.read(4*MIB): f.write(b)
    # and back again
    v=Fat(out,MIB); there={p:(c,n) for p,c,n in v.walk() if not p.endswith("/")}; here_={str(p.relative_to(src)):p for p in src.rglob("*") if p.is_file()}
    assert there.keys()==here_.keys(),there.keys()^here_.keys()
    for p,(c,n) in there.items(): assert sha(v.read(c,n) if n else [])==of_file(here_[p]),p
    print(len(there),"files are on the image as Hackbook wrote them")
    if a:
        with open(out,"rb") as f, open(area,"rb") as g:
            f.seek(MIB+one)
            while b:=g.read(4*MIB): assert f.read(len(b))==b
        print("the second part is byte for byte the same,",a,"bytes")
elif sys.argv[1] in("list","get"):
    v=Fat(sys.argv[2],START)
    for p,c,n in v.walk():
        if sys.argv[1]=="list": print(n,p); continue
        to=Path(sys.argv[3])/p
        if p.endswith("/"): to.mkdir(parents=True,exist_ok=True); continue
        to.parent.mkdir(parents=True,exist_ok=True)
        with open(to,"wb") as f:
            if n: f.writelines(v.read(c,n))
