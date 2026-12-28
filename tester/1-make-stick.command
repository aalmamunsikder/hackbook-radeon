#!/bin/bash
# Hackbook Radeon test, step 1: puts a copy of this PC's startup files on an empty USB stick and adds the test driver there.
# It only reads the PC's drives. The only thing it writes to is the stick named RADEON.
# The shell reads everything between { and } before it starts. A file that was cut short does nothing.
{
PATH=/usr/bin:/bin:/usr/sbin:/sbin; export PATH LC_ALL=C
PB=/usr/libexec/PlistBuddy
STICK=/Volumes/RADEON
say() { printf '%s\n' "$@"; }
stop() { say "" "STOPPED: $1" "${@:2}" "" "Your PC was not changed."; exit 1; }
yes_() { local a; printf '%s (y/n) ' "$1"; read -r a || a=n; case "$a" in y|Y|yes|Yes|YES) return 0;; esac; return 1; }
here=$(cd "$(dirname "$0")" && pwd) || exit 1
files=$here/files

say "" "Hackbook Radeon test - step 1: make the USB stick" ""
[ "$(uname)" = Darwin ] || stop "This works in macOS only."
[ "$(id -u)" != 0 ] || stop "Please start it without sudo. It asks for your password itself."
[ -r "$files/HackbookRadeon.kext/Contents/MacOS/HackbookRadeon" ] && [ -r "$files/Lilu.kext/Contents/MacOS/Lilu" ] && [ -r "$files/cards.txt" ] \
  || stop "Files of this package are missing." "Unpack the whole package first, and keep its folder together."
macos=$(sw_vers -productVersion)
case "$macos" in 15|15.*) ;; *) stop "This PC runs macOS $macos. The test driver is only for macOS Sequoia (15).";; esac
say "macOS $macos"
[ "$macos" = "$(cat "$files/macos.txt")" ] || say "  The driver was checked with macOS $(cat "$files/macos.txt"). On yours it may decide to do nothing."

# ---- the card: every AMD device whose number is on our list
# The RX 6750 GRE 10GB has the number of the RX 6600 (73ff) but another chip. Only its version (df) tells them apart.
# (RADEON_CARD and RADEON_ARGS are for our own trials in a PC without such a card.)
found=$(ioreg -l -w0 -c IOPCIDevice | awk '
  function hex(s) { sub(/.*</,"",s); sub(/>.*/,"",s); return s }
  function tell() { if (v ~ /^0210/ && d != "") print substr(d,3,2) substr(d,1,2) (d ~ /^ff73/ && r ~ /^df/ ? "-df" : ""); v = d = r = "" }
  /\+-o / { tell() }  /"vendor-id" = </ { v = hex($0) }  /"device-id" = </ { d = hex($0) }  /"revision-id" = </ { r = hex($0) }  END { tell() }' | sort -u)
[ -z "$RADEON_CARD" ] || found=$RADEON_CARD
card=""; name=""; kind=""
for n in $found; do
  line=$(grep -i "^$n " "$files/cards.txt") || continue
  [ -z "$card" ] || [ "$card" = "$n" ] || stop "There are two different RX 6000 cards in this PC." "Please take one out for the test."
  card=$n; kind=$(say "$line" | cut -d' ' -f2); name=$(say "$line" | cut -d' ' -f3-)
done

# ---- the stick
[ -d "$STICK" ] || stop "There is no USB stick with the name RADEON." "Erase one in Disk Utility as the guide shows: name RADEON, format MS-DOS (FAT)." "Everything on that stick will be gone, so take an empty one."
tmp=$(mktemp -d) || exit 1
mounted=""
tidy() { local d; for d in $mounted; do sudo -n diskutil unmount "$d" >/dev/null 2>&1; done; rm -rf "$tmp"; }
trap tidy EXIT
trap 'exit 1' INT TERM
about() { "$PB" -c "Print :$1" "$tmp/info.plist" 2>/dev/null; }
diskutil info -plist "$STICK" > "$tmp/info.plist" || stop "The stick can't be read."
[ "$(about MountPoint)" = "$STICK" ] || stop "RADEON is a folder and not a USB stick."
[ "$(about Internal)" = false ] || [ "$(about RemovableMediaOrExternalDevice)" = true ] || stop "RADEON is a drive inside this PC and not a USB stick." "Nothing is written to it."
[ "$(about FilesystemType)" = msdos ] || stop "The stick has the wrong format." "Erase it again in Disk Utility: format MS-DOS (FAT), not ExFAT and not Mac OS Extended."
other=$(ls -A "$STICK" | grep -v -E '^(\..*|EFI|radeon-test\.txt|panic-.*\.txt|opencore-.*\.txt)$')
[ -z "$other" ] || stop "There are other files on the stick RADEON:" "$(say "$other" | head -5)" "Take an empty stick, or erase this one in Disk Utility."
[ ! -d "$STICK/EFI" ] || [ -f "$STICK/radeon-test.txt" ] || stop "There are startup files on the stick that this test did not make." "Take an empty stick."

try=1
if [ -f "$STICK/radeon-test.txt" ]; then
  say "" "This stick was made for the test before. Which try should it be now?" "  1  the first try (without WhateverGreen)" "  2  the second try (with WhateverGreen, if you use it)"
  printf 'Type 1 or 2: '; read -r a || a=""
  case "$a" in 1|2) try=$a;; *) stop "That was neither 1 nor 2.";; esac
