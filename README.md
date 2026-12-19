# sendME

<img src="assets/icon_256.png" width="96" align="right" alt="sendME icon">

A tiny, portable Windows utility that types a saved message into the focused window — or into a
window you pick. Native Win32 GUI, no runtime and no dependencies: a single ~350 KB `.exe` you can
drop anywhere and run.

One message per click. There is no auto-repeat loop and no timed sending — you fire each message.

## Features

- **Message store** — keep a library of named messages; load, save, delete.
- **Targeting** — type into the active window after a short countdown, or pick a specific open
  window (shown as `exe — title`) and sendME brings it to the front and types into it.
- **One message per line** — treat the editor as a list: **Send** types the next line (wraps
  around), **Send random** types a random line.
- **Send random** — pick a random message from your pool (the ones ticked *Include in random pool*).
- **Tokens** (optional, inside a message): `{ENTER}` presses Enter, `{TAB}` presses Tab,
  `{DELAY 500}` waits 500 ms.
- **Tuning** — per-character delay (so fast apps don't drop characters) and a focus countdown.
- **Dark, resizable UI** with a custom icon.
- **Fully portable** — settings, messages and a log are stored next to the exe.

## Build

Requires [Rust](https://rustup.rs) (stable) with a Windows toolchain (MSVC or GNU).

```sh
cargo build --release
```

The binary is `target/release/sendME.exe`. Its window/taskbar icon is compiled in. To also give the
`.exe` its icon in Explorer, embed it with the bundled helper (no resource compiler needed):

```sh
cd icontool && cargo run --release -- ../target/release/sendME.exe ../assets/icon.ico
```

Or just run `bash build.sh`, which does both.

## Usage

1. Type a **Name** and a **Message**, click **Save** — it appears in the **STORE MSG** list.
2. Choose a **Target** (or leave it on *Active window*), then click **Send**.
3. With *Active window*, a countdown lets you click into the window you want before it types.

## Data files (created next to the exe)

| File | Purpose |
|:--|:--|
| `sendME_messages.json` | your saved messages |
| `sendME_settings.json` | char delay, countdown, list-mode |
| `sendME.log` | one line per send (time, target, preview) |

## Notes

- The exe is unsigned, so the first run may show a SmartScreen prompt → **More info → Run anyway**.
- To type into a window running **as administrator**, run sendME as administrator too (Windows
  blocks input injection into higher-privilege windows otherwise).

## License

MIT — see [LICENSE](LICENSE).
