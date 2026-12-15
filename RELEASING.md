# Releasing RecompDeck Mobile

A mobile release publishes only two files: the signed arm64 Android APK
(`RecompDeck_<version>_arm64.apk`) and the source zip. There are no Windows
desktop assets (no `.exe` installer) in a mobile release.

1. **Bump the version.** Change it in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` (and `Cargo.lock`) and `package.json`, add the patch notes as `patch-notes/<version>.md` (for example `patch-notes/0.95-beta-1.md`), and push to `main`.
2. **Wait for the run.** The version bump starts **Release builds** on its own: it makes the tag (`v<version>`), builds the signed Android arm64 APK, checks that every file is this version, and puts the APK and the source zip in a draft release. (You can also start it from the Actions page with a tag.)
3. **Run Release check.** From the Actions page, run **Release check** with the tag. It has to be green: every file is this version and there is exactly one arm64 APK. The Windows installer check only runs when a release actually has a `*-setup.exe` asset attached, so it is skipped for a mobile release.
4. **Publish.** The draft already has the patch notes from `patch-notes/`. Check them and publish. Release check runs again by itself when the release is published or edited.
5. **Remove the notes file.** Once the release is out, delete its file from `patch-notes/`. The notes live on the [Releases](https://github.com/sidihakim744-bot/RecompDeck-Mobile/releases) page from then on, so the folder only ever holds the next release's draft.

The Android app is signed in the run with RecompDeck's own key (the `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` secrets), so it needs nothing by hand: no manual signing step and no installer to re-upload. Without those secrets the run fails: a release is never signed with another key, because phones would refuse it as an update.

Never publish a release whose files carry another version. Launchers would update to the same version again and again.
