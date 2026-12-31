#!/usr/bin/env bash
set -euo pipefail

export PATH="/opt/homebrew/bin:$PATH"

if [[ $# -lt 1 ]]; then
  echo "Usage: $0 <version> [--universal] [--draft] [--existing-tag]"
  echo "Example: $0 0.1.0"
  echo "         $0 0.1.0 --universal --draft"
  echo "         $0 0.1.0 --existing-tag"
  exit 1
fi

VERSION="${1#v}"
UNIVERSAL=false
DRAFT_FLAG=""
EXISTING_TAG=false

shift
for arg in "$@"; do
  case "$arg" in
    --universal) UNIVERSAL=true ;;
    --draft) DRAFT_FLAG="--draft" ;;
    --existing-tag) EXISTING_TAG=true ;;
    *)
      echo "Unknown option: $arg"
      exit 1
      ;;
  esac
done

TAG="v${VERSION}"
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Checking prerequisites..."
if ! command -v gh >/dev/null 2>&1; then
  echo "Error: GitHub CLI (gh) not found. Install with: brew install gh"
  exit 1
fi

if ! gh auth status >/dev/null 2>&1; then
  echo "Error: gh is not authenticated. Run: gh auth login"
  exit 1
fi

if git rev-parse "$TAG" >/dev/null 2>&1; then
  if [[ "$EXISTING_TAG" != true ]]; then
    echo "Error: Git tag '$TAG' already exists. Pass --existing-tag to build & upload for it."
    exit 1
  fi
elif [[ "$EXISTING_TAG" == true ]]; then
  echo "Error: --existing-tag was passed, but tag '$TAG' does not exist locally."
  exit 1
fi

if [[ -n "$(git status --porcelain)" ]]; then
  echo "Error: Working tree is not clean. Commit or stash your changes first."
  exit 1
fi

if [[ "$UNIVERSAL" == true ]]; then
  if ! rustup target list --installed | grep -q "x86_64-apple-darwin"; then
    echo "==> Installing x86_64-apple-darwin Rust target..."
    rustup target add x86_64-apple-darwin
  fi
fi

if [[ "$EXISTING_TAG" != true ]]; then
  echo "==> Updating version to $VERSION..."
  node -e '
const fs = require("fs");
const version = process.argv[1];

const pkg = JSON.parse(fs.readFileSync("package.json", "utf8"));
pkg.version = version;
fs.writeFileSync("package.json", JSON.stringify(pkg, null, 2) + "\n");

const tauriConfPath = "src-tauri/tauri.conf.json";
const tauriConf = JSON.parse(fs.readFileSync(tauriConfPath, "utf8"));
tauriConf.version = version;
fs.writeFileSync(tauriConfPath, JSON.stringify(tauriConf, null, 2) + "\n");

const cargoPath = "src-tauri/Cargo.toml";
let cargo = fs.readFileSync(cargoPath, "utf8");
cargo = cargo.replace(/^version = ".*"$/m, `version = "${version}"`);
fs.writeFileSync(cargoPath, cargo);
' "$VERSION"
fi

echo "==> Running Rust tests..."
cargo test --manifest-path src-tauri/Cargo.toml --offline

echo "==> Building Tauri app for macOS..."
if [[ "$UNIVERSAL" == true ]]; then
  npm run tauri build -- --target universal-apple-darwin
  BUNDLE_DIR="src-tauri/target/universal-apple-darwin/release/bundle"
else
  npm run tauri build
  BUNDLE_DIR="src-tauri/target/release/bundle"
fi

DMG_FILE="$(find "$BUNDLE_DIR/dmg" -maxdepth 1 -name '*.dmg' | head -n 1 || true)"
if [[ -z "$DMG_FILE" ]]; then
  echo "Error: No .dmg file found in $BUNDLE_DIR/dmg"
  exit 1
fi

if [[ "$EXISTING_TAG" != true ]]; then
  echo "==> Committing version bump & creating tag $TAG..."
  git add package.json src-tauri/tauri.conf.json src-tauri/Cargo.toml
  if ! git diff --cached --quiet; then
    git commit -m "chore(release): $TAG"
  fi
  git tag "$TAG"
fi

echo "==> Pushing branch and tag $TAG to origin..."
CURRENT_BRANCH="$(git rev-parse --abbrev-ref HEAD)"
git push origin "$CURRENT_BRANCH"
git push origin "$TAG"

if gh release view "$TAG" >/dev/null 2>&1; then
  echo "==> Release $TAG already exists, uploading $(basename "$DMG_FILE")..."
  gh release upload "$TAG" "$DMG_FILE" --clobber
else
  echo "==> Creating GitHub Release $TAG and uploading $(basename "$DMG_FILE")..."
  gh release create "$TAG" "$DMG_FILE" \
    $DRAFT_FLAG \
    --title "SSH Tunnel $TAG" \
    --notes "Release $TAG (built locally on macOS)."
fi

echo "Done! Release $TAG published with $(basename "$DMG_FILE")."
