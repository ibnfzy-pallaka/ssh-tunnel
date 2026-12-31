#!/usr/bin/env bash
set -euo pipefail

export PATH="/opt/homebrew/bin:$PATH"

UNIVERSAL=false
SKIP_TESTS=false
DEBUG_FLAG=""

for arg in "$@"; do
  case "$arg" in
    --universal) UNIVERSAL=true ;;
    --skip-tests) SKIP_TESTS=true ;;
    --debug) DEBUG_FLAG="--debug" ;;
    -h|--help)
      echo "Usage: $0 [--universal] [--skip-tests] [--debug]"
      echo "  --universal   Build macOS Universal binary (aarch64 + x86_64)"
      echo "  --skip-tests  Skip Rust unit tests before building"
      echo "  --debug       Build debug bundle instead of release"
      exit 0
      ;;
    *)
      echo "Unknown option: $arg"
      exit 1
      ;;
  esac
done

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

if ! command -v node >/dev/null 2>&1 || ! command -v npm >/dev/null 2>&1; then
  echo "Error: Node.js / npm not found in PATH."
  exit 1
fi

if ! command -v cargo >/dev/null 2>&1; then
  echo "Error: Rust / cargo not found in PATH."
  exit 1
fi

if [[ ! -d node_modules ]]; then
  echo "==> Installing frontend dependencies..."
  npm install
fi

if [[ "$SKIP_TESTS" != true ]]; then
  echo "==> Running Rust unit tests..."
  cargo test --manifest-path src-tauri/Cargo.toml
fi

TAURI_ARGS=()
if [[ -n "$DEBUG_FLAG" ]]; then
  TAURI_ARGS+=("$DEBUG_FLAG")
fi

if [[ "$UNIVERSAL" == true ]]; then
  if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "Error: --universal is only supported on macOS."
    exit 1
  fi
  for target in aarch64-apple-darwin x86_64-apple-darwin; do
    if ! rustup target list --installed | grep -q "$target"; then
      echo "==> Adding Rust target: $target..."
      rustup target add "$target"
    fi
  done
  TAURI_ARGS+=(--target universal-apple-darwin)
fi

echo "==> Building SSH Tunnel..."
if [[ ${#TAURI_ARGS[@]} -gt 0 ]]; then
  npm run tauri build -- "${TAURI_ARGS[@]}"
else
  npm run tauri build
fi

if [[ "$UNIVERSAL" == true ]]; then
  BUNDLE_DIR="src-tauri/target/universal-apple-darwin/release/bundle"
elif [[ -n "$DEBUG_FLAG" ]]; then
  BUNDLE_DIR="src-tauri/target/debug/bundle"
else
  BUNDLE_DIR="src-tauri/target/release/bundle"
fi

echo ""
echo "Build complete! Bundle output: $BUNDLE_DIR"
