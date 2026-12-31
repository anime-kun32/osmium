//! The Wii U build's platform parts (`target_os = "cafe"`): GX2 graphics behind glow's API (`gl`), the screens and controllers behind
//! the window's API (`window`), the shader translation CafeGLSL needs (`glsl`), and the system services the libraries expect.
pub mod gl;
pub mod glsl;
pub mod keyboard;

/// getrandom's backend on the console (`getrandom_backend = "custom"`, set in `.cargo/config.toml`): the system's NSS random source,
/// which std uses too.
#[no_mangle]
unsafe extern "Rust" fn __getrandom_v03_custom(
    dest: *mut u8,
    len: usize,
) -> Result<(), getrandom::Error> {
    use cafe_sys::nlibnss;
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        nlibnss::init();
    });
    let buf = std::slice::from_raw_parts_mut(dest, len);
    for chunk in buf.chunks_mut(i32::MAX as usize) {
        if nlibnss::fill_random(chunk.as_mut_ptr().cast(), chunk.len() as i32) != nlibnss::Error::OK
        {
            return Err(getrandom::Error::UNEXPECTED);
        }
    }
    Ok(())
}

/// rustls's crypto for https (pure Rust: the usual providers need C that doesn't build for the console). Before the first request.
pub fn init_tls() {
    let _ = rustls::crypto::CryptoProvider::install_default(rustls_rustcrypto::provider());
}

/// ProcUI (the HOME menu, foreground changes, closing) and the Wii Remotes' library: once per program, before the first window.
pub fn init_system() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        MAIN_THREAD.store(
            cafe_sys::coreinit::thread::get_current() as usize,
            std::sync::atomic::Ordering::Relaxed,
        );
        cafe_sys::proc_ui::init(Some(saves_done));
        cafe_sys::padscore::kpad::init();
    });
}
unsafe extern "C" fn saves_done() {
    cafe_sys::coreinit::foreground::ready_to_release()
}

static EXITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// ProcUI said the app is closing (HOME → Close, or after `exit` asked for the menu).
pub fn exiting() -> bool {
    EXITING.load(std::sync::atomic::Ordering::Relaxed)
}
pub(crate) fn set_exiting() {
    EXITING.store(true, std::sync::atomic::Ordering::Relaxed)
}

/// The thread that set up ProcUI (and GX2): the main thread.
static MAIN_THREAD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// An exit code another thread asked the main thread to exit with (`NO_EXIT`: none).
static EXIT_CODE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(NO_EXIT);
const NO_EXIT: i32 = i32::MIN;
/// The exit code another thread asked for (`exit` off the main thread), for the main thread's loop.
pub fn exit_requested() -> Option<i32> {
    Some(EXIT_CODE.load(std::sync::atomic::Ordering::Relaxed)).filter(|&c| c != NO_EXIT)
}

/// Keep this thread on one of the console's three cores (0-2): Cafe OS doesn't move threads between cores to spread the load.
pub fn pin_to_core(core: u32) {
    use cafe_sys::coreinit::thread;
    unsafe {
        thread::set_affinity(thread::get_current(), thread::ThreadAttributes(1 << core));
    }
}

/// End the game the console's way (std's `process::exit` aborts there): back to the Wii U Menu, ProcUI wound down, then the process
/// exits with `code`. Off the main thread it asks the main thread (ProcUI is its) and waits.
pub fn exit(code: i32) -> ! {
    use cafe_sys::proc_ui::{self, Status};
    init_system();
    let main = MAIN_THREAD.load(std::sync::atomic::Ordering::Relaxed);
    if main != 0 && main != unsafe { cafe_sys::coreinit::thread::get_current() } as usize {
        EXIT_CODE.store(code, std::sync::atomic::Ordering::Relaxed);
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1))
        }
    }
    unsafe {
        if !exiting() {
            cafe_sys::sysapp::launch_menu();
        }
        while !exiting() {
            match proc_ui::process_messages(1) {
                Status::RELEASE_FOREGROUND => {
                    gl::release_foreground();
                    proc_ui::draw_done_release()
                }
                Status::EXITING => set_exiting(),
                _ => {}
            }
        }
        proc_ui::shutdown();
        cafe_sys::coreinit::exit::exit(code)
    }
}

/// Run `f` on this thread with a stack of `size` bytes (the main thread's is small; the game's screens nest deeply). The thread stays the
/// same, so GX2 and ProcUI, which belong to the main thread's core, keep working.
pub fn with_stack(size: usize, f: fn()) {
    unsafe extern "C" fn entry(f: u32, _: u32, _: u32, _: u32) -> std::ffi::c_int {
        let f: fn() = std::mem::transmute(f as usize);
        f();
        0
    }
    let stack: &'static mut [u64] = Box::leak(vec![0u64; size / 8].into_boxed_slice());
    // the top, less a frame for the entry's caller
    let top = unsafe { stack.as_mut_ptr().add(stack.len() - 4) };
    unsafe {
        cafe_sys::coreinit::fiber::switch_ex(f as usize as u32, 0, 0, 0, Some(entry), top.cast())
    };
}
