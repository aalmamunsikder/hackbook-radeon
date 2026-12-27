# ask.sh <seconds> <line ...>: answers without the noise
python3 ser.py "$@" > ask.log; tr -d '\r' < ask.log | grep -a -v -E 'nx_volume|failed lookup|requestor|AHCI|vnode_create|SATA' | cut -c1-260
