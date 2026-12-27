# runs in the virtual Mac at every start (LaunchDaemon hb.plist): does what vm-run.sh on a stick says
sleep 45; diskutil mount MACSETUP; diskutil mount RADEON   # before a login macOS opens no sticks by itself
for v in /Volumes/*; do [ -f "$v/vm-run.sh" ] && { bash "$v/vm-run.sh" "$v" > /var/log/vm-run.txt 2>&1; { echo HB-BEGIN; cat /var/log/vm-run.txt; echo HB-END; } > /dev/console; cp /var/log/vm-run.txt "$v/vm-out.txt"; sync; }; done
