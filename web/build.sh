#!/bin/sh
# Builds osmium for the browser into target/web (serve that folder with web/serve.py, which sends the cross-origin isolation headers
# shared memory needs), with the game files from your osu! install in target/web/assets: keep the page to yourself.
# NO_ASSETS=1 leaves out everything that isn't osmium's (the game files, the first-run beatmaps, the seasonal backgrounds), for a page that
# can be shared: put the `assets` folder a desktop osmium made into it. The game is built for wasm32-wasip1-threads: WASI gives it files, clocks and threads, which the page's
# JavaScript provides. That target's std isn't shipped prebuilt by every toolchain, so it is built here from rust-src (-Zbuild-std,
# allowed on a stable compiler through RUSTC_BOOTSTRAP), linked against wasi-sdk's threaded libc (downloaded into tools/ once).
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
sysroot=${WASI_SYSROOT:-$root/tools/wasi-sysroot}
if [ ! -d "$sysroot/lib/wasm32-wasip1-threads" ]; then
    echo "fetching wasi-sdk's sysroot into $sysroot"
    mkdir -p "$sysroot"
    curl -fsSL https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-34/wasi-sysroot-34.0.tar.gz | tar xz --strip-components=1 -C "$sysroot"
fi
export RUSTC_BOOTSTRAP=1
# 4 GiB of memory at most, an 8 MiB main stack (a Linux main thread's)
export CARGO_TARGET_WASM32_WASIP1_THREADS_RUSTFLAGS="-L $sysroot/lib/wasm32-wasip1-threads -C target-feature=+atomics,+bulk-memory,+mutable-globals -C panic=abort -C link-arg=--max-memory=4294967296 -C link-arg=-zstack-size=8388608"
# no debug info in the .wasm (the page's crash window shows the panic's message and place, no backtrace)
CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=true cargo build --release -Zbuild-std=std,panic_abort --target wasm32-wasip1-threads -p osm-render --features window --bin osmium
out=$root/target/web
mkdir -p "$out"
cp web/index.html web/osmium.js web/thread.js web/io.js web/audio.js web/glsl.js web/webgpu.js web/coi.js "$out/"
cp target/wasm32-wasip1-threads/release/osmium.wasm "$out/"
# the build's stamp: the page loads osmium.js?v=<it>, which passes it on to every script and the .wasm (a CDN keeping older copies of some
# of them broke the game: a new .wasm with an old thread.js)
v=$(cat "$out"/osmium.js "$out"/thread.js "$out"/io.js "$out"/audio.js "$out"/glsl.js "$out"/webgpu.js "$out"/osmium.wasm | md5sum | cut -c1-12)
sed -i "s|src=\"osmium.js\"|src=\"osmium.js?v=$v\"|" "$out/index.html"
grep -q "osmium.js?v=$v" "$out/index.html" || { echo "build.sh: couldn't stamp index.html" >&2; exit 1; }
if [ -n "${NO_ASSETS:-}" ]; then rm -rf "$out/assets" "$out/beatmaps" "$out/seasonal"; echo "built $out, without game files"; exit 0; fi
# the game files, made from the osu! install by the native build (OSU_PATH, else the usual places; see osm-assets' local.rs)
assets=$(cargo run -q --release -p osm-assets --example assets)
rm -rf "$out/assets"
mkdir -p "$out/assets"
cp "$assets/osu!gameplay.dll" "$assets/osu!ui.dll" "$assets/en.txt" "$assets/version.txt" "$assets/source.txt" "$out/assets/"
# the start page's images (stable's updater window: its logo and background), read out of the install's osu!.exe by the locdump helper
# (DOTNET, else the repo's tools/dotnet/dotnet, else dotnet; a .NET 10+ SDK), built here into target/web-locdump
install=$(head -n 1 "$assets/source.txt")
dotnet=${DOTNET:-$root/tools/dotnet/dotnet}
[ -x "$dotnet" ] || dotnet=dotnet
if "$dotnet" build tools/locdump -c Release --nologo -v q -f net10.0 -o target/web-locdump >/dev/null &&
    "$dotnet" target/web-locdump/locdump.dll "$install/osu!.exe" target/web-locdump/en.txt target/web-locdump/version.txt "$out/assets"; then
    # the crash window's picture, written next to the table
    cp target/web-locdump/osu_crash.png "$out/assets/" 2>/dev/null || echo "warning: no crash picture; the crash window goes without it" >&2
else echo "warning: couldn't read the updater's images out of $install/osu!.exe; the start page goes without them" >&2; fi
# the first-run beatmaps (stable queues them as osu!direct downloads, which osu!'s servers don't let a page make): this week's, downloaded
# once into target/web-beatmaps; the page puts them into a new player's Songs folder before the game starts
mkdir -p target/web-beatmaps
rm -rf "$out/beatmaps"
mkdir -p "$out/beatmaps"
tab=$(printf '\t')
cargo run -q --release -p osm-render --example featured | while IFS=$tab read -r id name; do
    f=target/web-beatmaps/$id.osz
    if [ ! -s "$f" ]; then
        echo "downloading $name"
        # stable's "ERROR: ..." replies are tiny: a real set is bigger than 100 bytes
        if curl -fsSL -o "$f.part" -A "osmium-web-build (+https://github.com/nmac101/osmium)" "https://mirror.hinamizawa.ai/api/v1/hinai/d/$id" && [ "$(wc -c < "$f.part")" -gt 100 ]; then mv "$f.part" "$f"; else rm -f "$f.part"; echo "warning: couldn't download $name" >&2; fi
    fi
    if [ -s "$f" ]; then ln -f "$f" "$out/beatmaps/$id.osz"; printf '%s\t%s\n' "$id" "$name" >> "$out/beatmaps/list.txt"; fi
done
# the seasonal menu backgrounds (osu!'s list and images don't allow a page to fetch them): the current list, its images downloaded once into
# target/web-seasonal; the page answers the game's list request with the list rewritten to these copies
rm -rf "$out/seasonal"
if list=$(curl -fsSL https://osu.ppy.sh/web/osu-getseasonal.php); then
    mkdir -p target/web-seasonal "$out/seasonal"
    printf '%s' "$list" | python3 -c '
import hashlib, json, os, subprocess, sys
cache, out = sys.argv[1], sys.argv[2]
local = []
for url in json.load(sys.stdin):
    name = hashlib.md5(url.encode()).hexdigest() + ".jpg"
    f = os.path.join(cache, name)
    if not os.path.exists(f) and subprocess.call(["curl", "-fsSL", "-o", f + ".part", url]) == 0: os.rename(f + ".part", f)
    if os.path.exists(f): os.link(f, os.path.join(out, name)); local.append("seasonal/" + name)
    else: print("warning: couldn'"'"'t download " + url, file=sys.stderr)
json.dump(local, open(os.path.join(out, "list.json"), "w"))
print(f"seasonal backgrounds: {len(local)}")
' target/web-seasonal "$out/seasonal"
else
    echo "warning: couldn't get the seasonal backgrounds list" >&2
fi
echo "built $out (serve it: python3 web/serve.py)"
