# Color Grade

## Build
1. Initialize submodules.
    ```bash
    git submodule update --init --recursive
    ```
2. Install the UI icon package.
    ```bash
    npm ci --prefix src/ui/assets/icon
    ```
3. Build the app.
    ```bash
    cargo build
    ```

## Run
Open a project folder on startup (skip the Project Manager):
```bash
cargo run -- /path/to/project
```
A non-folder path is rejected at startup.
Run `cargo run -- --help` for all options.

## Debug UI (Optional)
We have configured bacon to make UI debugging cycle more convenient.

1. Install bacon
    ```bash
    cargo install bacon
    ```

2. Start watch task
    ```bash
    bacon
    ```

3. Then the binary will be automatically rebuild background when you saving files. Run `cargo run` when you want to preview UI.
