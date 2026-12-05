# Color Grade

## Build
1. init submodules
    ```bash
    git submoudule update --init --recursive
    ```
2. build app
    ```bash
    cargo build
    ```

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
