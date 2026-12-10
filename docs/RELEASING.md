# Releasing Cast

`.github/workflows/release.yml` builds the Windows installer and zip and attaches them to a
**draft** GitHub Release. It never publishes anything: you publish by hand.

## Cut a release

1. Pick the version, e.g. `0.2.0`, and set it in:
   - `Cargo.toml` (`[workspace.package] version`)
   - `crates/cast-app/tauri.conf.json` (`"version"`; the installer takes its version from here)
   - optionally `ui/package.json` (`"version"`)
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
     `THIRD-PARTY-NOTICES.txt`;
   - on a test PC: the installer runs without admin, "Cast" appears in the Start menu,
     `cast.exe doctor` (in the install folder) and the app work, and uninstalling removes it.
6. Edit the notes if needed, then click **Publish release**.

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
  `THIRD-PARTY-NOTICES.txt` to the resources.
- **What gets installed:** per user, no admin (`installMode: currentUser`), into
  `%LOCALAPPDATA%\Cast`:
  - `CastApp.exe` (the app, via `mainBinaryName`; the Start-menu shortcut is "Cast")
  - `cast.exe` (the CLI)
  - `models\` (model files and their README)
  - `docs\VBCABLE.md`, `README.md`, `THIRD-PARTY-NOTICES.txt`
  - the uninstaller

  The app finds its models next to its exe, as in the zip.
- **VB-CABLE is not bundled.** After the files are copied,
  `crates/cast-app/installer-hooks.nsh` explains that Cast needs VB-CABLE and offers to open its
  download page. Silent installs (`/S`) skip the question.
- **Uninstall** removes the program folder and the shortcut. It never touches `%APPDATA%\Cast`
  (presets and mic profiles). Tauri's optional "delete app data" box only covers folders named
  after the bundle identifier (`app.cast.mic`).
- The step lists the installer's contents with 7-Zip in the log.
- **Unsigned:** the installer and exes are not code-signed yet. Windows SmartScreen shows
  "Windows protected your PC" until they are; users choose More info > Run anyway. The release
  notes say so.

## What's in the zip

- `CastApp.exe` (the app) and `cast.exe` (the command line). Windows ignores case in file names,
  so the app can't be called `Cast.exe` next to `cast.exe`.
- `models\` with the model files and `models\README.md`.
- `README.md` and `docs\VBCABLE.md`.
- `THIRD-PARTY-NOTICES.txt`, written by `.github/release/notices.ps1`. It covers:
  - the models table from `models/README.md`;
  - every Rust crate linked into the two exes, from `cargo metadata`, with each crate's own license
    files;
  - the JavaScript bundled into the UI.

  No extra tool is needed. Crates that ship no license file are listed with their stated license.
  `cargo-about` could later add canonical license texts for those.

## Before the first public release

- **Choose a license** for Cast and add a `LICENSE` file. Tauri's `bundle.licenseFile` can then
  show it in the installer.

## Next steps (not built yet)

- **Code signing:** sign `CastApp.exe`, `cast.exe` and the installer so SmartScreen stops warning.
  Azure Artifact Signing or an OV/EV certificate works for apps; Tauri can sign during the build
  (`bundle.windows.signCommand`). The own "Cast Mic" driver needs Microsoft attestation signing
  (`docs/DRIVER.md`).
- **Updater:** the Tauri updater plugin, with `bundle.createUpdaterArtifacts`, an updater signing
  key kept as a repository secret, and an update manifest (`latest.json`) attached to each release.
- **VB-CABLE in the installer:** only after VB-Audio replies to the permission email in
  `docs/VBCABLE.md`, and with their confirmed silent-install switches.
