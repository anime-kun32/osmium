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
echo "built $out (serve it: python3 web/serve.py)"
