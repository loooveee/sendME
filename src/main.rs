#![cfg_attr(not(test), windows_subsystem = "windows")]

//! sendME — type a saved message into a chosen window (native Win32 GUI, dark theme).
//!
//! Pick or write a message, choose a target window (or the active one), hit Send. One message per
//! click — no auto-repeat loop, no line-by-line flooding, no human-cadence faking, no hidden
//! background injection (the target is brought to the foreground and typed into visibly).

mod typing;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[cfg(windows)]
use std::ffi::c_void;
#[cfg(windows)]
use windows::core::*;
#[cfg(windows)]
use windows::Win32::Foundation::*;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
#[cfg(windows)]
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, EM_SETMARGINS, MEASUREITEMSTRUCT, ODS_DISABLED, ODS_SELECTED, ODT_BUTTON,
    ODT_COMBOBOX, ODT_STATIC,
};
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::*;

fn default_true() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone)]
struct Message {
    name: String,
    content: String,
    #[serde(default = "default_true")]
    in_pool: bool,
}

/// The folder the exe lives in — all data is stored here so the app is fully portable.
fn base_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn data_file() -> PathBuf {
    base_dir().join("sendME_messages.json")
}

fn settings_file() -> PathBuf {
    base_dir().join("sendME_settings.json")
}

fn log_file() -> PathBuf {
    base_dir().join("sendME.log")
}

fn load_messages() -> Vec<Message> {
    std::fs::read_to_string(data_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_messages(messages: &[Message]) {
    if let Ok(json) = serde_json::to_string_pretty(messages) {
        let _ = std::fs::write(data_file(), json);
    }
}

#[derive(Serialize, Deserialize)]
struct Settings {
    char_delay: u32,
    countdown: u32,
    list_mode: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { char_delay: 8, countdown: 3, list_mode: false }
    }
}

fn load_settings() -> Settings {
    std::fs::read_to_string(settings_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn store_settings(s: &Settings) {
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(settings_file(), json);
    }
}

/// Local timestamp "YYYY-MM-DD HH:MM:SS" for log lines.
#[cfg(windows)]
fn timestamp() -> String {
    unsafe {
        let st = windows::Win32::System::SystemInformation::GetLocalTime();
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
        )
    }
}
#[cfg(not(windows))]
fn timestamp() -> String {
    String::new()
}

/// Append one line to the log file beside the exe (best-effort; failures are ignored).
fn log_line(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log_file()) {
        let _ = writeln!(f, "[{}] {}", timestamp(), line);
    }
}

/// A single-line, length-capped preview of a message for the log.
fn preview(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 50 {
        format!("{}…", one.chars().take(50).collect::<String>())
    } else {
        one
    }
}

/// The messages eligible for a random send: ticked into the pool and not blank.
fn pool_of(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|m| m.in_pool && !m.content.trim().is_empty())
        .map(|m| m.content.clone())
        .collect()
}

/// Split a multi-line box into one message per non-blank line (trimmed).
fn list_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// A uniform index in `0..n`, seeded from the clock (enough to pick a message, not crypto).
fn random_index(n: usize) -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut x = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
        | 1;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    (x % n as u64) as usize
}

// ---- Win32 GUI --------------------------------------------------------------------------------

#[cfg(windows)]
mod ids {
    pub const LIST: i32 = 1001;
    pub const NAME: i32 = 1002;
    pub const CONTENT: i32 = 1003;
    pub const POOL: i32 = 1004;
    pub const DELAY: i32 = 1005;
    pub const COUNTDOWN: i32 = 1006;
    pub const TARGET: i32 = 1007;
    pub const NEW: i32 = 1010;
    pub const DELETE: i32 = 1011;
    pub const SAVE: i32 = 1012;
    pub const SEND: i32 = 1013;
    pub const SENDRND: i32 = 1014;
    pub const STOP: i32 = 1015;
    pub const REFRESH: i32 = 1016;
    pub const HEADER: i32 = 1020;
}

#[cfg(windows)]
const TIMER_TICK: usize = 1;
#[cfg(windows)]
const SS_OWNERDRAW_BITS: u32 = 0x0000_000D;
#[cfg(windows)]
const SS_CENTERIMAGE_BITS: u32 = 0x0000_0200;
#[cfg(windows)]
const EC_LEFTMARGIN: u32 = 0x0001;
#[cfg(windows)]
const EC_RIGHTMARGIN: u32 = 0x0002;
#[cfg(windows)]
const HDR: i32 = 72;
#[cfg(windows)]
const INIT_W: i32 = 860;
#[cfg(windows)]
const INIT_H: i32 = 580;

#[cfg(windows)]
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

