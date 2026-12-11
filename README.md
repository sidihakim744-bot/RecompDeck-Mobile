# RecompDeck Mobile

RecompDeck Mobile is the Android fork of
[RecompLauncher](https://github.com/elripalda/RecompLauncher) (the desktop
RecompDeck launcher): a launcher for recompiled and decompiled games, made for
Android phones and tablets running Android 8.0 or newer. It shows, by default,
only the recomps that have an Android version. You bring your own copy of the
game, and the launcher sets it up. No game files are included, and no account
is needed to browse the catalog.

Maintained by [sidihakim744-bot](https://github.com/sidihakim744-bot), with AI assistance
(OpenCode).

## Features

The mobile fork keeps the desktop launcher's core — catalog, library, Easy
Setup from each recomp's manifest — and fits it to Android. In detail:

### Android-first catalog

- Home and the Catalog start on the recomps with an Android version — an
  Android asset or release — around 384 entries at the time of writing. The
  exact number changes as Android releases appear.
- Each such tile carries an **Android** badge.
- One chip brings back the full catalog when you want to browse everything:
  **Android Only** in the Catalog, or **Any** under Runs On.
- The catalog is reachable signed out. When the Android list does not answer,
  the launcher falls back to the public list and keeps only the games with an
  Android version, so it still loads with no account.

### Game pages on mobile

- The Android download size is shown on the game page (the APK's size, never
  the PC build's).
- Before an install, a **Not Enough Free Space** warning appears when the free
  space on the phone is not enough for that download.
- A game installs from its developer's own GitHub release: the APK is checked
  — that it is the app the store checked — before Android's own installer
  takes over and asks you to confirm. Updates are offered when a newer release
  appears.
- Download progress is shown while a game downloads.
- Play opens the Android app and Uninstall asks Android to remove it. The
  Library follows what is actually installed on the device: it is checked at
  start and whenever the launcher comes back to the front, so a game installed
  or removed outside the launcher shows correctly.

### Easy Setup from the recomp's manifest

A game's setup comes from its own project's `recomplauncher.json`, the file
the recomp declares what it needs in (see
[docs/DEVELOPERS.md](docs/DEVELOPERS.md) and
[docs/SETUP-INPUTS.md](docs/SETUP-INPUTS.md)).

On Android the game is an app of its own, and the game asks for what it needs
itself. Once the launcher is allowed to look through shared storage, it looks
for game files there and matches them to the Android list's games; the files
it finds are offered in Android's file picker, read-only and straight from
where they are, and a game gets the one file you pick. A game's page shows its
copy, and a game whose project sets up the player's copy on PC says it needs
one until it is found — with a way to look again.

### Your own download sources

You can add your own download sources: lists you supply yourself, by URL or as
a JSON file saved on the device. They live in the launcher's own data on your
phone and are merged into the catalog in memory only. Nothing of a source is
written into this project, and the project ships no source and no list: every
list comes from you, never from RecompDeck Mobile.

### Matching your copy to its recomp

When files you bring are matched to a recomp, the answers come in three levels
and are never mixed silently:

1. **Verified** — checked by the manifest's own checks (a file the copy must
   hold, ids, a known good dump).
2. **Metadata** — a name that looks right, but that has to be confirmed.
3. **Manual** — nothing to check by at all; the match is kept for manual
   configuration instead of being dropped.

Verified matches come first, then metadata, then manual.

### Phone layout and touch

- A touch-first layout: Home, Catalog, Library and Settings are tabs on a
  floating menu, and you pick which of them show in Settings (you can add
  Downloads or Coming Soon). A swipe moves between tabs, a cover grows into
  its game page, and pages inside pages slide in from the right; a swipe from
  the left edge goes back.
- Install buttons sit right on each list, like an app store, and turn into
  Open once a game is installed.
- Android's Back closes the topmost thing (a sheet, search, the game page, a
  page inside a page), then goes to Home, and from Home puts the launcher in
  the background.
- Screens scale with the device — a narrower phone scales the design down, a
  tablet draws it bigger in proportion — and Display size in Settings scales
  it further.

### Big Picture with a controller

