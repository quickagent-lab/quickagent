#!/usr/bin/env bash
# Native Linux -> Windows x64 cross-compilation & portable packager for QuickAgent (`desktop-iced`)
# using `cargo-xwin` + `clang-cl` + `lld-link` + `llvm-rc`.
#
# Builds the exact same native MSVC binary (`x86_64-pc-windows-msvc`) as Windows 11,
# at full host CPU speed, so the Windows VM is only needed for runtime verification
# (and optional 5-second Inno Setup wrapping).
#
# Produces in `$OUT_DIR`:
#   1. QuickAgent-<ver>-Windows-x64-portable/     (ready to run directly in Windows)
#   2. QuickAgent-<ver>-Windows-x64-portable.zip  (green portable ZIP package)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$REPO_ROOT/Cargo.toml" | head -n 1)}"
VERSION="${VERSION:-0.2.8}"

# Default output directly to the Win11 VM shared folder when present, else `dist/`.
if [[ -z "${OUT_DIR:-}" ]]; then
  if [[ -d "/home/goodtime/win11_data/shared/quickagent-win-out" ]]; then
    OUT_DIR="/home/goodtime/win11_data/shared/quickagent-win-out"
  else
    OUT_DIR="$REPO_ROOT/dist"
  fi
fi

# Put cross-compile target & xwin SDK cache on spacious `/home/goodtime/data` when writable
# so `/` stays well above 20 GB free.
if [[ -z "${TARGET_ROOT:-}" ]]; then
  if [[ -d "/home/goodtime/data" && -w "/home/goodtime/data" ]]; then
    TARGET_ROOT="/home/goodtime/data/quickagent-xwin-target"
  else
    TARGET_ROOT="$REPO_ROOT/target/xwin-target"
  fi
fi

if [[ -z "${XWIN_CACHE_DIR:-}" ]]; then
  if [[ -d "/home/goodtime/data" && -w "/home/goodtime/data" ]]; then
    XWIN_CACHE_DIR="/home/goodtime/data/xwin-cache"
  else
    XWIN_CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/cargo-xwin"
  fi
fi

