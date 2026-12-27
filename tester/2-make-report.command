#!/bin/bash
# Hackbook Radeon test, step 2: collects what we need to see how the test went, into one file on the desktop.
# It changes nothing and sends nothing. Names and serial numbers are taken out.
{
PATH=/usr/bin:/bin:/usr/sbin:/sbin; export PATH LC_ALL=C
PB=/usr/libexec/PlistBuddy
STICK=/Volumes/RADEON
say() { printf '%s\n' "$@"; }
say "" "Hackbook Radeon test - step 2: make the report" ""
[ "$(uname)" = Darwin ] || { say "This works in macOS only."; exit 1; }
tmp=$(mktemp -d) || exit 1
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM
name="Radeon report $(date '+%Y-%m-%d %H.%M')"; out=$tmp/$name; mkdir -p "$out"

say "What happened when you started with the stick?" \
  "  1  The desktop came up and feels quick" "  2  The desktop came up but is slow or looks wrong" "  3  The screen went black" \
  "  4  Text on the screen, and it stopped there" "  5  The PC restarted by itself" "  6  macOS did not even begin to start" "  7  Something else"
printf 'Type a number: '; read -r seen || seen=""
printf 'Which monitor cable is on the Radeon (HDMI, DisplayPort, ...)? '; read -r cable || cable=""
printf 'Anything else we should know? '; read -r more || more=""
case "$seen" in 1) seen="1 desktop, quick";; 2) seen="2 desktop, slow or wrong";; 3) seen="3 black screen";; 4) seen="4 text, stopped";; 5) seen="5 restarted by itself";; 6) seen="6 macOS did not begin";; *) seen="7 something else ($seen)";; esac
say "seen: $seen" "cable: $cable" "more: $more" > "$out/answers.txt"

say "" "macOS may ask for your password now, to show the system's own messages. You don't see it while you type."
sudo dmesg > "$out/messages.txt" || rm -f "$out/messages.txt"
kept=/private/var/log/HackbookRadeon.txt   # the driver writes it during the test
if [ -f $kept ]; then { ls -lT $kept; cat $kept; } > "$out/driver.txt"; sudo -n rm -f $kept; fi
say "" "Collecting. This takes a few minutes."
{ sw_vers; uname -v; sysctl -n machdep.cpu.brand_string hw.model hw.memsize; say "boot arguments: $(sysctl -n kern.bootargs)"; uptime; } > "$out/pc.txt" 2>&1
{ say "== our driver"; ioreg -r -c HackbookRadeon -w0
  say "== kernel extensions"; kmutil showloaded 2>/dev/null | grep -i -E 'radeon|amd|lilu|whatever|noot|virtualsmc|graphics'
  say "== cards"; ioreg -l -w0 -c IOPCIDevice | grep -E '\+-o |"(vendor-id|device-id|revision-id|subsystem-id|subsystem-vendor-id|class-code|IOName|pcidebug|HackbookRadeon|IOPCIExpressLinkStatus)"' | grep -B12 -A4 -i -E '"vendor-id" = <0210'
  say "== graphics"; for k in IOAccelerator IOFramebuffer; do ioreg -r -c $k -d 1 -w0; done
  system_profiler SPDisplaysDataType; } 2>&1 | grep -v -i -E 'EDID|serial' > "$out/graphics.txt"
log show --last 2d --style compact --predicate 'processID == 0 AND (sender CONTAINS[c] "radeon" OR eventMessage CONTAINS[c] "radeon" OR eventMessage CONTAINS[c] "AMD" OR eventMessage CONTAINS "GPU" OR eventMessage CONTAINS "IOAccel" OR eventMessage CONTAINS[c] "lilu" OR eventMessage CONTAINS "Darwin Kernel Version" OR eventMessage CONTAINS "AGDP" OR eventMessage CONTAINS "psp")' 2>&1 | tail -n 30000 > "$out/log.txt"
mkdir "$out/crashes"
for d in /Library/Logs/DiagnosticReports "$HOME/Library/Logs/DiagnosticReports"; do
  find "$d" -maxdepth 1 -type f -mtime -3 \( -name '*.panic' -o -name '*gpu*' -o -name 'WindowServer*' \) -exec cp {} "$out/crashes/" \; 2>/dev/null
done
if [ -f "$STICK/radeon-test.txt" ]; then
  mkdir "$out/stick"
  cp "$STICK/radeon-test.txt" "$out/stick/"
  for f in $(cd "$STICK" && ls -t | grep -E '^(opencore|panic)-.*\.txt$' | head -6); do cp "$STICK/$f" "$out/stick/"; done
  if cp "$STICK/EFI/OC/config.plist" "$out/stick/config.plist" 2>/dev/null; then
    "$PB" -c "Delete :PlatformInfo" "$out/stick/config.plist" >/dev/null 2>&1
    "$PB" -c "Delete :Misc:Security" "$out/stick/config.plist" >/dev/null 2>&1
    ! grep -q PlatformInfo "$out/stick/config.plist" || rm -f "$out/stick/config.plist"
  fi
  (cd "$STICK/EFI/OC" && find ACPI Drivers Kexts -maxdepth 1) > "$out/stick/files.txt" 2>/dev/null
else
  say "The stick RADEON is not plugged in. The report is better with it."
fi

# Names and numbers that belong to the person or the PC.
hide() { [ ${#1} -lt 3 ] || printf '%s\n' "$1" | sed 's/[][\\/.*^$&]/\\&/g; s/^/s\/[[:<:]]/; s/$/[[:>:]]\/(removed)\/g/'; }
{ ioreg -rd1 -c IOPlatformExpertDevice | sed -n -E 's/.*"(IOPlatformSerialNumber|IOPlatformUUID)" = "(.*)"/\2/p'
  if [ -f "$STICK/EFI/OC/config.plist" ]; then for k in SystemSerialNumber MLB SystemUUID; do "$PB" -c "Print :PlatformInfo:Generic:$k" "$STICK/EFI/OC/config.plist" 2>/dev/null; done; fi
  scutil --get ComputerName; scutil --get LocalHostName; hostname -s; id -F; id -un; } 2>/dev/null | sort -u | while IFS= read -r word; do hide "$word"; done > "$tmp/hide"
find "$out" -type f | while IFS= read -r f; do sed -f "$tmp/hide" "$f" > "$tmp/clean" && cat "$tmp/clean" > "$f"; done

zip=$HOME/Desktop/$name.zip
(cd "$tmp" && ditto -c -k --keepParent "$name" "$zip") || { zip=$HOME/$name.zip; (cd "$tmp" && ditto -c -k --keepParent "$name" "$zip") || { say "The report can't be saved."; exit 1; }; }
say "" "DONE. The report is here:" "  $zip" "" "Please send this file, and a photo of the screen if it stopped." "You can open it first and look: it has only text files in it."
exit 0
}