// Dark palette.
#[cfg(windows)]
const BG: COLORREF = rgb(0x12, 0x14, 0x1A);
#[cfg(windows)]
const FIELD: COLORREF = rgb(0x1C, 0x1F, 0x27);
#[cfg(windows)]
const TEXT: COLORREF = rgb(0xE8, 0xEA, 0xEE);
#[cfg(windows)]
const MUTED: COLORREF = rgb(0x8B, 0x90, 0xA0);
#[cfg(windows)]
const ACCENT: COLORREF = rgb(0x7C, 0x5C, 0xFF);
#[cfg(windows)]
const ACCENT_PRESS: COLORREF = rgb(0x6A, 0x4C, 0xE6);
#[cfg(windows)]
const ACCENT_DIM: COLORREF = rgb(0x3E, 0x37, 0x65);
#[cfg(windows)]
const BTN: COLORREF = rgb(0x26, 0x2A, 0x36);
#[cfg(windows)]
const BTN_PRESS: COLORREF = rgb(0x31, 0x36, 0x45);
#[cfg(windows)]
const BTN_DIM: COLORREF = rgb(0x1C, 0x1F, 0x27);

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn set_text(h: HWND, s: &str) {
    let w = wide(s);
    unsafe {
        let _ = SetWindowTextW(h, PCWSTR(w.as_ptr()));
    }
}

#[cfg(windows)]
fn get_text(h: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(h);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

#[cfg(windows)]
fn read_num(h: HWND, default: u32, max: u32) -> u32 {
    match get_text(h).trim().parse::<u32>() {
        Ok(n) => n.min(max),
        Err(_) => default,
    }
}

#[cfg(windows)]
fn set_font(h: HWND, font: HFONT) {
    unsafe {
        SendMessageW(h, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    }
}

#[cfg(windows)]
unsafe fn mv(h: HWND, x: i32, y: i32, w: i32, ht: i32) {
    let _ = MoveWindow(h, x, y, w, ht, BOOL(1));
}

#[cfg(windows)]
unsafe fn fill(hdc: HDC, l: i32, t: i32, r: i32, b: i32, color: COLORREF) {
    let rc = RECT { left: l, top: t, right: r, bottom: b };
    let brush = CreateSolidBrush(color);
    FillRect(hdc, &rc, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));
}

#[cfg(windows)]
unsafe fn round_fill(hdc: HDC, l: i32, t: i32, r: i32, b: i32, rad: i32, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    let ob = SelectObject(hdc, HGDIOBJ(brush.0));
    let op = SelectObject(hdc, GetStockObject(NULL_PEN));
    let _ = RoundRect(hdc, l, t, r, b, rad, rad);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    let _ = DeleteObject(HGDIOBJ(brush.0));
}

#[cfg(windows)]
unsafe fn poly(hdc: HDC, pts: &[POINT], color: COLORREF) {
    let brush = CreateSolidBrush(color);
    let ob = SelectObject(hdc, HGDIOBJ(brush.0));
    let op = SelectObject(hdc, GetStockObject(NULL_PEN));
    let _ = Polygon(hdc, pts);
    SelectObject(hdc, op);
    SelectObject(hdc, ob);
    let _ = DeleteObject(HGDIOBJ(brush.0));
}

#[cfg(windows)]
fn combo_text(h: HWND, index: usize) -> String {
    unsafe {
        let len = SendMessageW(h, CB_GETLBTEXTLEN, WPARAM(index), LPARAM(0)).0;
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        SendMessageW(h, CB_GETLBTEXT, WPARAM(index), LPARAM(buf.as_mut_ptr() as isize));
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

#[cfg(windows)]
fn process_exe(hwnd: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return String::new();
        }
        let handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(_) => return String::new(),
        };
        let mut buf = [0u16; 260];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size)
            .is_ok();
        let _ = CloseHandle(handle);
        if ok {
            String::from_utf16_lossy(&buf[..size as usize])
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        }
    }
}

#[cfg(windows)]
extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        let list = &mut *(lparam.0 as *mut Vec<(HWND, String)>);
        if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 == 0 {
                let title = get_text(hwnd);
                let exe = process_exe(hwnd);
                if !exe.eq_ignore_ascii_case("sendME.exe") {
                    let label = if exe.is_empty() {
                        title
                    } else {
                        format!("{exe}  —  {title}")
                    };
                    list.push((hwnd, label));
                }
            }
        }
        BOOL(1)
    }
}

#[cfg(windows)]
struct App {
    messages: Vec<Message>,
    selected: Option<usize>,
    targets: Vec<HWND>,
    stop: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    was_busy: bool,
    countdown_end: Option<Instant>,
    pending_text: Option<String>,
    line_cursor: usize,
    h_header: HWND,
    h_lbl_msgs: HWND,
    h_list: HWND,
    h_new: HWND,
    h_delete: HWND,
    h_lbl_name: HWND,
    h_name: HWND,
    h_lbl_msg: HWND,
    h_content: HWND,
    h_pool: HWND,
    h_listmode: HWND,
    h_lbl_delay: HWND,
    h_delay: HWND,
    h_lbl_cd: HWND,
    h_countdown: HWND,
    h_lbl_target: HWND,
    h_target: HWND,
    h_refresh: HWND,
    h_send: HWND,
    h_sendrnd: HWND,
    h_stop: HWND,
    h_save: HWND,
    h_status: HWND,
    font: HFONT,
    font_small: HFONT,
    font_header: HFONT,
    bg_brush: HBRUSH,
    field_brush: HBRUSH,
}

