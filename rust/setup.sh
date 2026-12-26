#!/usr/bin/env bash
# Caius toolchain setup.
#
# Run with:  source setup.sh
# so the PATH change stays in your current shell.
#
# This installs Rust (the compiler, cargo, rustfmt and clippy) from one of two
# sources, whichever your network allows:
#   1. conda-forge (micromamba)  -- the spec's preferred source
#   2. rustup                     -- universal fallback
#
# Neither source ships telemetry. After this script finishes, `cargo` is on PATH.
set -euo pipefail

NEED_RUST=1
if command -v cargo >/dev/null 2>&1; then
  echo "Rust already on PATH: $(cargo --version)"
  NEED_RUST=0
fi

if [ "$NEED_RUST" -eq 1 ]; then
  # --- Option 1: conda-forge micromamba -------------------------------------
  if [ -z "${CAIUS_NO_CONDA:-}" ]; then
    echo "Trying conda-forge (micromamba)..."
    if curl -sSL https://conda.anaconda.org/conda-forge/linux-64/micromamba-2.3.2-0.tar.bz2 -o /tmp/mm.tar.bz2 2>/dev/null; then
      mkdir -p /tmp/mm && tar -xjf /tmp/mm.tar.bz2 -C /tmp/mm bin/micromamba
      /tmp/mm/bin/micromamba create -y -r "$HOME/mm-root" -p "$HOME/rust-env" -c conda-forge rust gcc_linux-64
      export PATH="$HOME/rust-env/bin:$PATH"
      echo "Rust from conda-forge: $(cargo --version)"
      NEED_RUST=0
    else
      echo "conda-forge unreachable; falling back to rustup."
    fi
  fi

  # --- Option 2: rustup ------------------------------------------------------
  if [ "$NEED_RUST" -eq 1 ]; then
    if command -v rustup >/dev/null 2>&1; then
      rustup toolchain install stable --profile minimal
      rustup component add rustfmt clippy
    else
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --component rustfmt clippy
      export PATH="$HOME/.cargo/bin:$PATH"
    fi
    echo "Rust from rustup: $(cargo --version)"
  fi
fi

# If linking against the system C toolchain fails, point cargo at a known gcc:
#   export RUSTFLAGS="-C link-arg=-fuse-ld=/path/to/ld"

echo "Setup complete. Run: cargo build --workspace"
