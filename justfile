[windows]
set shell := ["cmd.exe", "/C"]

_default:
    @echo "Color Grade development tools"
    @just --list -u

# Run the executable with log and store inside project root
[arg("release", long, value="--release")]
run release="" *args:
    cargo run {{ release }} -- {{ args }} --global-store ./global_store --log-dir ./log

# Build and run with the fast profile.
run-fast *args:
    cargo run --profile fast {{ if os() == "windows" {
        "--config \"profile.fast.rustflags=['-Zunstable-options','--jobs-frontend=8','-C','linker=mold-link.exe']\""
    } else {
        ""
    } }} -- --global-store ./global_store --log-dir ./log {{ trim_start_match(args, "-- ") }}

# Build an macOS app bundle.
[macos]
package-macos:
    cargo bundle --release --format osx

# Init git submodule and npm dev dependencies
setup:
    git submodule update --init --recursive
    npm --prefix crates/color-grade-ui/src/assets/icon ci

# Clean all cached data.
clean:
    npm --prefix crates/color-grade-ui/src/assets/icon run clean
    cargo clean

# Serve with dx hot reload. Extra arguments are forwarded to the app.
watch *args:
    # dx serve --hot-patch --features hot-reload --args {{ quote(args) }}
    # Disable hot patch since an issue upstream.
    # See https://github.com/DioxusLabs/dioxus/pull/5808.
    dx serve --features hot-reload --args {{ quote(args) }}

# Warm up cargo cache after a clean
warmup:
    cargo build && cargo build --release
