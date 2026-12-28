# Releasing Cast

`.github/workflows/release.yml` builds the Windows installer and zip and attaches them to a
**draft** GitHub Release. It never publishes anything: you publish by hand.

## Cut a release

1. Pick the version, e.g. `0.2.0`, and set it in:
   - `Cargo.toml` (`[workspace.package] version`)
   - `crates/cast-app/tauri.conf.json` (`"version"`; the installer takes its version from here)
   - optionally `ui/package.json` (`"version"`)
   Then add the version to the top of `CHANGELOG.md`, in plain words: it becomes the release notes, and Cast
   shows it to people after they update.
2. Commit through a normal PR and merge it into `main`.
3. Tag the merged commit on `main` and push the tag:
   ```powershell
   git tag v0.2.0
   git push origin v0.2.0
   ```
   The workflow fails if the tag doesn't match `Cargo.toml` and `tauri.conf.json`.
4. Wait for the **release** workflow to finish (Actions tab, about 25 minutes).
5. Open the repository's Releases page and check the draft:
   - it has `Cast-0.2.0-windows-x64-setup.exe`, `Cast-0.2.0-windows-x64.zip` and `SHA256SUMS.txt`;
   - the zip unzips to `CastApp.exe`, `cast.exe`, `models\`, `README.md`, `docs\VBCABLE.md` and
     `THIRD_PARTY_LICENSES.txt`;
   - on a test PC: the installer runs without admin, "Cast" appears in the Start menu,
     `cast.exe doctor` (in the install folder) and the app work, and uninstalling removes it.
6. Sign it for **Update now**. This adds `Cast-0.2.0-windows-x64-setup.exe.sig` to the draft; without it,
   installed copies can't update:
   ```powershell
   .\.github\release\sign-update.ps1 -Version 0.2.0 -KeyFile <path of cast-update.key>
   ```
7. Edit the notes if needed, then click **Publish release**.

A manual run (Actions > release > Run workflow) builds version `0.0.0-dev+<short sha>` as a
draft pre-release tagged `v0.0.0-dev-<sha>`. Delete the draft when you're done with it. (A manual
run only works once `release.yml` is on `main`.)

## The installer

Built by Tauri 2's NSIS bundler in the **Build installer** step:

- The bundle settings are in `crates/cast-app/tauri.installer.conf.json`, merged in with
  `tauri build --config` only in this workflow. They can't go in `tauri.conf.json`: tauri-build
  checks at compile time that the bundled CLI and model files exist, which would break every plain
  `cargo build` and `cargo clippy` (including `build.yml`).
- The workflow copies the CLI to `crates/cast-app/binaries/cast-x86_64-pc-windows-msvc.exe`
  (Tauri's sidecar naming; it is installed as `cast.exe`) and adds the generated
  `THIRD_PARTY_LICENSES.txt` to the resources.
- **What gets installed:** per user, no admin (`installMode: currentUser`), into
  `%LOCALAPPDATA%\Cast`:
  - `CastApp.exe` (the app, via `mainBinaryName`; the Start-menu shortcut is "Cast")
  - `cast.exe` (the CLI)
  - `models\` (model files and their README)
  - `docs\VBCABLE.md`, `README.md`, `THIRD_PARTY_LICENSES.txt`
  - the uninstaller

  The app finds its models next to its exe, as in the zip.
- **VB-CABLE is not bundled.** After the files are copied,
  `crates/cast-app/installer-hooks.nsh` tells new users that the app offers to install it on
  first start. Upgrades and silent installs (`/S`) skip the message.
- **Upgrading** over an installed version is preselected as an in-place upgrade ("Do not uninstall"). It
  closes a running `CastApp.exe` (after asking) or `cast.exe`, and keeps the shortcuts and "start with
  Windows". Choosing "Uninstall before installing" keeps them too.
- **WebView2** (part of Windows 11 and most Windows 10 PCs) is installed if missing. Its small
  installer is included, but it downloads the rest, so that case needs internet.
- **Uninstall** removes the program folder, the shortcuts and the "start with Windows" entry. It
  never touches `%APPDATA%\Cast`
  (presets and mic profiles). Tauri's optional "delete app data" box only covers folders named
  after the bundle identifier (`app.cast.mic`), not that one. To remove everything, delete
  `%APPDATA%\Cast` by hand.
- **Tested on every run:** the **Test installer** step (`.github/release/test-installer.ps1`) clicks
  through the real setup on the CI runner: first install and first start, upgrade while Cast runs,
  uninstall-first upgrade, a missing model, uninstall, install as a standard user, and install
  without WebView2. If a check fails, no draft is created. Its screenshots are the run's
  `installer-test-screenshots` artifact.
- Everything is built with the C runtime linked in, so a clean Windows needs no Visual C++
  redistributable.
- The step lists the installer's contents with 7-Zip in the log.
- **Signing:** `release.yml` signs the exes and the installer only if signing secrets are set
  ([SIGNING.md](SIGNING.md)). Without them (today) everything is unsigned: Windows SmartScreen shows
  "Windows protected your PC" and users choose More info > Run anyway. The release notes say
  which.

## Updates

Publishing a release is what tells people: an installed Cast asks GitHub for the latest published release when
its window opens, and **Update now** downloads its setup and `.sig` file. Cast opens the setup only if it was
signed with the update key for that exact version (`crates/cast-app/src/updates.rs`).

- The public half is `crates/cast-app/update-key.pub`. The secret half stays on the maintainer's PC, never on GitHub,
  so access to the repository alone can't make an update that Cast accepts. Keep a copy offline.
- **If the secret key is lost,** installed copies can't update themselves any more: people have to download the
  next version by hand. **If it leaks,** make a new pair and release at once.
- It is not a Windows code-signing certificate, so SmartScreen still warns about the first download.
- People who use the zip get a link instead of the button.

## What's in the zip

- `CastApp.exe` (the app) and `cast.exe` (the command line). Windows ignores case in file names,
  so the app can't be called `Cast.exe` next to `cast.exe`.
- `models\` with the model files and `models\README.md`.
- `README.md` and `docs\VBCABLE.md`.
- `THIRD_PARTY_LICENSES.txt`, written by `.github/release/notices.ps1`. It covers:
  - the models table from `models/README.md`;
  - every Rust crate linked into the two exes, from `cargo metadata`, with each crate's own license
    files;
  - the JavaScript bundled into the UI;
  - the fonts bundled into the UI: the script picks up any font under `ui/src` and fails the build if
    there is no OFL or LICENSE file next to it.

  Packages that ship no license file get the standard text of their stated license from
  `.github/release/licenses/`. If one is missing there, the log shows a warning naming it.

## Before the first public release

- Read `TERMS.md` and `PRIVACY.md` once more, ideally with a lawyer. When people have to agree again,
  change the version in both files and in `crates/cast-app/src/terms.rs`.

## Next steps (not built yet)

- **Code signing:** the workflow is ready; get a certificate and add the secrets
  ([SIGNING.md](SIGNING.md)). The own "Cast Mic" driver needs Microsoft attestation signing on top
  ([DRIVER.md](DRIVER.md)).
- **VB-CABLE in the installer:** only with written permission from VB-Audio and their confirmed
  silent-install switches.
