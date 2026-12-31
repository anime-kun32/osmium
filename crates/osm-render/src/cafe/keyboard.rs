//! The system's software keyboard for the game's text boxes (on the Wii U, what the browser build's touch keyboard is): a press on a text
//! box opens it with the box's text (masked for a password), OK puts the result into the box, Cancel leaves it as it was. While it is up
//! the controllers belong to it. Made the first time it is needed (it takes ~22 MB) and kept.
use cafe_sys::{
    coreinit::{fs, mcp, user_config},
    padscore::kpad,
    swkbd, vpad,
};

pub struct Keyboard {
    /// its work memory and file system client, alive as long as it is
    _work: Box<[u32]>,
    _client: Box<fs::Client>,
    language: swkbd::LanguageType,
    /// the initial text handed to the form (UTF-16, nul-terminated), kept while it is up
    initial: Vec<u16>,
}

/// What the keyboard did this frame.
pub enum Outcome {
    Nothing,
    Done(String),
    Cancelled,
}

impl Keyboard {
    /// None: the keyboard couldn't be made (its file system client).
    pub fn new() -> Option<Self> {
        unsafe {
            fs::init();
            let mut client: Box<fs::Client> = Box::new(std::mem::zeroed());
            if fs::add_client(&mut *client, fs::ErrorFlag::ALL) != fs::Status::SUCCESS {
                return None;
            }
            let size = swkbd::get_work_memory_size(swkbd::LoadOffFlags(0)) as usize;
            let mut work = vec![0u32; size / 4].into_boxed_slice();
            swkbd::set_version(3);
            swkbd::create(
                work.as_mut_ptr().cast(),
                region(),
                swkbd::LoadOffFlags(0),
                &mut *client,
            );
            Some(Self {
                _work: work,
                _client: client,
                language: language(),
                initial: vec![],
            })
        }
    }

    /// Up (or fading in / out): the controllers are its.
    pub fn is_open(&self) -> bool {
        (unsafe { swkbd::get_state_input_form() }) != swkbd::State::HIDDEN
    }

    /// Bring up the input form with `text`.
    pub fn open(&mut self, text: &str, password: bool) {
        self.initial = text.encode_utf16().chain([0]).collect();
        let mut arg = swkbd::AppearArg::default();
        arg.keyboard.config.language = self.language;
        arg.input_form.initial_text = self.initial.as_ptr();
        if password {
            arg.input_form.password_mode = swkbd::PasswordMode::Hide
        }
        unsafe { swkbd::appear_input_form(&arg) };
    }

    /// One frame of it, with this frame's controller states (the same samples the game would have read).
    pub fn update(
        &mut self,
        pad: Option<&vpad::Status>,
        remotes: &[Option<kpad::Status>; 4],
    ) -> Outcome {
        let mut info = swkbd::ControllerInfo::default();
        if let Some(p) = pad {
            info.vpad = p
        }
        for (slot, r) in info.kpad.iter_mut().zip(remotes) {
            if let Some(r) = r {
                *slot = r
            }
        }
        unsafe {
            swkbd::calc(&info);
            if swkbd::is_need_calc_sub_thread_font() {
                swkbd::calc_sub_thread_font()
            }
            if swkbd::is_need_calc_sub_thread_predict() {
                swkbd::calc_sub_thread_predict()
            }
            if swkbd::is_decide_ok_button(std::ptr::null_mut()) {
                let s = utf16(swkbd::get_input_form_string());
                swkbd::disappear_input_form();
                return Outcome::Done(s);
            }
            if swkbd::is_decide_cancel_button(std::ptr::null_mut()) {
                swkbd::disappear_input_form();
                return Outcome::Cancelled;
            }
        }
        Outcome::Nothing
    }

    /// Draw it over the frame in the bound colour buffer: the TV's or the GamePad's.
    pub fn draw(&self, tv: bool) {
        unsafe {
            if tv {
                swkbd::draw_tv()
            } else {
                swkbd::draw_drc()
            }
        }
    }
}

/// A nul-terminated UTF-16 string.
unsafe fn utf16(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let n = (0..).take_while(|&i| *p.add(i) != 0).count();
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// The console's region, for the keyboard's layouts (USA when it can't be read). MCP wants its buffers 64-byte aligned.
fn region() -> swkbd::RegionType {
    #[repr(C, align(64))]
    struct Aligned(mcp::SysProdSettings);
    unsafe {
        let mut s: Aligned = std::mem::zeroed();
        let h = mcp::open();
        let ok = mcp::get_sys_prod_settings(h, &mut s.0) == mcp::Error::SUCCESS;
        mcp::close(h);
        let area = s.0.product_area;
        use swkbd::RegionType as R;
        if !ok {
            return R::Usa;
        }
        [
            (mcp::Region::JAPAN, R::Japan),
            (mcp::Region::EUROPE, R::Europe),
            (mcp::Region::CHINA, R::China),
            (mcp::Region::KOREA, R::Korea),
            (mcp::Region::TAIWAN, R::Taiwan),
        ]
        .into_iter()
        .find(|(r, _)| area.0 & r.0 != 0)
        .map_or(R::Usa, |(_, k)| k)
    }
}

/// The console's language (`cafe.language`, numbered as the keyboard's), English when it can't be read.
fn language() -> swkbd::LanguageType {
    #[repr(C, align(64))]
    struct Aligned<T>(T);
    use swkbd::LanguageType as L;
    const ALL: [L; 12] = [
        L::Japanese,
        L::English,
        L::French,
        L::German,
        L::Italian,
        L::Spanish,
        L::SimplifiedChinese,
        L::Korean,
        L::Dutch,
        L::Portuguese,
        L::Russian,
        L::TraditionalChinese,
    ];
    unsafe {
        let mut value = Aligned(0u32);
        let mut cfg: Aligned<user_config::SysConfig> = std::mem::zeroed();
        for (d, s) in cfg.0.name.iter_mut().zip(b"cafe.language") {
            *d = *s as _
        }
        cfg.0.access = 0x777;
        cfg.0.data_type = user_config::DataType::UNSIGNED_INT;
        cfg.0.data_size = 4;
        cfg.0.data = (&raw mut value.0).cast();
        let h = user_config::open();
        if h.0 < 0 {
            return L::English;
        }
        let ok = user_config::read_sys_config(h, 1, &mut cfg.0) == user_config::Error::SUCCESS;
        user_config::close(h);
        if ok {
            ALL.get(value.0 as usize).copied().unwrap_or(L::English)
        } else {
            L::English
        }
    }
}
