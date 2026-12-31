//! The browser build's platform parts (`target_os = "wasi"`, run by `web/osmium.js`): WebGL (`gl`), the window (`window`), http
//! through the page's `fetch`, opening links and downloads.
pub mod gl;

mod sys {
    #[link(wasm_import_module = "osm")]
    extern "C" {
        /// GET `url`; 0 = failed, else a response whose [status, length (−1 unknown)] are in `head`
        pub fn http_open(url: *const u8, len: usize, head: *mut f64) -> u32;
        /// Up to `cap` body bytes into `buf`: how many (0 = the end), −1 on an error
        pub fn http_read(id: u32, buf: *mut u8, cap: usize) -> isize;
        pub fn http_close(id: u32);
        pub fn open_url(url: *const u8, len: usize);
        /// The browser downloads `data` as the file `name`
        pub fn download(name: *const u8, name_len: usize, data: *const u8, len: usize);
    }
}

/// An http(s) GET's response, its body read as it arrives (the page's `fetch`: cross-origin servers must allow it).
pub struct Response {
    id: u32,
    pub status: u16,
    /// Content-Length
    pub len: Option<u64>,
}

pub fn get(url: &str) -> Option<Response> {
    let mut head = [0f64; 2];
    let id = unsafe { sys::http_open(url.as_ptr(), url.len(), head.as_mut_ptr()) };
    (id != 0).then(|| Response {
        id,
        status: head[0] as u16,
        len: (head[1] >= 0.0).then_some(head[1] as u64),
    })
}

/// A successful GET's whole body, at most `limit` bytes (like ureq's `read_to_vec` with a limit).
pub fn get_body(url: &str, limit: usize) -> Option<Vec<u8>> {
    let mut r = get(url).filter(|r| (200..300).contains(&r.status))?;
    let mut out = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(&mut r, limit as u64 + 1), &mut out)
        .ok()?;
    (out.len() <= limit).then_some(out)
}

impl std::io::Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = unsafe { sys::http_read(self.id, buf.as_mut_ptr(), buf.len()) };
        usize::try_from(n).map_err(|_| std::io::Error::other("http read failed"))
    }
}

impl Drop for Response {
    fn drop(&mut self) {
        unsafe { sys::http_close(self.id) }
    }
}

/// Opens `url` in a new tab.
pub fn open_url(url: &str) {
    unsafe { sys::open_url(url.as_ptr(), url.len()) }
}

/// Hands `data` to the browser as a download named `name`.
pub fn download(name: &str, data: &[u8]) {
    unsafe { sys::download(name.as_ptr(), name.len(), data.as_ptr(), data.len()) }
}
