# RecompDeck Mobile

RecompDeck Mobile is the Android fork of RecompDeck: a launcher for recompiled and
decompiled games that shows, by default, only the recomps that have an Android version.
You bring your own copy of the game, and the launcher sets it up. No game files are
included, and no account is needed to browse the catalog.

## What it does

- **Android-first catalog:** Home and the Catalog start on the recomps with an Android
  version (an Android asset or release, marked with an **Android** badge on each tile).
  One chip — **Android Only** in the Catalog, or **Any** under Runs On — brings back the
  full catalog when you want to browse everything.
- **Install and update:** a game installs from its developer's own GitHub release, checked
  before Android's own installer takes over; updates are offered when a newer release
  appears.
- **Library:** every game on the phone in one place, with its setup, saves, play time and
  the other versions of the same game.
- **Phone layout:** a touch-first layout with Home, Catalog, Library and Settings tabs,
  game pages that slide in, and install buttons right on each list — plus a Big Picture
  mode when a controller is connected.
- **Your own copy, your lists:** the launcher ships no source and no game file. Nothing
  downloads a game for you from a list you have not supplied yourself.

## Building the APK

You need Rust 1.90 or newer, Node.js 20 or newer, CMake, Android Studio (its SDK and
NDK) and Java 17. The full Android section, with the exact commands, is in
[docs/BUILDING.md](docs/BUILDING.md#android-test-builds). In short:

```sh
npm ci
rustup target add aarch64-linux-android
export ANDROID_HOME=<your Android SDK>   NDK_HOME=$ANDROID_HOME/ndk/<version>
npx tauri android build --apk --split-per-abi --target aarch64
```

The Android app needs Android 8.0 or newer. To run the tests instead:

```sh
npm test                          # the Rust core's tests
node --test tests/*.test.cjs      # the UI tests
```

## Docs

- [docs/BUILDING.md](docs/BUILDING.md): building for every platform, Android included.
- [docs/DEVELOPERS.md](docs/DEVELOPERS.md): what a recomp's `recomplauncher.json` can say.
- [docs/SETUP-INPUTS.md](docs/SETUP-INPUTS.md): the named setup inputs.
- [CONTRIBUTING.md](CONTRIBUTING.md): the review rules.

## License

Maintained by [sidihakim744-bot](https://github.com/sidihakim744-bot), with AI assistance
(OpenCode).

GPL-3.0-or-later. RecompDeck Mobile is a fork of
[RecompLauncher](https://github.com/elripalda/RecompLauncher) by Ruben L. and its contributors:
their work is the base of this one, and the GPL keeps it credited. No game content is included.