Connect a controller (or pick it in Settings) and the launcher switches to a
Big Picture mode made for the couch: on a phone, a full-screen sideways layout
driven by the d-pad; on a tablet, a handheld or an Android TV, the desktop
Big Picture mode. Any button pressed on a controller switches to it.

### Library

Every game on the phone in one place, with its setup, saves and play time, and
the other versions of the same game. Games already on this phone can join the
Library too: Bring Your Own Recomps finds recomps installed some other way,
and lists the phone's other apps so you can add one as well.

## Differences from the desktop version

- **Android-first by default.** The catalog starts filtered to recomps with an
  Android version (marked with the Android badge); the full catalog is one
  chip away.
- **No PC builds on mobile.** A game installs here from its Android (APK)
  asset, through Android's installer. Windows, Linux, macOS and Proton builds
  are not installed on the phone; a PC-only entry can be browsed and saved,
  but its page says it plays on PC and nothing installs it here.
- **No desktop view.** There is no desktop view on Android, and what only a PC
  has is left out: the tray icon, global shortcuts, a second copy handing over
  to the first, Discord status and the picture clipboard. Controllers are read
  by the window instead of through the desktop path, and window calls a phone
  does not have (minimise, full screen, frameless windows) do nothing.
- **Games are their own apps.** The launcher does not set an Android game up
  from the inside — no Game Settings, no checks of the PC's parts. Play opens
  the game, and the game asks for what it needs itself.
- **Identity.** The APK uses its own package id, `com.recompdeck.mobile`,
  so it installs beside the desktop Android build instead of replacing it.
  The two apps keep separate data (sign-in, downloads, local saves), and
  save doors built for the old package refuse this launcher until the
  games are rebuilt with the updated template.

## Build the APK

You need Rust 1.90 or newer, Node.js 20 or newer, CMake, Android Studio (its
SDK and NDK) and Java 17. The app needs Android 8.0 or newer. The Android
Studio project is `src-tauri/gen/android`. The full Android section, with the
prerequisites, is in [docs/BUILDING.md](docs/BUILDING.md#android-test-builds).

Run `npm ci` first, then build with the exact commands from
[docs/BUILDING.md](docs/BUILDING.md#android-test-builds):

```sh
rustup target add aarch64-linux-android
export ANDROID_HOME=<your Android SDK>   NDK_HOME=$ANDROID_HOME/ndk/<version>
npx tauri android build --apk --split-per-abi --target aarch64
```

Signing, as documented in [docs/BUILDING.md](docs/BUILDING.md#android-test-builds):

- Test builds sign the APK with the machine's debug key (`build.gradle.kts`);
  the workflow keeps that key between runs, so a new test APK installs over
  the last one.
- Release builds are signed with RecompDeck's own key instead: the release
  workflow passes it in as `RL_ANDROID_KEYSTORE` (from the
  `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` secrets; alias
  `recompdeck`, key password the same as the keystore's). That keystore is
  required for CI release builds. Android only installs an update signed with
  the same key as the installed app, and a test APK and a release are signed
  differently: going from one to the other means uninstalling first.

To run the tests instead:

```sh
npm test                          # the Rust core's tests
node --test tests/*.test.cjs      # the UI tests
```

## Docs

- [docs/BUILDING.md](docs/BUILDING.md): building for every platform, Android included.
- [docs/DEVELOPERS.md](docs/DEVELOPERS.md): what a recomp's `recomplauncher.json` can say.
- [docs/SETUP-INPUTS.md](docs/SETUP-INPUTS.md): the named setup inputs.
- [CONTRIBUTING.md](CONTRIBUTING.md): the review rules.
- [SECURITY.md](SECURITY.md): how to report a security problem.
- [LICENSE](LICENSE): the license text.
- [CREDITS.md](CREDITS.md): who made what.

## License

Maintained by [sidihakim744-bot](https://github.com/sidihakim744-bot), with AI assistance
(OpenCode).

GPL-3.0-or-later. RecompDeck Mobile is a fork of
[RecompLauncher](https://github.com/elripalda/RecompLauncher) by Ruben L. and its contributors:
their work is the base of this one, and the GPL keeps it credited. No game content is included.
