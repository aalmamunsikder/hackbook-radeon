import subprocess,base64,sys
L=["/sbin/mount -P 1; /sbin/mount -P 2", "cd /System/Volumes/Data/Library && pwd"]
for f,to in (("hb.sh","hb.sh"),("hb.plist","LaunchDaemons/hb.plist")):
    b=base64.b64encode(open(f,"rb").read()).decode(); L.append("rm -f x")
    L+=["printf %s "+b[i:i+160]+" >> x" for i in range(0,len(b),160)]; L.append(f"base64 -d < x > {to}; chmod 644 {to}; chown 0:0 {to}; cksum {to}")
L.append("rm -f x; ls -l LaunchDaemons hb.sh; sync")
subprocess.run([sys.executable,"ser.py","9",*L])
