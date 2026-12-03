#!/bin/sh
# Builds the Android app (Android 5.0+) into target/android/osmium.apk. The app is a NativeActivity (no Java code); the game files from
# your osu! install are packed into it: keep the app to yourself.
#
# Needs the Android SDK with an NDK, build-tools and a platform (ANDROID_HOME, else tools/android-sdk; NDK = ANDROID_NDK_HOME, else the
# newest under the SDK), and Rust's Android targets (rustup target add aarch64-linux-android thumbv7neon-linux-androideabi x86_64-linux-android).
# ABIS="arm64-v8a armeabi-v7a x86_64" (the default) picks the CPUs built for; x86_64 is for the emulator.
set -e
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
sdk=${ANDROID_HOME:-$root/tools/android-sdk}
ndk=${ANDROID_NDK_HOME:-$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -n 1)}
[ -d "$ndk" ] || { echo "build.sh: no NDK (set ANDROID_NDK_HOME, or install one into $sdk/ndk)" >&2; exit 1; }
tools=$(ls -d "$sdk"/build-tools/* | sort -V | tail -n 1)
platform=$(ls -d "$sdk"/platforms/android-* | sort -V | tail -n 1)
min=21
abis=${ABIS:-arm64-v8a armeabi-v7a x86_64}
name=osmium
llvm=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*)/bin
out=target/android
work=$out/$name
rm -rf "$work"
mkdir -p "$work/assets"

for abi in $abis; do
    case $abi in
        arm64-v8a) target=aarch64-linux-android; clang=aarch64-linux-android ;;
        # (with NEON, which the NDK assumes for this ABI and Rust's plain armv7 target leaves off; no measurable speed-up on its own)
        armeabi-v7a) target=thumbv7neon-linux-androideabi; clang=armv7a-linux-androideabi ;;
        x86_64) target=x86_64-linux-android; clang=x86_64-linux-android ;;
        x86) target=i686-linux-android; clang=i686-linux-android ;;
        *) echo "build.sh: unknown ABI $abi" >&2; exit 1 ;;
    esac
    cc="$llvm/$clang$min-clang"
    var=$(echo "$target" | tr a-z- A-Z_)
    # C / C++ parts of dependencies (ring, Oboe) and the link go through the NDK's clang for the minimum API level
    # (no line tables: they are for the desktop crash window's backtrace, which Android doesn't show; function names stay)
    env CARGO_PROFILE_RELEASE_DEBUG=false "CC_$(echo "$target" | tr - _)=$cc" "CXX_$(echo "$target" | tr - _)=$cc++" "AR_$(echo "$target" | tr - _)=$llvm/llvm-ar" "CARGO_TARGET_${var}_LINKER=$cc" \
        cargo build --release -p osm-android --target "$target"
    mkdir -p "$work/lib/$abi"
    cp "target/$target/release/libosmium.so" "$work/lib/$abi/"
done

# the game files, made from the osu! install by the native build (OSU_PATH, else the usual places; see osm-assets' local.rs)
assets=$(cargo run -q --release -p osm-assets --example assets)
cp "$assets/source.txt" "$assets/osu!gameplay.dll" "$assets/osu!ui.dll" "$assets/en.txt" "$assets/version.txt" "$work/assets/"
cp "$assets/osu_crash.png" "$work/assets/" 2>/dev/null || echo "warning: no crash picture; the crash window goes without it" >&2

sed "s/@MIN_SDK@/$min/" android/AndroidManifest.xml > "$work/AndroidManifest.xml"
"$tools/aapt2" link -o "$work/base.apk" --manifest "$work/AndroidManifest.xml" -I "$platform/android.jar" -A "$work/assets" \
    --min-sdk-version "$min" --target-sdk-version "${platform##*android-}"
(cd "$work" && zip -qr base.apk lib)
"$tools/zipalign" -f -p 4 "$work/base.apk" "$work/aligned.apk"
# signed with the debug key (made once by any Android tool; made here if missing)
ks=${ANDROID_KEYSTORE:-$HOME/.android/debug.keystore}
[ -f "$ks" ] || keytool -genkeypair -keystore "$ks" -storepass android -keypass android -alias androiddebugkey -keyalg RSA -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
"$tools/apksigner" sign --ks "$ks" --ks-pass pass:android --out "$out/$name.apk" "$work/aligned.apk"
echo "$out/$name.apk"