#[cfg(windows)]
impl App {
    unsafe fn new(parent: HWND) -> Box<App> {
        let inst: HINSTANCE = GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or(HINSTANCE(std::ptr::null_mut()));
        let font = make_font(10, FW_NORMAL.0 as i32);
        let font_small = make_font(9, FW_NORMAL.0 as i32);
        let font_header = make_font(17, FW_SEMIBOLD.0 as i32);
        let bg_brush = CreateSolidBrush(BG);
        let field_brush = CreateSolidBrush(FIELD);

        let child = WS_CHILD | WS_VISIBLE;
        let stc = child | WINDOW_STYLE(SS_CENTERIMAGE_BITS);
        let btn = child | WINDOW_STYLE(BS_OWNERDRAW as u32);

        let h_header = ctl(w!("STATIC"), "", child | WINDOW_STYLE(SS_OWNERDRAW_BITS), 0, 0, 10, 10, parent, ids::HEADER, inst);

        let h_lbl_msgs = ctl(w!("STATIC"), "STORE MSG", stc, 0, 0, 10, 10, parent, 0, inst);
        let h_list = ctl(
            w!("LISTBOX"),
            "",
            child | WS_VSCROLL | WINDOW_STYLE(LBS_NOTIFY as u32 | LBS_HASSTRINGS as u32),
            0, 0, 10, 10, parent, ids::LIST, inst,
        );
        let h_new = ctl(w!("BUTTON"), "New", btn, 0, 0, 10, 10, parent, ids::NEW, inst);
        let h_delete = ctl(w!("BUTTON"), "Delete", btn, 0, 0, 10, 10, parent, ids::DELETE, inst);

        let h_lbl_name = ctl(w!("STATIC"), "NAME", stc, 0, 0, 10, 10, parent, 0, inst);
        let h_name = ctl(w!("EDIT"), "", child | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 0, 0, 10, 10, parent, ids::NAME, inst);
        let h_lbl_msg = ctl(
            w!("STATIC"),
            "MESSAGE    optional:  {ENTER}=Enter   {TAB}=Tab   {DELAY 500}=wait",
            stc, 0, 0, 10, 10, parent, 0, inst,
        );
        let h_content = ctl(
            w!("EDIT"),
            "",
            child | WS_VSCROLL | WINDOW_STYLE(ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32),
            0, 0, 10, 10, parent, ids::CONTENT, inst,
        );
        let h_pool = ctl(
            w!("BUTTON"),
            "Include in random pool",
            child | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            0, 0, 10, 10, parent, ids::POOL, inst,
        );
        let h_listmode = ctl(
            w!("BUTTON"),
            "One message per line  (Send = next line, Send random = a random line)",
            child | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            0, 0, 10, 10, parent, 0, inst,
        );

        let h_lbl_delay = ctl(w!("STATIC"), "Char delay (ms)", stc, 0, 0, 10, 10, parent, 0, inst);
        let h_delay = ctl(w!("EDIT"), "8", child | WINDOW_STYLE(ES_NUMBER as u32), 0, 0, 10, 10, parent, ids::DELAY, inst);
        let h_lbl_cd = ctl(w!("STATIC"), "Countdown (s)", stc, 0, 0, 10, 10, parent, 0, inst);
        let h_countdown = ctl(w!("EDIT"), "3", child | WINDOW_STYLE(ES_NUMBER as u32), 0, 0, 10, 10, parent, ids::COUNTDOWN, inst);

        let h_lbl_target = ctl(w!("STATIC"), "Target", stc, 0, 0, 10, 10, parent, 0, inst);
        let h_target = ctl(
            w!("COMBOBOX"),
            "",
            child | WS_VSCROLL
                | WINDOW_STYLE(CBS_DROPDOWNLIST as u32 | CBS_OWNERDRAWFIXED as u32 | CBS_HASSTRINGS as u32),
            0, 0, 10, 240, parent, ids::TARGET, inst,
        );
        let h_refresh = ctl(w!("BUTTON"), "Refresh", btn, 0, 0, 10, 10, parent, ids::REFRESH, inst);

        let h_send = ctl(w!("BUTTON"), "Send", btn, 0, 0, 10, 10, parent, ids::SEND, inst);
        let h_sendrnd = ctl(w!("BUTTON"), "Send random", btn, 0, 0, 10, 10, parent, ids::SENDRND, inst);
        let h_stop = ctl(w!("BUTTON"), "Stop", btn, 0, 0, 10, 10, parent, ids::STOP, inst);
        let h_save = ctl(w!("BUTTON"), "Save", btn, 0, 0, 10, 10, parent, ids::SAVE, inst);

        let h_status = ctl(w!("STATIC"), "Ready.", stc, 0, 0, 10, 10, parent, 0, inst);

        for h in [
            h_lbl_msgs, h_list, h_new, h_delete, h_lbl_name, h_name, h_lbl_msg, h_content, h_pool,
            h_listmode, h_lbl_delay, h_delay, h_lbl_cd, h_countdown, h_lbl_target, h_target,
            h_refresh, h_send, h_sendrnd, h_stop, h_save,
        ] {
            set_font(h, font);
        }
        set_font(h_status, font_small);
        set_font(h_lbl_msg, font_small);
        for h in [h_name, h_content, h_delay, h_countdown] {
            SendMessageW(h, EM_SETMARGINS, WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize), LPARAM((8 | (8 << 16)) as isize));
        }
        let settings = load_settings();
        set_text(h_delay, &settings.char_delay.to_string());
        set_text(h_countdown, &settings.countdown.to_string());
        SendMessageW(h_listmode, BM_SETCHECK, WPARAM(if settings.list_mode { 1 } else { 0 }), LPARAM(0));

