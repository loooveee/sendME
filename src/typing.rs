//! Typing engine: turn a message (with {ENTER}/{TAB}/{DELAY n} tokens) into keystrokes, sent to the
//! focused window via the Win32 `SendInput` API.
//!
//! [`parse`] is pure and platform-independent so the tokenizer is unit-tested; [`run`] executes the
//! parsed actions and only does real work on Windows.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// One step of a message: a run of literal text, a special key, or a pause.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Text(String),
    Enter,
    Tab,
    Delay(u64),
}

/// A `{...}` body to an [`Action`], or `None` when it is not a token we know (then it is literal).
fn token_action(body: &str) -> Option<Action> {
    let up = body.trim().to_ascii_uppercase();
    match up.as_str() {
        "ENTER" => Some(Action::Enter),
        "TAB" => Some(Action::Tab),
        _ => up
            .strip_prefix("DELAY")
            .and_then(|r| r.trim().parse::<u64>().ok())
            .map(Action::Delay),
    }
}

/// Split a message into [`Action`]s. `{ENTER}`, `{TAB}`, `{DELAY n}` become keys/pauses; any other
/// brace sequence (or an unclosed `{`) is kept as literal text, so normal braces type fine.
pub fn parse(text: &str) -> Vec<Action> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        buf.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('}') {
            if let Some(act) = token_action(&after[..close]) {
                if !buf.is_empty() {
                    out.push(Action::Text(std::mem::take(&mut buf)));
                }
                out.push(act);
                rest = &after[close + 1..];
                continue;
            }
        }
        // Not a recognised token (or no closing brace): keep the '{' literal and scan on.
        buf.push('{');
        rest = after;
    }
    buf.push_str(rest);
    if !buf.is_empty() {
        out.push(Action::Text(buf));
    }
    out
}

/// Sleep `ms`, returning early if `stop` is set, so a long `{DELAY}` can still be aborted.
fn interruptible_sleep(ms: u64, stop: &AtomicBool) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
mod sys {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_RETURN, VK_TAB,
    };

    fn send(inputs: &[INPUT]) {
        unsafe {
            SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }

    fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn press_vk(vk: VIRTUAL_KEY) {
        send(&[
            key(vk, 0, KEYBD_EVENT_FLAGS(0)),
            key(vk, 0, KEYEVENTF_KEYUP),
        ]);
    }

    /// Send one UTF-16 code unit as a Unicode keystroke (works for any character the font has,
    /// including emoji via surrogate pairs).
    fn press_unit(unit: u16) {
        send(&[
            key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE),
            key(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
        ]);
    }

    pub fn type_char(ch: char) {
        match ch {
            '\n' => press_vk(VK_RETURN),
            '\t' => press_vk(VK_TAB),
            '\r' => {}
            _ => {
                let mut buf = [0u16; 2];
                for unit in ch.encode_utf16(&mut buf) {
                    press_unit(*unit);
                }
            }
        }
    }

    pub fn enter() {
        press_vk(VK_RETURN);
    }
    pub fn tab() {
        press_vk(VK_TAB);
    }
}

/// Type `text` into the focused window, honouring tokens and `char_delay_ms` between characters.
/// Checks `stop` between every character and key so it aborts promptly.
#[cfg(windows)]
pub fn run(text: &str, char_delay_ms: u32, stop: &AtomicBool) {
    for act in parse(text) {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match act {
            Action::Text(s) => {
                for ch in s.chars() {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    sys::type_char(ch);
                    if char_delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(char_delay_ms as u64));
                    }
                }
            }
            Action::Enter => sys::enter(),
            Action::Tab => sys::tab(),
            Action::Delay(ms) => interruptible_sleep(ms, stop),
        }
    }
}

#[cfg(not(windows))]
pub fn run(_text: &str, _char_delay_ms: u32, _stop: &AtomicBool) {}

#[cfg(test)]
mod tests {
    use super::{parse, Action};

    fn text(s: &str) -> Action {
        Action::Text(s.to_string())
    }

    #[test]
    fn parses_tokens_and_text() {
        assert_eq!(
            parse("Hi{TAB}x{ENTER}{DELAY 50}z"),
            vec![
                text("Hi"),
                Action::Tab,
                text("x"),
                Action::Enter,
                Action::Delay(50),
                text("z"),
            ]
        );
    }

    #[test]
    fn tokens_are_case_insensitive_and_tolerate_spaces() {
        assert_eq!(parse("{enter}{Delay  5}"), vec![Action::Enter, Action::Delay(5)]);
    }

    #[test]
    fn unknown_or_unclosed_braces_stay_literal() {
        assert_eq!(parse("a{FOO}b"), vec![text("a{FOO}b")]);
        assert_eq!(parse("no close {oops"), vec![text("no close {oops")]);
        assert_eq!(parse("{DELAY xx}"), vec![text("{DELAY xx}")]);
    }

    #[test]
    fn literal_brace_then_real_token() {
        assert_eq!(parse("{FOO}{ENTER}"), vec![text("{FOO}"), Action::Enter]);
    }

    #[test]
    fn plain_and_empty() {
        assert_eq!(parse("hello world"), vec![text("hello world")]);
        assert!(parse("").is_empty());
    }
}
