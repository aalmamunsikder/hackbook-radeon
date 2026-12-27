# waits for the console after a start; starts again if OpenCore stopped
for n in 1 2; do for i in $(seq 30); do sleep 3; grep -a -q 'sh-3.2#\|Halting\|panic(' serial.txt 2>/dev/null && break; done
grep -a -q Halting serial.txt && [ $n = 1 ] && { echo "OpenCore stopped, once more"; : > serial.txt; python3 vm.py mon system_reset >/dev/null; continue; }; break; done; sleep 4
tr -d '\r' < serial.txt | grep -a -n -i 'cannot be found\|halting\|lilu\|radeon\|panic' | cut -c1-220 | head -20
