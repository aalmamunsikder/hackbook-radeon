# stick.sh <boot arguments to add>   makes stick-radeon.img from efi/ and the built driver
cd "$(dirname "$0")"; rm -rf sticks/radeon stick-radeon.img; mkdir -p sticks/radeon; cp -r efi/EFI sticks/radeon/; cp -r ../kext/HackbookRadeon.kext sticks/radeon/EFI/OC/Kexts/
python3 - "$*" <<'P'
import plistlib,sys,os
p='sticks/radeon/EFI/OC/config.plist'; c=plistlib.load(open(p,'rb')); a=c['Kernel']['Add']
i=[k['BundlePath'] for k in a].index('WhateverGreen.kext'); n=dict(a[i],BundlePath='HackbookRadeon.kext',ExecutablePath='Contents/MacOS/HackbookRadeon',PlistPath='Contents/Info.plist',Comment='',Enabled=True)
a.insert(i+1,n); n=c['NVRAM']['Add']['7C436110-AB2A-4BBB-A880-FE41995C9F82']; n['boot-args']=n['boot-args'].replace(' agdpmod=pikera','')+' '+sys.argv[1]
for k in a:
    if k['BundlePath']=='WhateverGreen.kext' and os.environ.get('NOWEG'): k['Enabled']=False
plistlib.dump(c,open(p,'wb')); print(n['boot-args'])
P
echo 11111111-2222-4333-8444-555555555555 > sticks/radeon.partition; python3 image.py make radeon 300000000
