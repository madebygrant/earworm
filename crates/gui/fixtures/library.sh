#!/usr/bin/env bash
# Real artist names, so their Deezer pages have something to show when the session is recorded.
set -euo pipefail

dir=${1:?usage: library.sh <dir>}
# It starts by emptying the folder, so only one this script made, with its marker, is ever emptied.
if [[ -e $dir && ! -e $dir/.earworm-fixture ]] && [[ -n $(ls -A "$dir" 2>/dev/null) ]]; then
  echo "library.sh: $dir has files this script did not make; give it a new or empty folder" >&2
  exit 1
fi
rm -rf "$dir"
mkdir -p "$dir"
touch "$dir/.earworm-fixture"
now=$(date +%s)

# cover <file> <from> <to>
cover() {
  ffmpeg -nostdin -loglevel error -f lavfi -i "gradients=s=600x600:c0=$2:c1=$3:x0=0:y0=0:x1=600:y1=600:d=1" -frames:v 1 "$1"
}

# track <folder> <n> <artist> <title> <album> <year> <cover>
track() {
  local file
  file=$(printf '%s/%02d - %s - %s.m4a' "$1" "$2" "$3" "$4")
  ffmpeg -nostdin -loglevel error -f lavfi -i "sine=frequency=$((200 + $2 * 40)):duration=4" -i "$7" \
    -map 0:a -map 1:v -c:a aac -b:a 64k -c:v mjpeg -disposition:v attached_pic \
    -metadata artist="$3" -metadata title="$4" -metadata album="$5" -metadata date="$6" -metadata track="$2" "$file"
}

# folder <name> <kind> <url-or-empty> then lines of "artist|title|album|year|from|to" on stdin
folder() {
  local name=$1 kind=$2 url=$3 path="$dir/$1" n=0 manifest=""
  mkdir -p "$path"
  while IFS='|' read -r artist title album year from to; do
    n=$((n + 1))
    local art="$path/.art-$n.png"
    cover "$art" "$from" "$to"
    track "$path" "$n" "$artist" "$title" "$album" "$year" "$art"
    rm "$art"
    manifest+=$(printf 'fx%s%07d\t%02d - %s - %s.m4a\n' "${name:0:2}" "$n" "$n" "$artist" "$title")$'\n'
  done
  if [[ -n $url ]]; then
    printf '#url\t%s\n#synced\t%s\n#kind\t%s\n%s' "$url" "$now" "$kind" "$manifest" > "$path/.earworm"
  fi
}

folder "Hans Zimmer - Dune (Original Motion Picture Soundtrack)" album "https://music.youtube.com/playlist?list=OLAK5uy_fixturedune" <<'EOF'
Hans Zimmer|Dream of Arrakis|Dune (Original Motion Picture Soundtrack)|2021|0xC8A060|0x2A1A10
Hans Zimmer|Herald of the Change|Dune (Original Motion Picture Soundtrack)|2021|0xC8A060|0x2A1A10
Hans Zimmer|Paul's Dream|Dune (Original Motion Picture Soundtrack)|2021|0xC8A060|0x2A1A10
Hans Zimmer|Leaving Caladan|Dune (Original Motion Picture Soundtrack)|2021|0xC8A060|0x2A1A10
Hans Zimmer|Ripples in the Sand|Dune (Original Motion Picture Soundtrack)|2021|0xC8A060|0x2A1A10
EOF

folder "Night Tapes - portals" album "https://music.youtube.com/playlist?list=OLAK5uy_fixtureportals" <<'EOF'
Night Tapes|enter|portals|2025|0x3B6FD8|0x7CDDB2
Night Tapes|television|portals|2025|0x3B6FD8|0x7CDDB2
Night Tapes|swordsman|portals|2025|0x3B6FD8|0x7CDDB2
Night Tapes|lemon tree midnight|portals|2025|0x3B6FD8|0x7CDDB2
EOF

folder "CHVRCHES - Screen Violence" album "https://music.youtube.com/playlist?list=OLAK5uy_fixturescreen" <<'EOF'
CHVRCHES|Asking for a Friend|Screen Violence|2021|0xD82A2A|0x3A0A0A
CHVRCHES|He Said She Said|Screen Violence|2021|0xD82A2A|0x3A0A0A
CHVRCHES|California|Screen Violence|2021|0xD82A2A|0x3A0A0A
CHVRCHES|Violent Delights|Screen Violence|2021|0xD82A2A|0x3A0A0A
EOF
# A track the manifest lists whose file has gone, which the library counts as missing.
rm "$dir/CHVRCHES - Screen Violence/03 - CHVRCHES - California.m4a"

folder "Late Night Drive" playlist "https://www.youtube.com/playlist?list=PLfixturelatenight" <<'EOF'
Coldplay|Clocks|A Rush of Blood to the Head|2002|0xE8E8E8|0x3A3A3A
Sleep Token|The Summoning|Take Me Back to Eden|2023|0x3A3A3A|0xC8A040
Johnny Cash|Hurt|American IV: The Man Comes Around|2002|0x9A9A9A|0x1A1A1A
Dreamcatcher|Scream|Dystopia: The Tree of Language|2020|0xD8389A|0x2A1A3A
Hans Zimmer|Cornfield Chase|Interstellar (Original Motion Picture Soundtrack)|2014|0x1A6AA8|0x0E2A4A
EOF

folder "Bohren & der Club of Gore - Sunset Mission" "" "" <<'EOF'
Bohren & der Club of Gore|Prowler|Sunset Mission|2000|0xC07A4A|0x1C1C22
Bohren & der Club of Gore|On Demon Wings|Sunset Mission|2000|0xC07A4A|0x1C1C22
Bohren & der Club of Gore|Midnight Black Earth|Sunset Mission|2000|0xC07A4A|0x1C1C22
EOF

echo "library in $dir"
