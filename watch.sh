#!/bin/bash

# Ensure cargo watch is installed
if ! command -v cargo-watch &> /dev/null; then
    echo "cargo-watch is not installed. Please install it first."
    exit 1
fi

# Run cargo watch to monitor the content directory and execute `cargo run` on change
watch_args=()
for path in content templates static src config.toml; do
    if [ -e "$path" ]; then
        watch_args+=(-w "$path")
    fi
done
cargo watch "${watch_args[@]}" -x 'run --release'
