[private]
list:
    @just --list

# Init git submodule and npm dev dependencies
setup:
    git submodule update --init --recursive
    npm --prefix crates/color-grade-ui/src/assets/icon ci

# Clean all cached data.
clean:
    npm --prefix crates/color-grade-ui/src/assets/icon run clean
    cargo clean

# Use bacon to watch workspace changed. This can reduce rebuild time.
watch:
    bacon

# Warm up cargo cache after a clean
warmup:
    cargo build && cargo build --release