fi

# ---- the startup files of this PC
say "" "Looking for the startup files of this PC (OpenCore)." "macOS may ask for your password now. You don't see it while you type."
sudo -v || stop "It does not work without the password: only then macOS shows the startup files."
for d in $(diskutil list | awk '$2=="EFI"{print $NF}' | grep -E '^disk[0-9]+s[0-9]+$'); do
  diskutil info -plist "$d" > "$tmp/info.plist" || continue
  [ -n "$(about MountPoint)" ] && continue
  sudo diskutil mount readOnly "$d" >/dev/null 2>&1 && mounted="$mounted $d"
done
own=$(nvram 4D1FDA02-38C7-4A6A-9CC6-4BCCA8B30102:boot-path 2>/dev/null | sed -n 's/.*HD([0-9]*,GPT,\([0-9A-Fa-f-]*\).*/\1/p' | tr a-f A-F)
count=0; sure=""
for v in /Volumes/*; do
  [ "$v" != "$STICK" ] && [ -r "$v/EFI/OC/config.plist" ] && [ -r "$v/EFI/OC/OpenCore.efi" ] || continue
  diskutil info -plist "$v" > "$tmp/info.plist" 2>/dev/null || continue
  count=$((count + 1)); place[count]=$v
  model=$(diskutil info "$(about ParentWholeDisk)" 2>/dev/null | sed -n 's/^ *Device \/ Media Name: *//p')
  what[count]="$(about VolumeName) on ${model:-a drive} ($(about ParentWholeDisk)), changed $(stat -f %Sm -t %Y-%m-%d "$v/EFI/OC/config.plist")"
  [ -n "$own" ] && [ "$(about DiskUUID)" = "$own" ] && sure=$count
done
[ $count -gt 0 ] || stop "No OpenCore startup files were found." "The test needs a PC that starts macOS with OpenCore. If yours are on a USB stick, plug it in as well."
if [ -n "$sure" ]; then pick=$sure
elif [ $count = 1 ]; then pick=1
else
  say "" "There are several. With which one does this PC start macOS?"
  for ((i = 1; i <= count; i++)); do say "  $i  ${what[i]}"; done
  printf 'Type the number: '; read -r pick || pick=""
  case "$pick" in ''|*[!0-9]*) stop "That was not a number of the list.";; esac
  [ "$pick" -ge 1 ] && [ "$pick" -le $count ] || stop "That was not a number of the list."
fi
from=${place[pick]}/EFI
say "  Found: ${what[pick]}"
[ ! -e "$from/OC/vault.plist" ] || stop "These startup files are sealed (OpenCore's vault)." "A sealed copy can't be changed. Please ask the person who gave you this package."
need=$(du -sk "$from/OC" | cut -f1); free=$(df -k "$STICK" | awk 'NR==2{print $4}')
[ "$free" -gt $((need + 20000)) ] || [ -d "$STICK/EFI" ] || stop "The stick is too small."

