# the virtual Mac with stick-radeon.img; its own copy of the drive, its own memory limit
cd "$(dirname "$0")"; rm -f mon qmp ser serial.txt
exec systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 nice qemu-system-x86_64 -name hackbook-radeon -enable-kvm -machine q35 -m 5120 -smp 4,cores=2,threads=2,sockets=1 \
 -cpu Skylake-Client-v3,vendor=GenuineIntel,kvm=on,+invtsc,vmware-cpuid-freq=on,pmu=off -display none -vga none -device VGA,xres=1920,yres=1080,edid=on,vgamem_mb=8 \
 -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd -drive if=pflash,format=raw,file=vars-radeon.fd \
 -global ICH9-LPC.disable_s3=1 -device qemu-xhci,id=x,addr=0x14,p2=10,p3=6 -device usb-tablet,bus=x.0,port=4 -device usb-kbd,bus=x.0,port=5 \
 -drive id=s,if=none,format=raw,cache=writeback,file=stick-radeon.img -device usb-storage,drive=s,bus=x.0,port=1,removable=on,bootindex=1 \
 -drive id=t,if=none,format=qcow2,cache=unsafe,discard=unmap,file=drive-radeon.qcow2 -device ide-hd,bus=ide.0,drive=t,rotation_rate=1,bootindex=2,model=EXAMPLE-SSD-64 \
 -nic none $EXTRA -chardev socket,id=c,path=ser,server=on,wait=off,logfile=serial.txt -serial chardev:c -monitor unix:mon,server,nowait -qmp unix:qmp,server,nowait
