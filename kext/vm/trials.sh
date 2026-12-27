# trials.sh <card numbers>   starts the virtual Mac once for each; "none" is a start without a trial
cd "$(dirname "$0")"; mkdir -p trials
for n in "$@"; do
 a=""; [ $n = none ] || a="radeontrial=$n"
 bash stick.sh serial=3 -liludbgall $a > stick.log 2>&1
 bash run.sh > qemu.log 2>&1 &
 end=""
 for try in 1 2 3; do
  for i in $(seq 90); do sleep 4; grep -a -q 'trial: library\|panic(\|Halting' serial.txt 2>/dev/null && break; [ $n = none ] && [ $i = 35 ] && break; done
  if grep -a -q Halting serial.txt; then echo "$n: OpenCore stopped, once more"; : > serial.txt; python3 vm.py mon system_reset > /dev/null; else break; fi
 done
 sleep 60; tr -d '\r' < serial.txt > trials/$n.txt; python3 vm.py shot trial-$n > /dev/null
 echo "=== $n: $(grep -a -o "trial: library.*" trials/$n.txt | tail -1), panic $(grep -a -c 'panic(' trials/$n.txt)"
 python3 vm.py mon quit > /dev/null; wait
done
