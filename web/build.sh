#!/bin/sh
# Builds osmium for the browser into target/web (serve that folder with web/serve.py, which sends the cross-origin isolation headers
# shared memory needs), with the game files from your osu! install in target/web/assets: keep the page to yourself. The game is built for wasm32-wasip1-threads: WASI gives it files, clocks and threads, which the page's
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
cargo build --release -Zbuild-std=std,panic_abort --target wasm32-wasip1-threads -p osm-render --features window --bin osmium
out=$root/target/web
mkdir -p "$out"
cp web/index.html web/osmium.js web/thread.js web/io.js web/audio.js "$out/"
cp target/wasm32-wasip1-threads/release/osmium.wasm "$out/"
# the game files, made from the osu! install by the native build (OSU_PATH, else the usual places; see osm-assets' local.rs)
assets=$(cargo run -q --release -p osm-assets --example assets)
rm -rf "$out/assets"
mkdir -p "$out/assets"
cp "$assets/osu!gameplay.dll" "$assets/osu!ui.dll" "$assets/en.txt" "$assets/version.txt" "$assets/source.txt" "$out/assets/"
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
echo "built $out (serve it: python3 web/serve.py)"
