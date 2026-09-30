[private]
list:
    just --list

# Build the debug binary in target/debug/.
build:
    cargo build --locked

# Run the unit and integration tests.
test:
    cargo test --locked

# Build and install the release binary with Cargo.
install:
    cargo install --path . --locked

# Lint the source code
lint:
    cargo fmt --check
    cargo clippy --all-targets --locked -- --deny warnings

# Update Cargo.lock with the newest versions
update-deps:
    cargo update
