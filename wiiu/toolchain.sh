#!/usr/bin/env bash
# The Rust compiler for the Wii U (target `powerpc-nintendo-cafe`): rust-wiiu's fork, built into $1 (default ~/wiiu/rust) with the
# changes osmium needs, then the RUSTC to build with is printed. Needs git, python3, curl and a C/C++ compiler; ~3 GB, a few minutes
# (LLVM is downloaded prebuilt).
set -euo pipefail
dir=${1:-$HOME/wiiu/rust}
git_=(git -c user.name=osmium -c user.email=osmium@localhost)
[ -d "$dir/.git" ] || git clone --branch powerpc-nintendo-cafe --shallow-since=2026-09-01 https://github.com/rust-wiiu/rust.git "$dir"
cd "$dir"
# panic=unwind needs a PowerPC build of the `unwinding` crate that isn't published: back to panic=abort
git log --oneline -20 | grep -q 'Revert "cafe: enable panic=unwind' || "${git_[@]}" revert --no-edit d92712540
# the backtrace submodule points at an unpublished commit: upstream's from before the fork (no backtraces on the console)
if [ "$(git ls-tree HEAD library/backtrace | awk '{print $3}')" != d902726a1dcdc1e1c66f73d1162181b5423c645b ]; then
    git update-index --cacheinfo 160000,d902726a1dcdc1e1c66f73d1162181b5423c645b,library/backtrace
    "${git_[@]}" commit -q -m "use upstream's backtrace"
fi
# no per-bit condition-register tracking: with it std's path parsing hung under Cemu
spec=compiler/rustc_target/src/spec/targets/powerpc_nintendo_cafe.rs
grep -q -- '-crbits' $spec || sed -i 's/+longcall"/+longcall,-crbits"/' $spec
cat > bootstrap.toml <<'TOML'
change-id = "ignore"
profile = "compiler"
[llvm]
download-ci-llvm = true
[build]
target = ["x86_64-unknown-linux-gnu", "powerpc-nintendo-cafe"]
[rust]
lld = true
# -O2: Cemu's PowerPC recompiler mis-runs some -O3 code
optimize = 2
TOML
./x build library --stage 1 --target x86_64-unknown-linux-gnu,powerpc-nintendo-cafe
echo "RUSTC=$dir/build/host/stage1/bin/rustc"
