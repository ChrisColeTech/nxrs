#!/bin/zsh
# Copies an iOS game folder (<name>.nxrsgame, docs/LAUNCHER_CONTRACT.md "iOS game folders") into a folder on a
# drive and proves the copy before anything that was there is touched:
#
#     scripts/ios_drive_copy.sh <game folder> <drive folder>
#
# 1. the source must verify against its own checksums.sha256 (the builder writes it);
# 2. the copy goes to <drive folder>/<name>.nxrsgame.part (no resource forks, no extended attributes, no dot
#    files); a copy error stops here;
# 3. every file of the copy is read back and compared with the list: the list must have as many lines as the
#    source's, every line must read OK, and the count of OK lines must equal the count of lines. An empty or
#    unreadable list is a failure, never "nothing differs" (2026-12-12: a check that took 0 of 0 for a pass
#    let a good folder be removed);
# 4. only then is the folder that was there moved aside (<name>.nxrsgame.old), the copy renamed into place,
#    and the old one removed.
# Any failure leaves what was on the drive as it was and the bad copy as .part, and says which step failed.
set -u
src=${1:?usage: ios_drive_copy.sh <game folder> <drive folder>}
drive=${2:?usage: ios_drive_copy.sh <game folder> <drive folder>}
src=${src%/}
name=$(basename "$src")
dst="$drive/$name"
part="$dst.part"
old="$dst.old"
fail() { echo "NOT COPIED ($1). What was on the drive is as it was."; exit 1; }

[ -f "$src/game.json" ] && [ -f "$src/checksums.sha256" ] || fail "the source is no game folder with a checksums.sha256"
[ -d "$drive" ] || fail "the drive folder is not there"
[ -e "$old" ] && fail "$old exists from an earlier run: look at it first"
want=$(wc -l < "$src/checksums.sha256" | tr -d ' ')
[ "$want" -gt 0 ] || fail "the source's list is empty"
ok=$(cd "$src" && shasum -a 256 -c checksums.sha256 2>/dev/null | grep -c ': OK$')
[ "$ok" = "$want" ] || fail "the source itself does not verify: $ok of $want"
echo "source verifies: $want files"

rm -rf "$part"
t0=$(date +%s)
ditto --norsrc --noextattr --noacl "$src" "$part" || fail "the copy reported errors"
dot_clean -m "$part" 2>/dev/null
find "$part" \( -name '._*' -o -name .DS_Store \) -delete
echo "copied in $(( $(date +%s) - t0 )) s"

t1=$(date +%s)
have=$(wc -l < "$part/checksums.sha256" 2>/dev/null | tr -d ' ')
[ "${have:-0}" = "$want" ] || fail "the copy's list has ${have:-0} lines, the source's $want"
ok=$(cd "$part" && shasum -a 256 -c checksums.sha256 2>/dev/null | grep -c ': OK$')
[ "$ok" = "$want" ] || fail "read back: $ok of $want files are the source's"
echo "read back in $(( $(date +%s) - t1 )) s: all $want files are the source's"

if [ -e "$dst" ]; then mv "$dst" "$old" || fail "the folder that was there could not be moved aside"; fi
mv "$part" "$dst" || { [ -e "$old" ] && mv "$old" "$dst"; fail "the copy could not be renamed into place"; }
rm -rf "$old"
echo "in place: $dst ($(find "$dst" -type f | wc -l | tr -d ' ') files, $(find "$dst" -name '.*' | wc -l | tr -d ' ') dot files)"
