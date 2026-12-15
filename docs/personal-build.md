# Personal Mac builds

## Local personal candidate

On an Apple Silicon Mac with full Xcode, its Metal toolchain, Rust from `rust-toolchain.toml` and Node 24, build the
GPUI personal app from a clean checkout:

```bash
bash scripts/personal/build-personal.sh /absolute/new/output/folder 1007
```

It downloads the exact published engine for the checkout into the output folder, refuses a missing engine row or
changed engine inputs, builds the release app, and applies the personal identity and update settings. It never signs
with the personal certificate, launches the app or reads browser data. Signing needs the private material described
in [Ardia Personal](personal-browser.md) and `SPARKLE_BIN` set to the tools `fetch-sparkle.sh` unpacks.

`scripts/personal/launch-gpui-kimchi.sh --help` describes the separate development copy, which uses its own data
folder and test credential storage.
