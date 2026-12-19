# Color Grade

## Build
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
Open a project folder on startup (skip the Project Manager):
```bash
cargo run -- /path/to/project
```
Run `cargo run -- --help` for all options.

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