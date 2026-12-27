#!/bin/bash
# tester.sh make | start | back   the tester's way in the virtual Mac: make the stick, start with it and make the report, start without it
# Only a virtual Mac made for tests: its user "test" may use sudo without a password while the script runs.
cd "$(dirname "$0")"; case $PWD in */target/vm) ;; *) echo "run the copy in target/vm"; exit 1;; esac
user='echo "test ALL=(ALL) NOPASSWD: ALL" > /private/etc/sudoers.d/hb; as() { sudo -u test -H "$@"; }'
settings() { echo 'echo "- nvram"; nvram boot-args; sysctl kern.bootargs; diskutil list external; ls -la /Volumes'; }
case $1 in
make)
  truncate -s 0 empty.img; truncate -s 2G empty.img
  export NOWEG=; bash stick.sh serial=3 -wegnoegpu > stick.log; mkdir -p sticks/radeon/pkg; cp -r ../tester/*/ sticks/radeon/pkg/
  { echo "$user"; echo 'd=$(diskutil list | sed -n "s/^\/dev\/\(disk[0-9]*\) (external.*/\1/p"); for x in $d; do diskutil info $x | grep -q "2.1 GB" && diskutil eraseDisk FAT32 RADEON MBR $x; done'
    echo 'cd "$1"/pkg/*/; as bash ./1-make-stick.command; echo "- without a card: $?"; echo hello > /Volumes/RADEON/mine.txt; as env RADEON_CARD=743f bash ./1-make-stick.command; echo "- with a file on it: $?"; rm /Volumes/RADEON/mine.txt'
    echo 'as env RADEON_CARD=743f RADEON_ARGS="radeontrial=0x743f serial=3" bash ./1-make-stick.command; echo "- $?"'
    echo 'mount | grep -i msdos; rm /private/etc/sudoers.d/hb'; settings; echo 'cp /Volumes/RADEON/radeon-test.txt /Volumes/RADEON/EFI/OC/config.plist "$1/"; diskutil unmountDisk $(diskutil info -plist /Volumes/RADEON | plutil -extract ParentWholeDisk raw -)'; echo "(sleep 20; shutdown -h now) > /dev/null 2>&1 &"; } > sticks/radeon/vm-run.sh
  python3 image.py make radeon 300000000 | tail -1
  export EXTRA="-drive id=e,if=none,format=raw,cache=writeback,file=empty.img -device usb-storage,drive=e,bus=x.0,port=2,removable=on";;
start)
  mkdir -p sticks/report; rm -rf sticks/report/*; cp -r ../tester/*/ sticks/report/pkg
  { echo "$user"; echo 'sleep 50; cd "$1"/pkg; printf "3\nHDMI\nthe test of the test\n" | as bash ./2-make-report.command; echo "- $?"; ls -la /Users/test/Desktop /Users/test/*.zip; cp /Users/test/Desktop/Radeon*.zip /Users/test/Radeon*.zip "$1/"; rm -f /Users/test/Desktop/Radeon*.zip /Users/test/Radeon*.zip /private/etc/sudoers.d/hb'; settings; echo "(sleep 20; shutdown -h now) > /dev/null 2>&1 &"; } > sticks/report/vm-run.sh
  echo 11111111-2222-4333-8444-666666666666 > sticks/report.partition; python3 image.py make report 300000000 | tail -1
  cp empty.img stick-radeon.img; export EXTRA="-drive id=e,if=none,format=raw,cache=writeback,file=stick-report.img -device usb-storage,drive=e,bus=x.0,port=2,removable=on";;
back) bash stick.sh serial=3 > stick.log; { settings; echo "(sleep 20; shutdown -h now) > /dev/null 2>&1 &"; } > sticks/radeon/vm-run.sh; python3 image.py make radeon 300000000 | tail -1; export EXTRA=;;
esac
# vm-run.sh switches the Mac off when it is done; its words are in vm-out.txt on the stick that it came from
[ $1 = start ] && from=stick-report.img || from=stick-radeon.img
for start in 1 2 3; do
  bash run.sh > qemu.log 2>&1 & pid=$!; again=
  for i in $(seq 140); do
    sleep 4; kill -0 $pid 2>/dev/null || break
    grep -a -q Halting serial.txt && { echo "OpenCore stopped, once more"; again=1; python3 vm.py mon quit > /dev/null; sleep 2; break; }
    [ $i = 32 ] && python3 vm.py shot tester-$1
  done
  [ $again ] || break
done
tr -d '\r' < serial.txt > trials/tester-$1.txt; grep -a 'panic(' serial.txt
kill -0 $pid 2>/dev/null && { echo "it did not switch itself off"; python3 vm.py shot tester-$1; python3 vm.py mon quit > /dev/null; }; wait
rm -rf got; mkdir got; START=1048576 python3 image.py get $from got; cat got/vm-out.txt
