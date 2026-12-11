// Copyright The pipewire-rs Contributors.
// SPDX-License-Identifier: MIT

#[allow(non_upper_case_globals)]
#[allow(non_camel_case_types)]
#[allow(non_snake_case)]
#[allow(unpredictable_function_pointer_comparisons)]
#[allow(unnecessary_transmutes)]
#[allow(clippy::all)]
mod bindings {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}
pub use bindings::*;

/// osmium: libpipewire-0.3 opened at run time (see OSMIUM.md).
mod dl {
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::sync::atomic::{AtomicPtr, Ordering};
    use std::sync::OnceLock;

    extern "C" {
        fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    pub(crate) fn lib() -> *mut c_void {
        static LIB: OnceLock<usize> = OnceLock::new();
        // RTLD_NOW
        *LIB.get_or_init(|| unsafe { dlopen(c"libpipewire-0.3.so.0".as_ptr(), 2) as usize }) as *mut c_void
    }

    pub(crate) fn find(name: &CStr) -> *mut c_void {
        let lib = lib();
        if lib.is_null() { std::ptr::null_mut() } else { unsafe { dlsym(lib, name.as_ptr()) } }
    }

    /// One function's address, looked up at its first call.
    pub(crate) struct Sym(AtomicPtr<c_void>);
    impl Sym {
        pub(crate) const fn new() -> Self { Sym(AtomicPtr::new(std::ptr::null_mut())) }
        pub(crate) fn get(&self, name: &CStr) -> *mut c_void {
            let mut p = self.0.load(Ordering::Relaxed);
            if p.is_null() {
                p = find(name);
                // only reached when `available` wasn't asked first (or a function past its list is newer than the system's library)
                assert!(!p.is_null(), "libpipewire-0.3.so.0 is missing or has no {}", name.to_string_lossy());
                self.0.store(p, Ordering::Relaxed);
            }
            p
        }
    }
}

/// osmium: whether the system's libpipewire-0.3 can be used: it loads and has every function `pipewire` + cpal's PipeWire host call
/// (the newest, `pw_stream_get_time_n`, is from 0.3.50). Update the list with the binary's `nm -D --undefined-only` when they change.
pub fn available() -> bool {
    const USED: &[&std::ffi::CStr] = &[c"pw_context_connect", c"pw_context_destroy", c"pw_context_new", c"pw_core_disconnect", c"pw_deinit",
        c"pw_init", c"pw_main_loop_destroy", c"pw_main_loop_get_loop", c"pw_main_loop_new", c"pw_main_loop_quit", c"pw_main_loop_run",
        c"pw_properties_free", c"pw_properties_new", c"pw_properties_set", c"pw_proxy_destroy", c"pw_proxy_get_type", c"pw_stream_add_listener",
        c"pw_stream_connect", c"pw_stream_dequeue_buffer", c"pw_stream_destroy", c"pw_stream_disconnect", c"pw_stream_get_time_n",
        c"pw_stream_new", c"pw_stream_queue_buffer", c"pw_stream_set_active"];
    USED.iter().all(|n| !dl::find(n).is_null())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init() {
        unsafe {
            pw_init(std::ptr::null_mut(), std::ptr::null_mut());
            pw_deinit();
        }
    }
}
