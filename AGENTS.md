# Notes for coding agents

Codex, Claude Code or any other agent working in this repo: read this first.

Hihu Island is a notch for Windows 10/11 in Rust, drawn with Direct2D: a fork of Oyenza Studio (remote `upstream`), Windows only. The app is `hihu.exe`; crates and some internal names are still `poni`, the app's old name upstream, and stay that way. The other notes:

- [CLAUDE.md](CLAUDE.md) (Indonesian, for every agent, not just Claude): what each feature does and why, what was removed on purpose, and what is left for later. Read the part about the area you work on. A behaviour described there is intended, not a bug.
- [ARCHITECTURE.md](ARCHITECTURE.md): the map of the code, its threads, and the contracts of pages, services and settings.

The maintainer writes Indonesian: answer in Indonesian. Code, comments, commit messages and the app's own texts are in English.

## What needs the maintainer's word

- Commit, push, merge, tag, release: only when asked. One change per branch, from `main`.
- Never update, close or start the installed copy (`%LOCALAPPDATA%\Programs\Hihu\hihu.exe`) unasked, and never write to its data (`%APPDATA%\Hihu`, `%LOCALAPPDATA%\Hihu`). A test copy gets its own folder: set `PONI_HOME`.
- Only one agent changes this working tree at a time. It often holds uncommitted work: run `git status` first, and never stash, reset, clean or overwrite what you didn't write.
- Asked for a review or an audit: change nothing. Report each finding with its file and line, the input or steps that trigger it, what goes wrong, how sure you are, and whether you ran something to prove it.

## Never

- Kill Hihu with `Stop-Process` or `taskkill`: Windows' own notification banners would stay hidden. Send `WM_CLOSE` to the window of class `Hihu.Island`.
- Delete the GitHub pre-releases `addon-sholat-3` and `addon-ja-1` or move `site/places/1`: installed copies download from them. Nor create a repository named `oyen-aja` under `Dapirz`: older copies reach this one through GitHub's forwarding.
- Remove LICENSE, THIRD-PARTY-NOTICES.txt or the credit to the original authors, or use another app's name, icon or assets.
- Put personal data (names, e-mail, places, coordinates), keys or real song lyrics in code, tests, logs or commits.

## Build and test

In PowerShell, with the MSVC toolchain:

```powershell
cargo build -p poni --release      # no warnings
cargo test --workspace --release   # all pass
```

- The self-test draws every screen and checks it; how to run it is in `crates/poni/src/selftest.rs`. Run one at a time: two started together can lose a report. A new screen or state gets a scene there.
- Files are UTF-8 with CRLF line ends. Keep them.
- What comes from outside (LRCLIB, GitHub, files, the clipboard, other apps' titles) is not trusted: bound its size, and never panic on it.
- Old settings and data files must keep loading. A new field gets a serde default.

## Keep it light

Hihu sits on screen all day, so how little it costs is part of the product: light on CPU, memory (target 15-30 MB private working set, Task Manager's Memory column) and download size, however many features it gets. No WebView. Every change follows these:

- **Nothing runs at rest unless the person switched it on or its page is open.** No new thread, timer, poll or network call that keeps going while the island is idle. React to Windows' own notifications where there are some. When something has to repeat, give the interval a reason in a comment and stop it as soon as nothing needs it.
- **Anything that repeats rests when nobody is there:** while the session is locked, the display is off or battery saver is on. The app already knows all three (`App::locked`, `App::display_off`, `st.power.saver`), and ambient animation already pauses for the first two.
- **Motion costs a frame every refresh.** Something that moves by itself on the closed island (the equalizer) redraws for as long as it shows. Add one only where people watch it, and let it stop.
- **Load heavy Windows parts when the feature first needs them, not at start.** Performance counters, graphics devices and WinRT classes bring their own libraries.
- **Big data is an add-on, never part of hihu.exe.** Dictionaries, sounds, place lists and models go on a GitHub pre-release and download when first needed, checked against the size and SHA-256 in `poni_core::addons` (`addons/`, `services/addons.rs`). `include_bytes!` is for small things the app can't start without, such as the icon and the Outfit font.
- **A new crate needs a reason and its size.** Compare the size of `target\release\hihu.exe` before and after. Code that runs for moments (a handshake, a parser, a file format) can be built for size in the workspace `Cargo.toml` (`[profile.release.package.<name>] opt-level = "s"`). Code that runs every frame stays at full speed.
- **Measure CPU in cycles, not milliseconds.** `TotalProcessorTime`, `GetProcessTimes` and Task Manager count in 15.6 ms clock ticks, so a reading that takes a fraction of a millisecond shows as zero. Use `QueryProcessCycleTime` or `QueryThreadCycleTime`.
- **Every commit says what it costs**, in a `Cost:` line: hihu.exe's size before and after, and anything new that runs at rest or on every frame. "Nothing new" is a fine answer.

## Versions and releases

The version is in `Cargo.toml` (workspace), `Cargo.lock` (the workspace's own crates) and `crates/poni/res/poni.rc`. A release is an installer from `tools\installer.ps1` on a GitHub release `vX.Y.Z` of `Dapirz/Hihu-Island`. `gh` may pick `upstream` by default here, so always pass `-R Dapirz/Hihu-Island`.
