#!/usr/bin/env bash
# The Wii U build: target/wiiu/osmium.rpx and osmium.wuhb. Needs RUSTC = the compiler `toolchain.sh` makes, and cargo-wiiu
# (`cargo install cargo-wiiu`).
#
# On the SD card (Aroma):
#   wiiu/apps/osmium.wuhb                the game
#   wiiu/apps/osmium/assets/             the `assets` folder a desktop osmium made beside itself from your osu!(stable) install
#   wiiu/apps/osmium/                    the game's data, as in an osu! folder: Songs, Skins, osu!.cfg, ...
#   wiiu/libs/glslcompiler.rpl           CafeGLSL 0.2.0 (github.com/Exzap/CafeGLSL/releases), which compiles the shaders on the console
# In Cemu: the .rpx; glslcompiler.rpl goes in Cemu's `cafeLibs` folder, the rest on its emulated SD card (`sdcard`).
set -euo pipefail
cd "$(dirname "$0")/.."
: "${RUSTC:?set RUSTC to the compiler toolchain.sh printed}"
export RUSTC
target=$(realpath -m "${CARGO_TARGET_DIR:-target}")
# CEMU=1: the -O2 build Cemu runs right, as osmium-cemu.rpx (the console's is -O3)
profile=wiiu name=osmium
if [ -n "${CEMU:-}" ]; then profile=wiiu-cemu name=osmium-cemu; fi
cargo build --profile "$profile" --target powerpc-nintendo-cafe -p osm-render --features window --bin osmium
mkdir -p "$target/wiiu"
cargo-wiiu wiiu rpx "$target/powerpc-nintendo-cafe/$profile/osmium.elf" "$target/wiiu/$name.rpx"
# (from outside the workspace: cargo-wiiu reads the current directory's package, and a workspace root has none)
(cd "$(mktemp -d)" && cargo-wiiu wiiu wuhb "$target/wiiu/$name.rpx" "$target/wiiu/$name.wuhb" --name "osmium!")
ls -la "$target/wiiu"
