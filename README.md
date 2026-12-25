# Color Grade

## Build

Use the nightly toolchain pinned in `rust-toolchain.toml`.

1. Install [just](https://github.com/casey/just).
    ```bash
    cargo install just
    ```

2. Initialize submodules and install the UI icon package.
    ```bash
    just setup
    ```

3. Build the app.
    ```bash
    cargo build
    ```

To remove the build artifacts and the UI icon package's dependencies, run `just clean`.

## Run

**NOTE: Do not use `cargo run` to test the program, since it uses system dir to save log and global store in default.**

- Run executable:
    ```bash
    just run
    ```
- Open a project folder on startup (skip the Project Manager):
    ```bash
    just run -- /path/to/project
    ```
- Use `just run --release` to run the Release build.
- Use `just run-fast` to build with mold and run the `fast` profile.
- Put application options after `--`, for example `just run -- --help`.

## Package for macOS (Experimental)

After `just setup`, run these commands on macOS:

```bash
cargo install cargo-bundle
just package-macos
```

## Debug UI

If you want to adjust and debug UI, you can active hot reload feature from GPUI based on dioxus.

1. Install dioxus-cli
    ```bash
    cargo install dioxus
    ```
2. Active dx server
    ```bash
    just watch
    ```