        let mut app = Box::new(App {
            messages: load_messages(),
            selected: None,
            targets: Vec::new(),
            stop: Arc::new(AtomicBool::new(false)),
            busy: Arc::new(AtomicBool::new(false)),
            was_busy: false,
            countdown_end: None,
            pending_text: None,
            line_cursor: 0,
            h_header, h_lbl_msgs, h_list, h_new, h_delete, h_lbl_name, h_name, h_lbl_msg, h_content,
            h_pool, h_listmode, h_lbl_delay, h_delay, h_lbl_cd, h_countdown, h_lbl_target, h_target,
            h_refresh, h_send, h_sendrnd, h_stop, h_save, h_status,
            font, font_small, font_header, bg_brush, field_brush,
        });
        app.reload_list();
        app.populate_targets();
        app.update_enabled();
        if app.messages.is_empty() {
            set_text(app.h_status, "No messages yet — type a Name and Message, then Save.");
        }
        app
    }

    fn layout(&self, w: i32, h: i32) {
        let m = 16;
        let lw = 240;
        let rx = m + lw + 16;
        let rw = (w - rx - m).max(220);
        unsafe {
            mv(self.h_header, 0, 0, w, HDR);
            // Left column.
            mv(self.h_lbl_msgs, m, HDR + 16, 200, 16);
            let list_top = HDR + 36;
            mv(self.h_list, m, list_top, lw, (h - 76 - list_top).max(60));
            let bw = (lw - 8) / 2;
            mv(self.h_new, m, h - 66, bw, 32);
            mv(self.h_delete, m + bw + 8, h - 66, bw, 32);
            // Status strip pinned to the very bottom; the button rows sit above it.
            mv(self.h_status, m, h - 24, w - 2 * m, 20);
            let btn_y = h - 68;
            mv(self.h_send, rx, btn_y, 104, 34);
            mv(self.h_sendrnd, rx + 112, btn_y, 124, 34);
            mv(self.h_stop, rx + 244, btn_y, 84, 34);
            mv(self.h_save, rx + rw - 96, btn_y, 96, 34);
            let tgt_y = btn_y - 12 - 28;
            mv(self.h_lbl_target, rx, tgt_y + 5, 54, 18);
            mv(self.h_refresh, rx + rw - 84, tgt_y, 84, 28);
            mv(self.h_target, rx + 60, tgt_y, (rw - 60 - 92).max(100), 240);
            let set_y = tgt_y - 12 - 26;
            mv(self.h_lbl_delay, rx, set_y + 4, 104, 18);
            mv(self.h_delay, rx + 110, set_y, 56, 26);
            mv(self.h_lbl_cd, rx + 182, set_y + 4, 92, 18);
            mv(self.h_countdown, rx + 278, set_y, 52, 26);
            let pool_y = set_y - 10 - 22;
            let listmode_y = pool_y - 4 - 22;
            mv(self.h_pool, rx, pool_y, rw, 22);
            mv(self.h_listmode, rx, listmode_y, rw, 22);
            // Right column, top.
            mv(self.h_lbl_name, rx, HDR + 16, rw, 16);
            mv(self.h_name, rx, HDR + 36, rw, 28);
            mv(self.h_lbl_msg, rx, HDR + 76, rw, 16);
            let msg_top = HDR + 96;
            mv(self.h_content, rx, msg_top, rw, (listmode_y - 12 - msg_top).max(60));
        }
    }

    fn reload_list(&self) {
        unsafe {
            SendMessageW(self.h_list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
            for m in &self.messages {
                let name = if m.name.is_empty() { "(unnamed)".to_string() } else { m.name.clone() };
                let w = wide(&name);
                SendMessageW(self.h_list, LB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
            }
            if let Some(i) = self.selected {
                SendMessageW(self.h_list, LB_SETCURSEL, WPARAM(i), LPARAM(0));
            }
        }
    }

    fn populate_targets(&mut self) {
        let mut list: Vec<(HWND, String)> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut list as *mut _ as isize));
            SendMessageW(self.h_target, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
        }
        self.targets.clear();
        self.targets.push(HWND(std::ptr::null_mut()));
        self.add_target_item("— Active window (use countdown) —");
        for (hwnd, label) in list {
            self.targets.push(hwnd);
            self.add_target_item(&label);
        }
        unsafe {
            SendMessageW(self.h_target, CB_SETCURSEL, WPARAM(0), LPARAM(0));
        }
    }

    fn add_target_item(&self, label: &str) {
        let w = wide(label);
        unsafe {
            SendMessageW(self.h_target, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
        }
    }

    fn current_target(&self) -> Option<HWND> {
        let idx = unsafe { SendMessageW(self.h_target, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
        if idx <= 0 {
            return None;
        }
        self.targets.get(idx as usize).copied().filter(|h| !h.0.is_null())
    }

    fn update_enabled(&self) {
        let active = self.busy.load(Ordering::Relaxed) || self.countdown_end.is_some();
        unsafe {
            for h in [self.h_send, self.h_sendrnd, self.h_save, self.h_new, self.h_delete] {
                let _ = EnableWindow(h, BOOL::from(!active));
            }
            let _ = EnableWindow(self.h_stop, BOOL::from(active));
        }
    }

    fn set_pool_check(&self, on: bool) {
        unsafe {
            SendMessageW(self.h_pool, BM_SETCHECK, WPARAM(if on { 1 } else { 0 }), LPARAM(0));
        }
    }

    fn on_command(&mut self, wparam: WPARAM, _lparam: LPARAM) {
        let id = (wparam.0 & 0xFFFF) as i32;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
        match id {
            ids::LIST if code == LBN_SELCHANGE => self.on_select(),
            ids::NEW => self.new_message(),
            ids::DELETE => self.delete(),
            ids::SAVE => self.save(),
            ids::SEND => {
                if self.listmode() {
                    self.send_next_line();
                } else {
                    let t = get_text(self.h_content);
                    self.send(t);
                }
            }
            ids::SENDRND => {
                if self.listmode() {
                    self.send_random_line();
                } else {
                    self.send_random();
                }
            }
            ids::STOP => self.stop(),
            ids::REFRESH => {
                self.populate_targets();
                set_text(self.h_status, "Target list refreshed.");
            }
            ids::POOL if code == BN_CLICKED => self.on_pool_toggle(),
            _ => {}
        }
    }

    fn on_select(&mut self) {
        let idx = unsafe { SendMessageW(self.h_list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
        if idx < 0 {
            return;
        }
        let i = idx as usize;
        if let Some(m) = self.messages.get(i) {
            self.selected = Some(i);
            self.line_cursor = 0;
            set_text(self.h_name, &m.name);
            set_text(self.h_content, &m.content);
            self.set_pool_check(m.in_pool);
        }
    }

    fn on_pool_toggle(&mut self) {
        if let Some(i) = self.selected {
            let checked =
                unsafe { SendMessageW(self.h_pool, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 } == 1;
            if let Some(m) = self.messages.get_mut(i) {
                m.in_pool = checked;
            }
            save_messages(&self.messages);
        }
    }

    fn new_message(&mut self) {
        self.selected = None;
        self.line_cursor = 0;
        set_text(self.h_name, "");
        set_text(self.h_content, "");
        self.set_pool_check(true);
        unsafe {
            SendMessageW(self.h_list, LB_SETCURSEL, WPARAM(usize::MAX), LPARAM(0));
            let _ = SetFocus(self.h_name);
        }
        set_text(self.h_status, "New message — type a Name and Message, then Save.");
    }

    fn save(&mut self) {
        let name = get_text(self.h_name).trim().to_string();
        if name.is_empty() {
            set_text(self.h_status, "Give the message a name before saving.");
            return;
        }
        let content = get_text(self.h_content);
        let in_pool = self
            .selected
            .and_then(|i| self.messages.get(i))
            .map(|m| m.in_pool)
            .unwrap_or(true);
        let msg = Message { name: name.clone(), content, in_pool };
        match self.selected {
            Some(i) if i < self.messages.len() => self.messages[i] = msg,
            _ => {
                self.messages.push(msg);
                self.selected = Some(self.messages.len() - 1);
            }
        }
        save_messages(&self.messages);
        self.reload_list();
        set_text(self.h_status, &format!("Saved \"{name}\"."));
    }

    fn delete(&mut self) {
        if let Some(i) = self.selected {
            if i < self.messages.len() {
                let name = self.messages.remove(i).name;
                save_messages(&self.messages);
                self.selected = None;
                self.reload_list();
                self.new_message();
                set_text(self.h_status, &format!("Deleted \"{name}\"."));
            }
        }
    }

    fn send(&mut self, text: String) {
        if self.busy.load(Ordering::Relaxed) || self.countdown_end.is_some() {
            return;
        }
        if text.trim().is_empty() {
            set_text(self.h_status, "Nothing to type.");
            return;
        }
        log_line(&format!("send -> {}: {}", self.target_label(), preview(&text)));
        self.save_settings();
        match self.current_target() {
            Some(target) => unsafe {
                if IsIconic(target).as_bool() {
                    let _ = ShowWindow(target, SW_RESTORE);
                }
                let _ = SetForegroundWindow(target);
                self.countdown_end = Some(Instant::now() + Duration::from_millis(600));
                self.pending_text = Some(text);
                self.update_enabled();
                set_text(self.h_status, "Focusing target window…");
            },
            None => {
                let secs = read_num(self.h_countdown, 3, 30);
                if secs == 0 {
                    self.start_typing(text);
                } else {
                    self.countdown_end = Some(Instant::now() + Duration::from_secs(secs as u64));
                    self.pending_text = Some(text);
                    self.update_enabled();
                }
            }
        }
    }

    fn start_typing(&mut self, text: String) {
        let delay = read_num(self.h_delay, 8, 1000);
        self.stop.store(false, Ordering::Relaxed);
        self.busy.store(true, Ordering::Relaxed);
        self.was_busy = true;
        let stop = self.stop.clone();
        let busy = self.busy.clone();
        std::thread::spawn(move || {
            typing::run(&text, delay, &stop);
            busy.store(false, Ordering::Relaxed);
        });
        set_text(self.h_status, "Typing… (Stop to abort)");
        self.update_enabled();
    }

    fn listmode(&self) -> bool {
        unsafe { SendMessageW(self.h_listmode, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1 }
    }

    fn target_label(&self) -> String {
        let idx = unsafe { SendMessageW(self.h_target, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
        if idx <= 0 {
            "active window".to_string()
        } else {
            combo_text(self.h_target, idx as usize)
        }
    }

    fn save_settings(&self) {
        store_settings(&Settings {
            char_delay: read_num(self.h_delay, 8, 1000),
            countdown: read_num(self.h_countdown, 3, 30),
            list_mode: self.listmode(),
        });
    }

    /// Send the next line of the message box (one per click, wrapping around the list).
    fn send_next_line(&mut self) {
        let lines = list_lines(&get_text(self.h_content));
        if lines.is_empty() {
            set_text(self.h_status, "The list is empty — type one message per line.");
            return;
        }
        let i = self.line_cursor % lines.len();
        self.line_cursor = i + 1;
        let text = lines[i].clone();
        self.send(text);
    }

    /// Send one randomly chosen line of the message box.
    fn send_random_line(&mut self) {
        let lines = list_lines(&get_text(self.h_content));
        if lines.is_empty() {
            set_text(self.h_status, "The list is empty — type one message per line.");
            return;
        }
        let text = lines[random_index(lines.len())].clone();
        self.send(text);
    }

    fn send_random(&mut self) {
        let pool = pool_of(&self.messages);
        if pool.is_empty() {
            set_text(
                self.h_status,
                "Random pool is empty — tick \"Include in random pool\" on some messages.",
            );
            return;
        }
        let text = pool[random_index(pool.len())].clone();
        self.send(text);
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if self.countdown_end.take().is_some() {
            self.pending_text = None;
            set_text(self.h_status, "Cancelled.");
            self.update_enabled();
        }
    }

    fn tick(&mut self) {
        if let Some(end) = self.countdown_end {
            let now = Instant::now();
            if now >= end {
                self.countdown_end = None;
                if let Some(t) = self.pending_text.take() {
                    self.start_typing(t);
                }
            } else {
                let remaining = (end - now).as_secs() + 1;
                set_text(self.h_status, &format!("Typing in {remaining}…"));
            }
        }
        if self.was_busy && !self.busy.load(Ordering::Relaxed) {
            self.was_busy = false;
            let msg = if self.stop.load(Ordering::Relaxed) { "Stopped." } else { "Done." };
            set_text(self.h_status, msg);
            self.update_enabled();
        }
    }

    fn on_ctlcolor(&self, kind: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let hdc = HDC(wparam.0 as *mut c_void);
        let ctl = HWND(lparam.0 as *mut c_void);
        unsafe {
            match kind {
                WM_CTLCOLORSTATIC => {
                    SetTextColor(hdc, if ctl == self.h_status { TEXT } else { MUTED });
                    SetBkColor(hdc, BG);
                    LRESULT(self.bg_brush.0 as isize)
                }
                WM_CTLCOLORBTN => {
                    SetTextColor(hdc, TEXT);
                    SetBkColor(hdc, BG);
                    LRESULT(self.bg_brush.0 as isize)
                }
                _ => {
                    SetTextColor(hdc, TEXT);
                    SetBkColor(hdc, FIELD);
                    LRESULT(self.field_brush.0 as isize)
                }
            }
        }
    }

    fn on_drawitem(&self, lparam: LPARAM) -> bool {
        unsafe {
            let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
            match dis.CtlType {
                ODT_STATIC if dis.CtlID == ids::HEADER as u32 => {
                    self.draw_header(dis);
                    true
                }
                ODT_BUTTON => {
                    self.draw_button(dis);
                    true
                }
                ODT_COMBOBOX => {
                    self.draw_combo(dis);
                    true
                }
                _ => false,
            }
        }
    }

    unsafe fn draw_header(&self, dis: &DRAWITEMSTRUCT) {
        let hdc = dis.hDC;
        let rc = dis.rcItem;
        fill(hdc, rc.left, rc.top, rc.right, rc.bottom, BG);
        // Logo tile.
        let sz = 40;
        let lx = rc.left + 18;
        let ly = rc.top + (rc.bottom - rc.top - sz) / 2;
        round_fill(hdc, lx, ly, lx + sz, ly + sz, 13, ACCENT);
        // Paper plane inside the tile (points scaled into the 40px square).
        let p = |x: i32, y: i32| POINT { x: lx + x * sz / 40, y: ly + y * sz / 40 };
        poly(hdc, &[p(36, 5), p(5, 21), p(18, 24)], rgb(255, 255, 255));
        poly(hdc, &[p(36, 5), p(18, 24), p(23, 36)], rgb(0xD8, 0xCC, 0xFF));
        // Title.
        SetBkMode(hdc, TRANSPARENT);
        SelectObject(hdc, HGDIOBJ(self.font_header.0));
        SetTextColor(hdc, rgb(0xF2, 0xF1, 0xFF));
        let mut chars: Vec<u16> = "sendME".encode_utf16().collect();
        let mut tr = RECT { left: lx + sz + 14, top: rc.top, right: rc.right, bottom: rc.bottom };
        DrawTextW(hdc, &mut chars, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        // Accent underline.
        fill(hdc, rc.left, rc.bottom - 2, rc.right, rc.bottom, ACCENT);
    }

    unsafe fn draw_button(&self, dis: &DRAWITEMSTRUCT) {
        let hdc = dis.hDC;
        let rc = dis.rcItem;
        let disabled = (dis.itemState.0 & ODS_DISABLED.0) != 0;
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let primary = dis.CtlID == ids::SEND as u32;
        let fillc = if primary {
            if disabled { ACCENT_DIM } else if pressed { ACCENT_PRESS } else { ACCENT }
        } else if disabled {
            BTN_DIM
        } else if pressed {
            BTN_PRESS
        } else {
            BTN
        };
        fill(hdc, rc.left, rc.top, rc.right, rc.bottom, BG);
        round_fill(hdc, rc.left, rc.top, rc.right, rc.bottom, 12, fillc);
        let text_col = if primary {
            rgb(255, 255, 255)
        } else if disabled {
            MUTED
        } else {
            TEXT
        };
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, text_col);
        SelectObject(hdc, HGDIOBJ(self.font.0));
        let mut chars: Vec<u16> = get_text(dis.hwndItem).encode_utf16().collect();
        let mut rect = rc;
        DrawTextW(hdc, &mut chars, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }

    unsafe fn draw_combo(&self, dis: &DRAWITEMSTRUCT) {
        let hdc = dis.hDC;
        let rc = dis.rcItem;
        let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        fill(hdc, rc.left, rc.top, rc.right, rc.bottom, if selected { ACCENT } else { FIELD });
        let text = if dis.itemID == u32::MAX {
            let cur = SendMessageW(dis.hwndItem, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
            if cur >= 0 { combo_text(dis.hwndItem, cur as usize) } else { String::new() }
        } else {
            combo_text(dis.hwndItem, dis.itemID as usize)
        };
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, if selected { rgb(255, 255, 255) } else { TEXT });
        SelectObject(hdc, HGDIOBJ(self.font.0));
        let mut chars: Vec<u16> = text.encode_utf16().collect();
        let mut r = rc;
        r.left += 8;
        DrawTextW(hdc, &mut chars, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }
}

#[cfg(windows)]
impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(self.font.0));
            let _ = DeleteObject(HGDIOBJ(self.font_small.0));
            let _ = DeleteObject(HGDIOBJ(self.font_header.0));
            let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            let _ = DeleteObject(HGDIOBJ(self.field_brush.0));
        }
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
unsafe fn ctl(
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: HWND,
    id: i32,
    inst: HINSTANCE,
) -> HWND {
    let wt = wide(text);
    CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        PCWSTR(wt.as_ptr()),
        style,
        x, y, w, h,
        parent,
        HMENU(id as usize as *mut c_void),
        inst,
        None,
    )
    .unwrap_or(HWND(std::ptr::null_mut()))
}

#[cfg(windows)]
unsafe fn make_font(pt: i32, weight: i32) -> HFONT {
    let face = wide("Segoe UI");
    CreateFontW(
        -(pt * 96 / 72),
        0, 0, 0, weight,
        0, 0, 0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        CLEARTYPE_QUALITY.0 as u32,
        0,
        PCWSTR(face.as_ptr()),
    )
}

/// Build an `HICON` from embedded .ico bytes, picking the entry closest to `desired` px.
#[cfg(windows)]
unsafe fn load_icon_from_ico(data: &[u8], desired: i32) -> Option<HICON> {
    if data.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    let mut best: Option<(usize, usize, i32)> = None; // (offset, len, width)
    for i in 0..count {
        let e = 6 + i * 16;
        if e + 16 > data.len() {
            break;
        }
        let w = if data[e] == 0 { 256 } else { data[e] as i32 };
        let len = u32::from_le_bytes([data[e + 8], data[e + 9], data[e + 10], data[e + 11]]) as usize;
        let off = u32::from_le_bytes([data[e + 12], data[e + 13], data[e + 14], data[e + 15]]) as usize;
        if off + len > data.len() {
            continue;
        }
        best = Some(match best {
            Some((bo, bl, bw)) if (bw - desired).abs() <= (w - desired).abs() => (bo, bl, bw),
            _ => (off, len, w),
        });
    }
    let (off, len, _) = best?;
    CreateIconFromResourceEx(&data[off..off + len], BOOL(1), 0x0003_0000, desired, desired, LR_DEFAULTCOLOR).ok()
}

/// Give the window its title-bar / taskbar / Alt-Tab icon from the embedded .ico.
#[cfg(windows)]
unsafe fn set_window_icon(hwnd: HWND) {
    const ICON_BYTES: &[u8] = include_bytes!("../assets/icon_win.ico");
    if let Some(big) = load_icon_from_ico(ICON_BYTES, 32) {
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(big.0 as isize));
    }
    if let Some(small) = load_icon_from_ico(ICON_BYTES, 16) {
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(small.0 as isize));
    }
}

#[cfg(windows)]
extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        // The app state lives behind a RefCell so a reentrant message (e.g. an owner-draw repaint
        // fired synchronously while we are mutating a control) safely skips instead of aliasing.
        let cell = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<App>;
        match msg {
            WM_CREATE => {
                let app = App::new(hwnd);
                let boxed = Box::new(RefCell::new(*app));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(boxed) as isize);
                set_window_icon(hwnd);
                let _ = SetTimer(hwnd, TIMER_TICK, 100, None);
                LRESULT(0)
            }
            WM_SIZE => {
                if !cell.is_null() {
                    if let Ok(app) = (*cell).try_borrow() {
                        let w = (lparam.0 & 0xFFFF) as i32;
                        let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
                        app.layout(w, h);
                    }
                }
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = 760;
                mmi.ptMinTrackSize.y = 560;
                LRESULT(0)
            }
            WM_MEASUREITEM => {
                let mis = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
                mis.itemHeight = 24;
                LRESULT(1)
            }
            WM_COMMAND => {
                if !cell.is_null() {
                    if let Ok(mut app) = (*cell).try_borrow_mut() {
                        app.on_command(wparam, lparam);
                    }
                }
                LRESULT(0)
            }
            WM_DRAWITEM => {
                if !cell.is_null() {
                    if let Ok(app) = (*cell).try_borrow() {
                        if app.on_drawitem(lparam) {
                            return LRESULT(1);
                        }
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_TIMER => {
                if !cell.is_null() {
                    if let Ok(mut app) = (*cell).try_borrow_mut() {
                        app.tick();
                    }
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
                if !cell.is_null() {
                    if let Ok(app) = (*cell).try_borrow() {
                        return app.on_ctlcolor(msg, wparam, lparam);
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DESTROY => {
                if !cell.is_null() {
                    if let Ok(app) = (*cell).try_borrow() {
                        app.save_settings();
                    }
                    drop(Box::from_raw(cell as *mut RefCell<App>));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(windows)]
fn main() -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class_name = w!("sendMEWindowClass");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: HINSTANCE(instance.0),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: CreateSolidBrush(BG),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let style = WS_OVERLAPPEDWINDOW;
        let mut rc = RECT { left: 0, top: 0, right: INIT_W, bottom: INIT_H };
        let _ = AdjustWindowRect(&mut rc, style, BOOL(0));

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("sendME"),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rc.right - rc.left,
            rc.bottom - rc.top,
            HWND(std::ptr::null_mut()),
            HMENU(std::ptr::null_mut()),
            HINSTANCE(instance.0),
            None,
        )?;

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("sendME is a Windows application.");
}

#[cfg(test)]
mod tests {
    use super::{pool_of, random_index, Message};

    fn msg(name: &str, content: &str, in_pool: bool) -> Message {
        Message {
            name: name.to_string(),
            content: content.to_string(),
            in_pool,
        }
    }

    #[test]
    fn pool_skips_unticked_and_blank() {
        let messages = vec![
            msg("a", "hello", true),
            msg("b", "world", false),
            msg("c", "   ", true),
            msg("d", "hi", true),
        ];
        assert_eq!(pool_of(&messages), vec!["hello".to_string(), "hi".to_string()]);
    }

    #[test]
    fn random_index_stays_in_range() {
        for n in 1..64usize {
            assert!(random_index(n) < n);
        }
    }

    #[test]
    fn list_lines_splits_trims_and_drops_blanks() {
        use super::list_lines;
        assert_eq!(list_lines("a\n b \n\n\tc\r\n"), vec!["a", "b", "c"]);
        assert!(list_lines("   \n  \n").is_empty());
        assert_eq!(list_lines("only"), vec!["only"]);
    }
}
