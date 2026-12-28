# Contributing

Bug reports, ideas and pull requests are welcome.

- **Bugs:** open an issue with your Windows version, your mic, and what `cast.exe doctor` prints. Read it first and
  remove anything you'd rather not share, such as device names.
- **Code:** build steps are in the [README](README.md#build-it). Before a pull request, run
  `cargo test --workspace --release` and `cargo clippy --workspace --all-targets`.
- **Sound changes:** say what you listened to, and add `cast bench` numbers if you can.
- **Live audio code** must not allocate, lock or wait on the audio threads.
- **New dependencies and models** need a license that allows free redistribution.

By contributing you agree that your work is licensed under the [Apache License 2.0](LICENSE).