# ---- everything is made and changed in a folder first, and goes to the stick when it is right
new=$tmp/EFI; mkdir -p "$new/BOOT"
cp -RX "$from/OC" "$new/OC" || stop "The startup files can't be read."
boot=$(ls "$from/BOOT" 2>/dev/null | grep -i '^bootx64\.efi$')
if [ -n "$boot" ] && grep -a -q OpenCore "$from/BOOT/$boot"; then cp -X "$from/BOOT/$boot" "$new/BOOT/BOOTx64.efi"; else cp -X "$files/BOOTx64.efi" "$new/BOOT/BOOTx64.efi"; fi
chmod -R u+w "$new"; find "$new" -name '._*' -delete
c=$new/OC/config.plist; changes=$tmp/changes
plutil -convert xml1 "$c" >/dev/null 2>&1 || stop "The file config.plist of this PC can't be read."
note() { say "  $1" >> "$changes"; }
get() { "$PB" -c "Print $1" "$c" 2>/dev/null; }
# put <place> <type> <value>: sets it, and makes it if it is not there
put() { "$PB" -c "Set $1 $3" "$c" 2>/dev/null || "$PB" -c "Add $1 $2 $3" "$c" 2>/dev/null || stop "A setting could not be changed: $1"; }
get :Kernel:Add >/dev/null || stop "The file config.plist of this PC has no list of drivers."

# drivers
i=0; lilu=""
while path=$(get ":Kernel:Add:$i:BundlePath"); do
  on=$(get ":Kernel:Add:$i:Enabled")
  case "$path" in
    *Lilu.kext) lilu=$i; rm -rf "$new/OC/Kexts/$path"; cp -RX "$files/Lilu.kext" "$new/OC/Kexts/$path" || stop "Lilu can't be copied."
      for k in MinKernel MaxKernel; do put ":Kernel:Add:$i:$k" string ""; done
      put ":Kernel:Add:$i:Enabled" bool true; note "Lilu replaced by version 1.7.2";;
    *HackbookRadeon.kext) put ":Kernel:Add:$i:Enabled" bool false;;
    *NootRX.kext|*NootedRed.kext) [ "$on" != true ] || { put ":Kernel:Add:$i:Enabled" bool false; note "${path##*/} off: two Radeon drivers can't run together"; };;
    *WhateverGreen.kext) [ "$on" != true ] || [ $try = 2 ] || { put ":Kernel:Add:$i:Enabled" bool false; note "WhateverGreen off (first try)"; };;
  esac
  i=$((i + 1))
done
driver() {
  "$PB" -c "Add :Kernel:Add: dict" "$c" || stop "The driver can't be added."
  put ":Kernel:Add:$i:Arch" string Any; put ":Kernel:Add:$i:BundlePath" string "$1.kext"; put ":Kernel:Add:$i:Comment" string "Hackbook Radeon test"
  put ":Kernel:Add:$i:Enabled" bool true; put ":Kernel:Add:$i:ExecutablePath" string "Contents/MacOS/$1"; put ":Kernel:Add:$i:PlistPath" string Contents/Info.plist
  put ":Kernel:Add:$i:MinKernel" string ""; put ":Kernel:Add:$i:MaxKernel" string ""
  rm -rf "$new/OC/Kexts/$1.kext"; cp -RX "$files/$1.kext" "$new/OC/Kexts/$1.kext" || stop "The driver can't be copied."
  i=$((i + 1))
}
[ -n "$lilu" ] || { driver Lilu; note "Lilu 1.7.2 added"; }
driver HackbookRadeon; note "HackbookRadeon $(cat "$files/version.txt") added"

# places where startup files hide a card or give it another number
i=0
while path=$(get ":ACPI:Add:$i:Path"); do
  if [ "$(get ":ACPI:Add:$i:Enabled")" = true ] && say "$path" | grep -q -i -E 'd?gpu.*(off|disable|spoof)|(off|disable|spoof).*d?gpu|nohybgfx'; then
    put ":ACPI:Add:$i:Enabled" bool false; note "$path off: it hides a card or changes its number"; hidden=1
  fi
  i=$((i + 1))