INTERNAL_DAILY_REPORT="${INTERNAL_DAILY_REPORT:-0}"
ENABLE_SMART_SEARCH="${ENABLE_SMART_SEARCH:-0}"
ENABLE_MEDICAL="${ENABLE_MEDICAL:-0}"
FAST_MODE="${FAST_MODE:-0}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --internal-daily-report) INTERNAL_DAILY_REPORT=1; shift ;;
    --smart-search) ENABLE_SMART_SEARCH=1; shift ;;
    --medical) ENABLE_MEDICAL=1; shift ;;
    --fast) FAST_MODE=1; shift ;;
    --out-dir)
      [[ $# -ge 2 ]] || { echo "ERROR: --out-dir requires a path" >&2; exit 2; }
      OUT_DIR="$2"; shift 2 ;;
    --target-root)
      [[ $# -ge 2 ]] || { echo "ERROR: --target-root requires a path" >&2; exit 2; }
      TARGET_ROOT="$2"; shift 2 ;;
    --xwin-cache)
      [[ $# -ge 2 ]] || { echo "ERROR: --xwin-cache requires a path" >&2; exit 2; }
      XWIN_CACHE_DIR="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,12p' "$0"
      echo "Flags: --fast --medical --smart-search --internal-daily-report --out-dir <dir> --target-root <dir> --xwin-cache <dir>"
      exit 0 ;;
    *)
      echo "ERROR: Unknown argument: $1" >&2
      exit 2 ;;
  esac
done

TARGET_TRIPLE="x86_64-pc-windows-msvc"

step() {
  printf '\n==> %s\n' "$1"
}

for cmd in cargo clang-cl lld-link llvm-lib python3 rsync; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "ERROR: Missing prerequisite '$cmd'. Install with: sudo apt install -y clang lld llvm" >&2
    exit 1
  fi
done

if ! cargo xwin --version >/dev/null 2>&1; then
  echo "ERROR: cargo-xwin is not installed. Run: cargo install --locked cargo-xwin" >&2
  exit 1
fi

if ! rustup target list --installed | grep -qx "$TARGET_TRIPLE"; then
  echo "ERROR: Rust target '$TARGET_TRIPLE' is not installed. Run: rustup target add $TARGET_TRIPLE" >&2
  exit 1
fi

HC_MODELS_DIR="${HC_MODELS_DIR:-$REPO_ROOT/models/hermitcrab}"
if [[ "$ENABLE_SMART_SEARCH" == "1" && ! -d "$HC_MODELS_DIR" ]]; then
  echo "ERROR: HermitCrab model weights directory not found: $HC_MODELS_DIR" >&2
  exit 1
fi

mkdir -p "$OUT_DIR" "$TARGET_ROOT/iced" "$TARGET_ROOT/office" "$XWIN_CACHE_DIR"
export XWIN_CACHE_DIR
export XWIN_ARCH="x86_64"

COMMON_EXTRA=()
if [[ "$FAST_MODE" == "1" ]]; then
  COMMON_EXTRA+=(--config profile.release.lto=false)
fi

ICED_FEATURES=()
if [[ "$INTERNAL_DAILY_REPORT" == "1" ]]; then
  ICED_FEATURES+=(internal-daily-report)
fi
if [[ "$ENABLE_SMART_SEARCH" == "1" ]]; then
  ICED_FEATURES+=(experimental-smart-search)
fi
if [[ "$ENABLE_MEDICAL" == "1" ]]; then
  ICED_FEATURES+=(builtin-medical)
fi

ICED_CARGO_FEATURES=()
if [[ ${#ICED_FEATURES[@]} -gt 0 ]]; then
  FEAT_CSV="$(IFS=,; echo "${ICED_FEATURES[*]}")"
  ICED_CARGO_FEATURES+=(--features "$FEAT_CSV")
  step "Cross-compiling quickagent-iced.exe ($TARGET_TRIPLE, features: $FEAT_CSV)"
else
  step "Cross-compiling quickagent-iced.exe ($TARGET_TRIPLE)"
fi

CARGO_TARGET_DIR="$TARGET_ROOT/iced" \
  cargo xwin build --release --target "$TARGET_TRIPLE" \
  --manifest-path "$REPO_ROOT/desktop-iced/Cargo.toml" \
  --bin quickagent-iced \
  "${ICED_CARGO_FEATURES[@]}" \
  "${COMMON_EXTRA[@]}"

step "Cross-compiling bundled Office plugin services ($TARGET_TRIPLE)"
CARGO_TARGET_DIR="$TARGET_ROOT/office" \
  cargo xwin build --release --target "$TARGET_TRIPLE" \
  --manifest-path "$REPO_ROOT/office/Cargo.toml" \
  --bin db-server \
  --bin excel-server \
  --bin word-server \
  --bin pdf-server \
  --bin ppt-server \
  --bin ppt-font-server \
  "${COMMON_EXTRA[@]}"

MAIN_BIN="$TARGET_ROOT/iced/$TARGET_TRIPLE/release/quickagent-iced.exe"
if [[ ! -f "$MAIN_BIN" ]]; then
  echo "ERROR: Expected Windows binary not found: $MAIN_BIN" >&2
  exit 1
fi

STAGE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/quickagent-win-xwin.XXXXXX")"
trap 'rm -rf "$STAGE_ROOT"' EXIT
STAGE_DIR="$STAGE_ROOT/stage"
mkdir -p "$STAGE_DIR"

step "Staging clean Windows runtime bundle ($STAGE_DIR)"
cp -p "$MAIN_BIN" "$STAGE_DIR/quickagent-iced.exe"

# Copy only runtime built-in plugin manifests/skills/schemas (never leak .rs sources;
# exclude daily_report, smart_search, and medical unless explicitly enabled)
while IFS= read -r -d '' src_file; do
  rel="${src_file#"$REPO_ROOT"/}"
  if [[ "$INTERNAL_DAILY_REPORT" != "1" && "$rel" == src/server/builtin_plugins/daily_report/* ]]; then
    continue
  fi
  if [[ "$ENABLE_SMART_SEARCH" != "1" && "$rel" == src/server/builtin_plugins/smart_search/* ]]; then
    continue
  fi
  if [[ "$ENABLE_MEDICAL" != "1" && "$rel" == src/server/builtin_plugins/medical/* ]]; then
    continue
  fi
  mkdir -p "$STAGE_DIR/$(dirname "$rel")"
  cp -p "$src_file" "$STAGE_DIR/$rel"
done < <(find "$REPO_ROOT/src/server/builtin_plugins" -type f \( -name '*.json' -o -name '*.md' -o -name '*.sql' \) -print0)

# Stage all 6 bundled Office plugins + cross-compiled Windows .exe services
if [[ -d "$REPO_ROOT/bundled_plugins" ]]; then
  mkdir -p "$STAGE_DIR/bundled_plugins"
  rsync -a --exclude='bin/' "$REPO_ROOT/bundled_plugins/" "$STAGE_DIR/bundled_plugins/"

  PLUGIN_BINS=(
    "db:db-server.exe"
    "excel:excel-server.exe"
    "word:word-server.exe"
    "pdf:pdf-server.exe"
    "ppt:ppt-server.exe"
    "ppt:ppt-font-server.exe"
  )
  for entry in "${PLUGIN_BINS[@]}"; do
    plugin="${entry%%:*}"
    bin_name="${entry#*:}"
    src_bin="$TARGET_ROOT/office/$TARGET_TRIPLE/release/$bin_name"
    if [[ ! -f "$src_bin" ]]; then
      echo "ERROR: Expected plugin service binary not found: $src_bin" >&2
      exit 1
    fi
    mkdir -p "$STAGE_DIR/bundled_plugins/$plugin/bin"
    cp -p "$src_bin" "$STAGE_DIR/bundled_plugins/$plugin/bin/$bin_name"
  done
fi

# Stage HermitCrab weights when `--smart-search` is enabled
if [[ "$ENABLE_SMART_SEARCH" == "1" && -d "$HC_MODELS_DIR" ]]; then
  step "Staging HermitCrab Smart-RAG weights (HCE1 + HCOM1)"
  mkdir -p "$STAGE_DIR/models/hermitcrab"
  shopt -s nullglob
  for wf in "$HC_MODELS_DIR"/*.hce1 "$HC_MODELS_DIR"/*.hcom1; do
    cp -p "$wf" "$STAGE_DIR/models/hermitcrab/$(basename "$wf")"
  done
  shopt -u nullglob
fi

# Stage Antigravity / MCP control bridge
if [[ -f "$REPO_ROOT/scripts/quickagent_mcp.py" ]]; then
  mkdir -p "$STAGE_DIR/mcp"
  cp -p "$REPO_ROOT/scripts/quickagent_mcp.py" "$STAGE_DIR/mcp/quickagent_mcp.py"
  if [[ -f "$REPO_ROOT/.agents/skills/quickagent-control/SKILL.md" ]]; then
    cp -p "$REPO_ROOT/.agents/skills/quickagent-control/SKILL.md" "$STAGE_DIR/mcp/SKILL.md"
  fi
  if [[ -f "$REPO_ROOT/scripts/quickagent_mcp_README.md" ]]; then
    cp -p "$REPO_ROOT/scripts/quickagent_mcp_README.md" "$STAGE_DIR/mcp/README.md"
  fi
fi

# Stage optional FBNeo Windows x64 libretro core if present
FBNEO_CORE_SRC=""
for cand in \
  "$REPO_ROOT/cores/windows-x64/fbneo_libretro.dll" \
  "$REPO_ROOT/cores/fbneo_libretro.dll" \
  "${HOME:-}/.quickagent/cores/fbneo_libretro.dll"; do
  if [[ -f "$cand" ]]; then
    FBNEO_CORE_SRC="$cand"
    break
  fi
done
if [[ -n "$FBNEO_CORE_SRC" ]]; then
  step "Staging FBNeo Windows x64 arcade core ($FBNEO_CORE_SRC)"
  mkdir -p "$STAGE_DIR/cores"
  cp -p "$FBNEO_CORE_SRC" "$STAGE_DIR/cores/fbneo_libretro.dll"
  cp -p "$REPO_ROOT"/cores/{FBNeo-LICENSE.txt,MAME-LICENSE.txt,README.md} "$STAGE_DIR/cores/"
fi

step "Creating Windows portable directory & ZIP archive"
PORTABLE_DIR="$OUT_DIR/QuickAgent-$VERSION-Windows-x64-portable"
rm -rf "$PORTABLE_DIR"
cp -a "$STAGE_DIR" "$PORTABLE_DIR"

LOCAL_ZIP="$STAGE_ROOT/QuickAgent-$VERSION-Windows-x64-portable.zip"
python3 - "$STAGE_DIR" "$LOCAL_ZIP" <<'PY'
import os, sys, zipfile

stage_dir, out_zip = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(out_zip, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
    for root, _, files in os.walk(stage_dir):
        for fname in sorted(files):
            full = os.path.join(root, fname)
            rel = os.path.relpath(full, stage_dir).replace(os.sep, "/")
            zf.write(full, rel)
PY

ZIP_PATH="$OUT_DIR/QuickAgent-$VERSION-Windows-x64-portable.zip"
rm -f "$ZIP_PATH"
cp -p "$LOCAL_ZIP" "$ZIP_PATH"

step "Done! Cross-compiled Windows artifacts in: $OUT_DIR"
ls -lh "$ZIP_PATH"
echo "Portable Dir: $PORTABLE_DIR"
echo
echo "Optional: to wrap into QuickAgent-Setup-$VERSION-x64.exe inside Windows VM (~5s, no Rust build):"
echo "  iscc.exe /DAppVersion=$VERSION /DStageDir=Z:\\quickagent-win-out\\QuickAgent-$VERSION-Windows-x64-portable /DOutputDir=Z:\\quickagent-win-out /DIconFile=Z:\\quickagent-win-src\\desktop-iced\\assets\\icons\\icon.ico Z:\\quickagent-win-src\\scripts\\quickagent-iced.iss"
