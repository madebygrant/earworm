#!/usr/bin/env bash
# Needs network: the artist page asks Deezer.
set -euo pipefail

root=$(cd "$(dirname "$0")/../../.." && pwd)
out=$root/target/fixture
library=$out/library
session=$out/session.json
drive=$out/drive.js

"$root/crates/gui/fixtures/library.sh" "$library"
cargo build -p earworm-gui --manifest-path "$root/Cargo.toml"

started=""
if ! lsof -ti tcp:1420 -sTCP:LISTEN >/dev/null; then
  (cd "$root/crates/gui" && pnpm dev >"$out/vite.log" 2>&1) &
  started=$!
  until lsof -ti tcp:1420 -sTCP:LISTEN >/dev/null; do sleep 0.5; done
fi
trap '[[ -n $started ]] && kill $(lsof -ti tcp:1420 -sTCP:LISTEN) 2>/dev/null || true' EXIT

: >"$drive"
rm -f "$session"
# Folders of its own, so your thumbnails and state are left alone. No achievements: a popup eats the next key.
XDG_CACHE_HOME=$out/cache XDG_STATE_HOME=$out/state XDG_CONFIG_HOME=$out/config \
  EARWORM_SESSION=$session EARWORM_DRIVE=$drive \
  "$root/target/debug/earworm-desktop" --dir "$library" --no-config --no-achievements --no-update-check >"$out/app.log" 2>&1 &
app=$!

key() {
  echo "window.dispatchEvent(new KeyboardEvent('keydown',{key:'$1',bubbles:true}))" >>"$drive"
  sleep "${2:-2}"
}
# Until the wall has its folders: a key pressed before then lands on the first screen's URL field.
until grep -q '"view":"Library","wall":\[[^]]' "$out/app.log" 2>/dev/null; do sleep 0.5; done
sleep 1
key b 4        # artists
key Enter 10   # the first artist's page, which asks Deezer
key Tab 6      # top tracks
key Tab 6      # related
key Escape 2
key Escape 3   # library
key Enter 6    # the first folder
key Escape 3
key q 3
key y 3
wait "$app" || true

python3 -I - "$session" <<'EOF'
import json, sys, urllib.parse
path = sys.argv[1]
msgs = json.load(open(path))["msgs"]
kinds = [m if isinstance(m, str) else next(iter(m)) for m in msgs]
first = lambda k, after=0: next(i for i in range(after, len(kinds)) if kinds[i] == k)
artists, disc = first("Artists"), first("Discography")
related = first("Related")
base = f"http://localhost:1420/?file={urllib.parse.quote(path)}"
pages = {
    "library": f"&upto={artists}",
    "artists": f"&upto={artists + 1}&keys={artists}:b",
    "artist releases": f"&upto={related + 1}&keys={artists}:b,{disc}:Enter",
    "artist top tracks": f"&upto={related + 1}&keys={artists}:b,{disc}:Enter,{related + 1}:Tab",
    "artist related": f"&upto={related + 1}&keys={artists}:b,{disc}:Enter,{related + 1}:Tab,{related + 1}:Tab",
    "open folder": "",
}
for name, q in pages.items():
    print(f"{name}: {base}{q}")
EOF
