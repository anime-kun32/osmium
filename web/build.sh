#!/bin/sh
# Builds osmium for the browser into target/web (serve that folder with web/serve.py, which sends the cross-origin isolation headers
# shared memory needs). The game is built for wasm32-wasip1-threads: WASI gives it files, clocks and threads, which the page's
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
# the locdump helper on .NET's browser runtime (makes the assets folder from the player's osu!.exe); needs a .NET 10 SDK with the
# wasm-tools workload (`dotnet workload install wasm-tools`): DOTNET, else the repo's tools/dotnet/dotnet, else dotnet
dotnet=${DOTNET:-$root/tools/dotnet/dotnet}
[ -x "$dotnet" ] || dotnet=dotnet
rm -rf "$out/locdump"
if "$dotnet" publish web/locdump -c Release --nologo -v q -o target/web-locdump >/dev/null; then
    mkdir -p "$out/locdump/_framework"
    find target/web-locdump/wwwroot/_framework -maxdepth 1 -type f ! -name '*.br' ! -name '*.gz' -exec cp {} "$out/locdump/_framework/" \;
else
    echo "warning: couldn't build web/locdump (needs .NET's wasm-tools workload); this page can only use an assets folder it already has" >&2
fi
echo "built $out (serve it: python3 web/serve.py)"
