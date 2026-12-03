// Oboe is C++: the NDK's C++ runtime goes into the app's library (statically, so no libc++_shared.so has to ship with it)
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-lib=c++_static");
        println!("cargo:rustc-link-lib=c++abi");
    }
}