done
"$PB" -x -c "Print :DeviceProperties:Add" "$c" 2>/dev/null | sed -n 's/^	<key>\(.*\)<\/key>$/\1/p' > "$tmp/devices"
while IFS= read -r device; do
  p=":DeviceProperties:Add:$device"
  hex=$("$PB" -x -c "Print $p:device-id" "$c" 2>/dev/null | sed -n '/<data>/,/<\/data>/p' | sed 's/<[^>]*>//g' | tr -d ' \t\n' | base64 -d 2>/dev/null | od -An -tx1 | tr -d ' \n')
  case "$hex" in ??7[34]0000) "$PB" -c "Delete $p:device-id" "$c" && note "false card number 0x${hex:2:2}${hex:0:2} removed";; esac
  if "$PB" -c "Print $p:disable-gpu" "$c" >/dev/null 2>&1; then "$PB" -c "Delete $p:disable-gpu" "$c" && { note "a switched-off graphics card is on again"; hidden=1; }; fi
done < "$tmp/devices"

# settings for the test
B=":NVRAM:Add:7C436110-AB2A-4BBB-A880-FE41995C9F82"; D=":NVRAM:Delete:7C436110-AB2A-4BBB-A880-FE41995C9F82"
args=""
for a in $(get "$B:boot-args"); do
  case "$a" in
    -wegnoegpu) hidden=1; note "-wegnoegpu removed: it switches the card off";;
    -radeonoff|-liluoff|-radvesa|-v|keepsyms=*|debug=*|-radeondbg|radeontrial=*) ;;
    *) args="$args $a";;
  esac
done
args="$args -v keepsyms=1 debug=0x100 -radeondbg${RADEON_ARGS:+ $RADEON_ARGS}"
get "$B" >/dev/null || "$PB" -c "Add $B dict" "$c"
put "$B:boot-args" string "'${args# }'"
get "$D" >/dev/null || "$PB" -c "Add $D array" "$c"
get "$D" | grep -q '^ *boot-args$' || "$PB" -c "Add $D: string boot-args" "$c"
put :NVRAM:WriteFlash bool false            # what the test sets is forgotten when the PC is switched off
put :Misc:Boot:LauncherOption string Disabled   # no new entry in the firmware's list
put :Misc:Boot:ShowPicker bool true
put :Misc:Debug:Target integer 67; put :Misc:Debug:AppleDebug bool true; put :Misc:Debug:ApplePanic bool true; put :Misc:Debug:DisableWatchDog bool true
note "text on the screen while starting, and a log on the stick"
plutil -lint "$c" >/dev/null || stop "The changed settings are not right."

if [ -z "$card" ]; then
  say "" "No Radeon of the RX 6000 series was found in this PC."
  if [ -n "$hidden" ]; then say "Your startup files switch a card off. On the stick it is on."; yes_ "Is there really an RX 6000 card in this PC?" || stop "The test needs such a card."
  else stop "The test needs such a card." "AMD cards that macOS sees: ${found:-none}"; fi
else
  say "" "Card: $name ($card)"
  if [ "$kind" = apple ]; then
    say "macOS has its own driver for this number, so this card may work without the test." "It is right to go on if macOS doesn't run your card, or if your startup files give it a false number."
    yes_ "Go on?" || stop "Nothing was written."
  fi
fi
{ say "Hackbook Radeon test" "driver $(cat "$files/version.txt"), try $try" "made $(date '+%Y-%m-%d %H:%M'), macOS $macos" "card ${card:-not seen} $name" "changed on this stick, compared with the PC's own startup files:"; cat "$changes"; } > "$tmp/radeon-test.txt"

# ---- to the stick
say "" "Writing to the stick RADEON ..."
rm -rf "$STICK/EFI" "$STICK"/opencore-*.txt "$STICK"/panic-*.txt
cp -RX "$new" "$STICK/EFI" && cp -X "$tmp/radeon-test.txt" "$STICK/radeon-test.txt" || { rm -rf "$STICK/EFI"; stop "The stick can't be written."; }
find "$STICK/EFI" -name '._*' -delete 2>/dev/null
sync
diff -r "$new" "$STICK/EFI" >/dev/null || { rm -rf "$STICK/EFI"; stop "What is on the stick is not what was written." "The stick may be broken. Take another one."; }
say "" "DONE. The stick is ready (try $try)." "" "$(cat "$changes")" "" \
  "Next, as the guide shows:" \
  "  1. Save your work and switch the PC off." \
  "  2. Connect the monitor to the Radeon card." \
  "  3. Switch on, open the boot menu of your PC and choose the USB stick." "" \
  "The way back: switch off, take the stick out, switch on."
exit 0
}
