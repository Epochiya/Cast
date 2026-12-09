# Releasing Cast

`.github/workflows/release.yml` builds the Windows package and attaches it to a **draft** GitHub
Release. It never publishes anything: you publish by hand.

## Cut a release

1. Pick the version, e.g. `0.2.0`, and set it in:
   - `Cargo.toml` (`[workspace.package] version`)
   - `crates/cast-app/tauri.conf.json` (`"version"`)
   - optionally `ui/package.json` (`"version"`)
2. Commit through a normal PR and merge it into `main`.
3. Tag the merged commit on `main` and push the tag:
   ```powershell
   git tag v0.2.0
   git push origin v0.2.0
   ```
   The workflow fails if the tag doesn't match `Cargo.toml` and `tauri.conf.json`.
4. Wait for the **release** workflow to finish (Actions tab, about 20 minutes).
5. Open the repository's Releases page and check the draft:
   - it has `Cast-0.2.0-windows-x64.zip` and `SHA256SUMS.txt`;
   - the zip unzips to `Cast.exe`, `cast-cli.exe`, `models\`, `README.md`, `docs\VBCABLE.md` and
     `THIRD-PARTY-NOTICES.txt`;
   - `cast-cli.exe doctor` and `Cast.exe` run on a test PC.
6. Edit the notes if needed, then click **Publish release**.

A manual run (Actions > release > Run workflow) builds version `0.0.0-dev+<short sha>` as a
draft pre-release tagged `v0.0.0-dev-<sha>`. Delete the draft when you're done with it.

## What's in the zip

- `Cast.exe` (the app) and `cast-cli.exe` (the command line). Windows ignores case in file names,
  so the CLI can't also be called `cast.exe` next to `Cast.exe`.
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

- **Choose a license** for Cast and add a `LICENSE` file.

## Next steps (not built yet)

- **Installer:** turn on Tauri's bundler (`bundle.active`, NSIS target) for a `Cast-setup.exe` with
  Start-menu entry and uninstaller.
- **VB-CABLE in the installer:** only after VB-Audio replies to the permission email in
  `docs/VBCABLE.md`, and with their confirmed silent-install switches.
- **Code signing:** sign `Cast.exe`, `cast-cli.exe` and the installer so SmartScreen doesn't warn.
  Azure Artifact Signing or an OV/EV certificate works for apps. The own "Cast Mic" driver needs
  Microsoft attestation signing (`docs/DRIVER.md`).
- **Updater:** the Tauri updater plugin, with a signing key and an update manifest attached to
  each release.
