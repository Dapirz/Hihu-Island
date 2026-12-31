<p align="center"><img src="design/hihu/hihu-1024.png" width="96" alt="Hihu Island's icon"></p>

<h1 align="center">Hihu Island</h1>

<h3 align="center">A light notch for Windows</h3>

<p align="center">A small island hangs from the top of the screen, shows what's playing and what's coming up, and opens into quick pages when you point at it.</p>

<p align="center">
  <a href="#download">Download</a>
  &nbsp;·&nbsp;
  <a href="#features">Features</a>
  &nbsp;·&nbsp;
  <a href="#your-data-stays-on-your-computer">Privacy</a>
  &nbsp;·&nbsp;
  <a href="#build">Build</a>
  &nbsp;·&nbsp;
  <a href="#credits">Credits</a>
</p>

<p align="center"><img src="docs/readme/hero.webp" width="880" alt="The open island on the Music page in the Aurora theme: the song, its controls, and a Japanese lyric line filling with the cover's colour, its reading underneath"></p>

<p align="center"><sub>Windows 10 and 11 &nbsp;·&nbsp; native Rust, no web view &nbsp;·&nbsp; no account</sub></p>

Hihu Island is a personal fork of [Oyenza Studio](https://github.com/lucacadalora/oyenza-studio) by Jatevo Labs (MIT). It keeps only the features listed below, adds some of its own, and aims to stay as light as it can. It is not Oyenza Studio and is not made by its authors. It doesn't use Oyenza's name, logo or the Oyen character.

## Download

**[Hihu-Setup.exe](https://github.com/Dapirz/Hihu-Island/releases/latest/download/Hihu-Setup.exe)**, under 5 MB, for 64-bit Windows 10 (2004 or newer) and 11. It installs for your account only, without admin rights, and uninstalls from Windows' own list of apps.

- **Windows may warn you** (SmartScreen, "Windows protected your PC"), because Hihu Island isn't signed with a paid certificate. If you downloaded it from this page and want to go on: More info → Run anyway. You can also [build it yourself](#build).
- **To open the island**, push the pointer against the top edge of the screen. Coming near, the island shrinks to a thin line to stay out of the way (Settings → Island → Make way for the pointer).
- **To update**, run the newer installer over the old copy; settings and data stay. Settings → About says when there is one.

## Features

### At a glance

While it rests, the island is a clock, a pair of eyes or nothing at all. When something happens it shows that: the line being sung, a message, the next prayer, a timer, the volume, headphones connecting. What you were doing stays on top and the news goes on a row below it.

<p align="center"><img src="docs/readme/glance.webp" width="880" alt="Six closed islands: a song with its lyric, a message under the song, minutes to the next prayer, a timer, the volume, and headphones connected with their battery"></p>

- **Pop-ups** for volume, brightness, battery, audio output, Bluetooth, Caps/Num/Scroll Lock, the keyboard's language, the microphone and the camera, even over full-screen apps. It can take over the volume keys and keep Windows' own bar away.
- **Notifications** from every app, or the ones you pick, with the sender's picture, in place of Windows' own pop-ups. They follow Windows' Do not disturb, and the latest ones wait behind a bell. This needs [one more step](#notifications).
- **Alarms.** A finished timer or a reminder rings until you stop it, for up to 2 minutes, so you hear it from the next room. **Ctrl+Alt+I** stops it too, even when a game has the mouse.
- **Out of the way.** Clicks pass through around it. **Ctrl+Alt+I** locks it, or it locks by itself in full-screen apps and in the apps you choose.

### Music, line by line

Any player that Windows' media controls know, including the browser. Synced lyrics come from [LRCLIB](https://lrclib.net), and the line being sung fills with the cover's colour as it goes. Lyrics in other scripts get a Latin reading underneath. Where LRCLIB has each word's time the fill follows the singing; for the rest it times whole lines, so the fill inside a line is an estimate. A timer running meanwhile counts on a row under the lyrics. Wrong lyrics? Ask for another copy, or shift the timing for each audio output.

### Pages, one hover away

<p align="center"><img src="docs/readme/pages.webp" width="880" alt="Six open pages: Today with its calendar, Clipboard with pictures, a timer, Prayer times, Tasks and the Shelf"></p>

- **Today.** A month's calendar with Indonesia's national holidays, your own events and reminders.
- **Shelf.** Drop files on the island to keep them close, then drag them out again.
- **Tasks**, with a due date, a reminder and repeats.
- **Focus.** A Pomodoro timer, a timer of any length and a stopwatch, all counting on the closed island.
- **Clipboard history**, text and pictures, encrypted on your PC. What password managers mark as private is never kept.
- **Prayer times** for your city or your exact spot, with the adzan, iqomah countdown, qibla and Ramadan mode.
- **Smaller ones:** Screen time, a Script reader, ping, and network speed.

Each add-on has its own switch, and one that is off doesn't run.

### Screen tools

Two shortcuts, off until you switch them on. **Ctrl+Alt+T** copies the text inside a box you drag on the screen, read by Windows' own text recognition. **Ctrl+Alt+C** picks a colour under a magnifier as HEX, RGB or HSL.

### Seven themes

<p align="center"><img src="docs/readme/themes.webp" width="880" alt="The same song in seven themes: Classic, Smoke, Glass, Pill, Diorama, Edge light and Aurora"></p>

<p align="center"><sub>Classic, Smoke &nbsp;·&nbsp; Glass, Pill &nbsp;·&nbsp; Diorama, Edge light &nbsp;·&nbsp; Aurora. Glass lets what's behind it show through.</sub></p>

**Edge light** draws the song's progress as a ring around the island. **Aurora** fades from black into a colour: one of five, your own, or a new one every day. While a song plays it takes the cover's colour instead. You can pick any hue, and Hihu keeps it dark enough to read the words on it.

<p align="center"><img src="docs/readme/aurora.webp" width="880" alt="The Aurora theme's resting island in indigo, teal, a custom red and a colour of the day"></p>

Settings can be searched, and a backup of your settings and data goes with you to another PC.

## Light by design

It sits on screen all day, so nothing runs at rest unless you switched it on. `hihu.exe` is about 5.8 MB. On the maintainer's laptop it uses about 20 MB of memory at rest and 22–24 MB with music and moving lyrics; your graphics driver changes that number.

## Your data stays on your computer

No account, no ads, no analytics. Lyrics lookups go to LRCLIB while a song plays, and once a day at most, as the island opens, it asks GitHub whether a newer version is out (Settings → About switches that off). Everything else that goes online (add-on downloads, cities for prayer times) does so only after you switch it on. [PRIVACY.md](PRIVACY.md) lists every request.

Settings and data live in `%APPDATA%\Hihu\`, the cache and the log in `%LOCALAPPDATA%\Hihu\`.

## Notifications

**Installed with Hihu-Setup.exe?** Add-ons → Notifications → **Set up** does all of this for you, with Developer Mode as the only step of your own.

Windows lets only an app with a package identity read other apps' notifications. A copy you build has none, so `tools\identity.ps1` registers a small identity package for it (`installer\identity`): the exe stays where it is, its data stays in `%APPDATA%\Hihu`, and nothing is installed or copied. It needs Developer Mode (Settings → System → For developers), not a certificate or admin rights.

1. Close Hihu Island.
2. `powershell -ExecutionPolicy Bypass -File tools\identity.ps1 register`
3. Start it again, open Add-ons, and allow Notifications when Windows asks. Then pick the apps whose notifications show on the island.

Rebuilding keeps the registration; `tools\identity.ps1 unregister` removes it.

## Build

Windows 10 or 11, Rust stable with the MSVC toolchain (`tools\installer.ps1` then makes the installer, with [Inno Setup](https://jrsoftware.org/isinfo.php)):

```
cargo build -p poni --release        # target\release\hihu.exe
cargo test --workspace --release
```

The crates keep Oyenza's `poni` names; the exe is `hihu.exe`. Close Hihu Island before you build: Windows can't replace `hihu.exe` while it runs.

| Crate | What |
|---|---|
| `crates/poni-core` | Logic with no Windows in it (springs, lyrics, Pomodoro, tasks, settings…). Unit-tested on any OS. |
| `crates/studio-diorama` | The Diorama theme's picture, in plain Rust with no dependencies. |
| `crates/poni` | The app: Win32, Direct2D and WinRT through [windows-rs](https://github.com/microsoft/windows-rs). |

`hihu.exe --selftest <dir>` runs a scripted tour of every state with fake data, writes a screenshot of each, and a `report.json` with layout and timing checks. [ARCHITECTURE.md](ARCHITECTURE.md) explains how the pieces fit.

## Credits

- Hihu Island is built on [Oyenza Studio](https://github.com/lucacadalora/oyenza-studio) by Jatevo Labs and its contributors (MIT).
- Synced lyrics come from [LRCLIB](https://lrclib.net), a free and open lyrics database.
- Romaji under Japanese lyrics comes from Windows' own reading analyzer or, on PCs without Windows' Japanese data, from [mecab-ipadic](https://taku910.github.io/mecab/) read with [vibrato](https://github.com/daac-tools/vibrato) (MIT/Apache-2.0).
- Prayer times use the sun's position and calculation methods from [Adhan](https://github.com/batoulapps/adhan-js) (MIT), Kemenag RI's rules, and reference points fitted to Kemenag's published schedule. Cities outside Indonesia come from [GeoNames](https://www.geonames.org) ([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), their time zones from the IANA time zone database. The adzan is "The Adhan - Muslim Call to Prayer - Aaqib Azeez" by Atcovi, from [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:The_Adhan_-_Muslim_Call_to_Prayer_-_Aaqib_Azeez.mp3), [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
- Built with [windows-rs](https://github.com/microsoft/windows-rs) and [serde](https://serde.rs).

## License

The code is [MIT](LICENSE), copyright its original authors and this fork's changes. The Oyenza Studio name, its logo and the Oyen character are not covered by the MIT license and are not part of Hihu Island. The Japanese reading dictionary (`crates/poni-core/data/ja-readings.dic.zst`, the Japanese readings add-on) is derived from mecab-ipadic and keeps its own license, which the add-on's `NOTICE.txt` carries. [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) holds that license and those of the Unicode data and the Rust crates the app is built from.
