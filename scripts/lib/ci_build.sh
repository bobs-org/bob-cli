# bash 3.2-safe loader for scripts/lib/ci_build: Mac builds that CI made from master.
# Sourced by the justfile `install` recipe and by scripts/install_all.

_ci_build_lib_dir="$(CDPATH= cd "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

# Find Python 3.9+ with xz support. BOB_INSTALL_UI=0 turns off the display, not
# downloads, so this does not go through install_ui_python.
_ci_build_python() {
  local cand resolved
  for cand in "${BOB_INSTALL_UI_PYTHON:-}" python3 python; do
    [[ -n "$cand" ]] || continue
    resolved="$(command -v "$cand" 2>/dev/null)" || continue
    if "$resolved" -c 'import lzma, sys; sys.exit(sys.version_info < (3, 9))' \
        >/dev/null 2>&1; then
      printf '%s\n' "$resolved"
      return 0
    fi
  done
  return 1
}

ci_build() {
  local python
  python="$(_ci_build_python)" || return 1
  "$python" -B "$_ci_build_lib_dir/ci_build" "$@"
}

# Print `ci` or `source` for the checkout at $1 without using the network.
# Explains an unexpected compile on stderr. Returns 2 for a bad BOB_INSTALL_FROM.
ci_build_mode() {
  local from="${BOB_INSTALL_FROM:-}"
  case "$from" in
    ''|ci|source) ;;
    *)
      printf 'BOB_INSTALL_FROM must be ci or source, not %s\n' "$from" >&2
      return 2
      ;;
  esac
  if [[ "$(uname -s)" != Darwin || "$(uname -m)" != arm64 ]]; then
    if [[ "$from" == ci ]]; then
      printf 'BOB_INSTALL_FROM=ci needs an Apple silicon Mac; CI builds bob for nothing else\n' >&2
      return 2
    fi
    printf 'source\n'
    return 0
  fi
  if [[ "$from" == source || -n "${BOB_INSTALL_PROFILE:-}" ]]; then
    printf 'source\n'
    return 0
  fi
  if ! _ci_build_python >/dev/null; then
    printf '  – compiling here: downloading a Mac build needs Python 3.9 or newer\n' >&2
    printf 'source\n'
    return 0
  fi
  ci_build mode --repo "$1"
}

# Print one field of the result file that `ci_build install` wrote.
ci_build_result() {
  local wanted="$1" path="$2" key value
  [[ -f "$path" ]] || return 0
  while IFS='=' read -r key value; do
    if [[ "$key" == "$wanted" ]]; then
      printf '%s' "$value"
      return 0
    fi
  done <"$path"
}

# True when only --force lets Cargo replace files that a CI build put in $1.
ci_build_needs_force() {
  [[ -f "$1/.bob-ci-build.json" ]] || return 1
  ci_build force --root "$1"
}

# Cargo owns the files again, so the CI receipt no longer describes them.
ci_build_forget() {
  rm -f "$1/.bob-ci-build.json"
}
