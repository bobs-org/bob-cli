set shell := ["bash", "-eu", "-o", "pipefail", "-c"]

# Horizontal rule drawn beneath each section title (single source for width/char).
rule := "────────────────────────────────────────────────"
rustc_gate := "-D unused -A unused_extern_crates -A unused_macro_rules -D private_interfaces"
# libtest threads per test binary for `just test` and `just check`:
# min(16, logical CPUs) unless the caller exports RUST_TEST_THREADS.
# Spawned `bob` children cap their own pools via BOB_MAX_THREADS (tests/).
test_threads := env("RUST_TEST_THREADS", if num_cpus() =~ '^([1-9]|1[0-5])$' { num_cpus() } else { "16" })
# Mechanical Clippy classes denied by just lint / just check on Linux and macOS.
# Advisory classes stay at their default levels; see docs/develop/ci.md.
clippy_gate := (
    "-D clippy::bind_instead_of_map "
    + "-D clippy::bool_assert_comparison "
    + "-D clippy::bool_comparison "
    + "-D clippy::chars_next_cmp "
    + "-D clippy::clone_on_copy "
    + "-D clippy::cmp_owned "
    + "-D clippy::collapsible_else_if "
    + "-D clippy::collapsible_if "
    + "-D clippy::collapsible_match "
    + "-D clippy::collapsible_str_replace "
    + "-D clippy::comparison_to_empty "
    + "-D clippy::derivable_impls "
    + "-D clippy::double_comparisons "
    + "-D clippy::explicit_auto_deref "
    + "-D clippy::extend_with_drain "
    + "-D clippy::filter_map_bool_then "
    + "-D clippy::for_kv_map "
    + "-D clippy::items_after_test_module "
    + "-D clippy::iter_cloned_collect "
    + "-D clippy::len_zero "
    + "-D clippy::let_and_return "
    + "-D clippy::manual_contains "
    + "-D clippy::manual_ignore_case_cmp "
    + "-D clippy::manual_is_multiple_of "
    + "-D clippy::manual_pattern_char_comparison "
    + "-D clippy::manual_range_patterns "
    + "-D clippy::manual_rem_euclid "
    + "-D clippy::manual_unwrap_or "
    + "-D clippy::map_identity "
    + "-D clippy::needless_as_bytes "
    + "-D clippy::needless_borrow "
    + "-D clippy::needless_borrows_for_generic_args "
    + "-D clippy::needless_option_as_deref "
    + "-D clippy::needless_return "
    + "-D clippy::op_ref "
    + "-D clippy::print_literal "
    + "-D clippy::question_mark "
    + "-D clippy::redundant_closure "
    + "-D clippy::single_char_add_str "
    + "-D clippy::single_element_loop "
    + "-D clippy::single_match "
    + "-D clippy::unnecessary_lazy_evaluations "
    + "-D clippy::unnecessary_map_or "
    + "-D clippy::unnecessary_to_owned "
    + "-D clippy::useless_concat "
    + "-D clippy::useless_conversion "
    + "-D clippy::useless_format "
    + "-D clippy::while_let_on_iterator"
)

all: fmt lint test
    @if [[ -t 1 ]]; then \
        printf '\n  \033[1;32m✓  ALL CHECKS PASSED\033[0m\n\n'; \
    else \
        printf '\n  ✓  ALL CHECKS PASSED\n\n'; \
    fi

fmt: (_banner "34" "🎨" "FORMAT")
    cargo fmt --all -- --check

lint: (_banner "33" "🔍" "LINT")
    cargo clippy --workspace --all-targets --all-features -- {{rustc_gate}} {{clippy_gate}}

test: (_banner "32" "🧪" "TEST")
    RUST_TEST_THREADS={{test_threads}} cargo test --workspace --no-fail-fast

# Canonical verification gate: formatting, lints, then every test binary
# (lib, all tests/* binaries, doctests) even when one binary fails.
# SASE agents run it as `sase tool run check`; see docs/develop/build.md.
check: (_require-tool-run "check") (_banner "32" "✅" "CHECK")
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --all-features -- {{rustc_gate}} {{clippy_gate}}
    RUST_TEST_THREADS={{test_threads}} cargo test --workspace --no-fail-fast

# Refuse a raw recipe run from a SASE agent; everyone else passes through.
_require-tool-run name:
    @tools/require_tool_run {{name}}

# Render a themed section banner: blank line, bold colored title + icon, colored rule.
# Emits ANSI styling on a TTY and clean plain text when output is piped/redirected.
_banner color icon label:
    @if [[ -t 1 ]]; then \
        printf '\n%s  \033[1;%sm%s\033[0m\n\033[%sm%s\033[0m\n' '{{icon}}' '{{color}}' '{{label}}' '{{color}}' '{{rule}}'; \
    else \
        printf '\n%s  %s\n%s\n' '{{icon}}' '{{label}}' '{{rule}}'; \
    fi

check-scripts:
    bash -n scripts/build-version scripts/bob_notify scripts/bob_pomodoro scripts/tmux_bob_pomodoro scripts/lib/bob_shell.sh scripts/lib/ci_build.sh scripts/lib/install_ui.sh scripts/install_all scripts/test_install_migration scripts/dev/note_snapshot_corpus_gate scripts/dev/note_snapshot_corpus_gate_test scripts/dev/capture_related_calibrate scripts/dev/capture_related_calibrate_test scripts/dev/highlights_coordination_acceptance scripts/dev/ref_agent_acceptance scripts/dev/bob-host-currency tools/ci/install_full_tools
    bash scripts/test_install_migration
    bash scripts/dev/note_snapshot_corpus_gate_test
    bash scripts/dev/capture_related_calibrate_test
    bash scripts/dev/highlights_coordination_acceptance --self-test
    bash scripts/dev/ref_agent_acceptance --self-test
    python3 -B scripts/dev/test_build_version.py
    python3 -B scripts/dev/test_bob_host_currency.py
    python3 -B scripts/dev/test_macos_ci_check.py
    python3 -B scripts/dev/test_reconcile_drift.py
    python3 -B scripts/dev/test_bench_scans.py
    python3 -B scripts/dev/test_bench_capture.py
    python3 -B -m unittest discover -s scripts/lib/install_ui/tests -t scripts/lib
    python3 -B -m unittest discover -s scripts/lib/ci_build/tests -t scripts/lib
    python3 -B -m unittest discover -s tools/ci -p 'test_*.py'

# Type-check the pinned Keep adapter and run its offline self-test.
# Not part of `all`: the first run fetches the pinned Python deps.
check-adapter:
    python3 -m py_compile scripts/gkeep_adapter.py && uv run --quiet --script scripts/gkeep_adapter.py --self-test

# Type-check the pinned web-clip adapter and run its offline self-test.
# Not part of `all`: the first run fetches the pinned Python deps, and the
# browser-backed fixture checks run only when a browser is discovered
# (otherwise they print "skipped: no browser" and still pass).
check-web-clip-adapter:
    python3 -m py_compile scripts/web_clip/web_clip_adapter.py scripts/web_clip/web_clip_render.py scripts/web_clip/diagram_render.py && uv run --quiet --script scripts/web_clip/web_clip_adapter.py --self-test

package-list:
    cargo package --locked --allow-dirty --list -p bob-obsidian
    cargo package --locked --allow-dirty --list -p bob-obsidian-assets

package-check *args:
    python3 tools/release/package_check.py {{args}}

check-release-tools:
    python3 -m unittest discover -s tools/release -p 'test_*.py'

# Preview the next release-plz train run (pinned release-plz 0.3.173, must
# match .github/workflows/release.yml). Side-effect free outside a temp dir:
# clones origin/master, runs `release-plz update`, prints both package
# versions and diffs, then runs the guard in explain mode against live data.
release-preview *args:
    python3 tools/release/release_preview.py {{args}}

# Install bob and its shims, then install or refresh shell completion.
# Apple silicon Macs download the newest CI build that this checkout contains;
# everything else compiles with the incremental local-install profile.
# Pass shells to choose explicitly: `just install zsh bash`.
# BOB_INSTALL_FROM=source compiles here even on a Mac.
# BOB_INSTALL_PROFILE=release installs the exact published-build profile
# (useful for performance comparisons or when an incremental build looks suspect).
[positional-arguments]
install *shells:
    #!/usr/bin/env bash
    set -euo pipefail
    # Under `just install-all` the orchestrator owns the banners: skip the
    # nested INSTALL banner and quiet shell completion.
    if [[ -z "${BOB_INSTALL_ALL:-}" ]]; then
        just _banner "35" "📦" "INSTALL"
        completion_quiet=()
    else
        completion_quiet=(-q)
    fi
    source scripts/lib/bob_shell.sh
    source scripts/lib/install_ui.sh
    source scripts/lib/ci_build.sh
    root="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}"
    from="$(ci_build_mode "$PWD")"
    installed_sha=""
    if [[ "$from" == ci ]]; then
        # install-all passes its own file so it can report what was installed.
        result="${BOB_INSTALL_RESULT:-}"
        if [[ -z "$result" ]]; then
            result="$(mktemp "${TMPDIR:-/tmp}/bob-install-result.XXXXXX")"
            trap 'rm -f "$result"' EXIT
        fi
        status=0
        ci_build install --repo "$PWD" --root "$root" --result "$result" || status=$?
        case "$status" in
            0) installed_sha="$(ci_build_result sha "$result")" ;;
            10) from=source ;; # no CI build covers this checkout
            *) exit "$status" ;;
        esac
    fi
    if [[ "$from" == source ]]; then
        bob_prepare_install_root "$root"
        profile="${BOB_INSTALL_PROFILE:-local-install}"
        # An interrupted compile can leave a library that no longer links.
        finished_stamp="$(bob_drop_unfinished_build "$profile")"
        stamp="$(scripts/build-version)"
        force=()
        if ci_build_needs_force "$root"; then
            force=(--force)
        fi
        # An empty RUSTC_WRAPPER disables any configured rustc wrapper (sccache or
        # sase-rustc-wrapper), which would strip or refuse -C incremental. sccache
        # cannot cache the changed bob_cli crate on a reinstall anyway.
        install_ui_run bob-cli cargo "$PWD" built \
            --crate bob-obsidian --profile "$profile" -- \
            env RUSTC_WRAPPER= BOB_BUILD_VERSION="$stamp" cargo install --path . --locked --profile "$profile" --root "$root" ${force[@]+"${force[@]}"}
        bob_mark_build_finished "$finished_stamp"
        ci_build_forget "$root"
        stamp_after="$(scripts/build-version)"
        if [[ "$stamp" != "$stamp_after" ]]; then
            printf 'warning: checkout moved during the build (%s -> %s); bob --version records the earlier stamp\n' \
                "$stamp" "$stamp_after" >&2
        fi
    fi
    if ! "$root/bin/bob" completion install ${completion_quiet[@]+"${completion_quiet[@]}"} "$@"; then
        printf '\nbob is installed at %s; shell completion needs attention (see above).\n' \
            "$root/bin/bob" >&2
        exit 1
    fi
    # Best-effort watermark for install-all's What's new digest; never fails the install.
    install_ui_mark_installed bob-cli "$PWD" "$installed_sha"

# Offers to clone missing sibling checkouts over SSH; otherwise they are skipped.
# Pull + install bob-cli, bob-plugins, and bob-mac-capture; restart Obsidian if plugins changed.
# Pass `-v` to stream raw compiler and plugin-sync output.
[positional-arguments]
install-all *args:
    @scripts/install_all {{args}}

install-smoke:
    #!/usr/bin/env bash
    set -euo pipefail
    root="$(mktemp -d)"
    cargo install --path . --locked --root "${root}"
    "${root}/bin/bob" --help >/dev/null
    "${root}/bin/bob" capture --help >/dev/null
    "${root}/bin/bob" articles --help >/dev/null
    "${root}/bin/bob" articles format --help >/dev/null
    "${root}/bin/bob" articles list --help >/dev/null
    "${root}/bin/bob" articles outline --help >/dev/null
    "${root}/bin/bob" completion --help >/dev/null
    "${root}/bin/bob" completion install --help >/dev/null
    "${root}/bin/bob" completion status --help >/dev/null
    "${root}/bin/bob" completion uninstall --help >/dev/null
    "${root}/bin/bob" completion bash --help >/dev/null
    "${root}/bin/bob" completion zsh --help >/dev/null
    "${root}/bin/bob" __complete zsh --protocol 1 -- bob cap | grep -q '^capture'
    "${root}/bin/bob" __complete bash --protocol 1 -- bob cap | grep -q '^capture'
    "${root}/bin/bob" capture-complete --help >/dev/null
    "${root}/bin/bob" capture-lexicon --help >/dev/null
    "${root}/bin/bob" capture-parse --help >/dev/null
    "${root}/bin/bob" capture-pomodoro-name --help >/dev/null
    "${root}/bin/bob" capture-pomodoros --help >/dev/null
    "${root}/bin/bob" capture-related --help >/dev/null
    "${root}/bin/bob" capture-rewrite --help >/dev/null
    "${root}/bin/bob" capture-sections --help >/dev/null
    "${root}/bin/bob" capture-targets --help >/dev/null
    "${root}/bin/bob" capture-task-id --help >/dev/null
    "${root}/bin/bob" capture-task-sections --help >/dev/null
    "${root}/bin/bob" capture-tasks --help >/dev/null
    "${root}/bin/bob" freshness --help >/dev/null
    "${root}/bin/bob" freshness list --help >/dev/null
    "${root}/bin/bob" freshness seed --help >/dev/null
    "${root}/bin/bob" gkeep --help >/dev/null
    "${root}/bin/bob" gkeep doctor --help >/dev/null
    "${root}/bin/bob" gkeep list --help >/dev/null
    "${root}/bin/bob" gkeep login --help >/dev/null
    "${root}/bin/bob" gkeep migrate-markers --help >/dev/null
    "${root}/bin/bob" gkeep migrate-tasks --help >/dev/null
    "${root}/bin/bob" gkeep pull --help >/dev/null
    "${root}/bin/bob" gkeep sync --help >/dev/null
    "${root}/bin/bob" query --help >/dev/null
    "${root}/bin/bob" randomize --help >/dev/null
    "${root}/bin/bob" ready --help >/dev/null
    "${root}/bin/bob" stats --help >/dev/null
    "${root}/bin/bob" stats overview --help >/dev/null
    "${root}/bin/bob" stats show --help >/dev/null
    "${root}/bin/bob" stats metrics --help >/dev/null
    "${root}/bin/bob" ref --help >/dev/null
    "${root}/bin/bob" ref clip --help >/dev/null # hidden alias smoke: clip == create
    "${root}/bin/bob" ref create --help >/dev/null
    "${root}/bin/bob" ref find --help >/dev/null
    "${root}/bin/bob" ref list --help >/dev/null
    "${root}/bin/bob" ref show --help >/dev/null
    "${root}/bin/bob" highlights --help >/dev/null
    "${root}/bin/bob" highlights create --help >/dev/null
    "${root}/bin/bob" task-status-hooks --help >/dev/null
    "${root}/bin/bob" move-done-tasks --help >/dev/null
    "${root}/bin/bob" nightly --help >/dev/null
    "${root}/bin/bob" notify --help >/dev/null
    "${root}/bin/bob" plan --help >/dev/null
    "${root}/bin/bob" plugins --help >/dev/null
    "${root}/bin/bob" plugins list --help >/dev/null
    "${root}/bin/bob" plugins sync --help >/dev/null
    "${root}/bin/bob" pomodoro --help >/dev/null
    "${root}/bin/bob" pomodoro notify --help >/dev/null
    "${root}/bin/bob" pomodoro status --help >/dev/null
    "${root}/bin/bob" pomodoro tmux --help >/dev/null
    "${root}/bin/bob" task --help >/dev/null
    "${root}/bin/bob" task archive --help >/dev/null
    "${root}/bin/bob" task move --help >/dev/null
    "${root}/bin/bob" task reconcile --help >/dev/null
    "${root}/bin/bob" task reroll --help >/dev/null
    "${root}/bin/bob" help plan >/dev/null
    "${root}/bin/bob" projects --help >/dev/null
    "${root}/bin/bob" projects sync --help >/dev/null
    "${root}/bin/bob" tmux-pomodoro --help >/dev/null
    "${root}/bin/bob" vault-sync --help >/dev/null
    "${root}/bin/bob_notify" --help >/dev/null
    "${root}/bin/bob_pomodoro" --help >/dev/null
    "${root}/bin/tmux_bob_pomodoro" --help >/dev/null
    smoke_home="${root}/home"
    mkdir -p "${smoke_home}"
    smoke_env="env HOME=${smoke_home} XDG_STATE_HOME=${smoke_home}/.local/state XDG_DATA_HOME=${smoke_home}/.local/share ZDOTDIR=${smoke_home}/.zdot SHELL=/bin/zsh"
    ${smoke_env} "${root}/bin/bob" completion install zsh -d -t "${root}/zfunc"
    test ! -e "${root}/zfunc"
    test ! -e "${smoke_home}/.local/state/bob-cli/completion/manifest.json"
    ${smoke_env} "${root}/bin/bob" completion install zsh -n -t "${root}/zfunc"
    test -f "${root}/zfunc/_bob"
    ${smoke_env} "${root}/bin/bob" completion status -j > /dev/null
    ${smoke_env} "${root}/bin/bob" completion uninstall zsh
    test ! -e "${root}/zfunc/_bob"

# Build and serve Bob's documentation site.
docs-serve: (_banner "36" "📖" "DOCS SERVE")
    uv run --project tools/docs bob-docs serve

# Strict Zensical documentation build.
docs-build: (_banner "34" "📖" "DOCS BUILD")
    uv run --project tools/docs bob-docs build

# Strict Material 9.7 compatibility build.
docs-build-material: (_banner "34" "📖" "DOCS BUILD · MATERIAL")
    uv run --project tools/docs --group material bob-docs build --material

# Regenerate the golden CLI reference, then committed contract indexes,
# generated memory pages, navigation, the component index, and the mounted
# plugin inventory.
docs-gen: (_banner "35" "⚙️" "DOCS GENERATE")
    BOB_UPDATE_GOLDENS=1 cargo test --test cli docs_reference
    uv run --project tools/docs bob-docs gen

# Run every local documentation gate against one assembled source context.
docs-check: (_banner "32" "✅" "DOCS CHECK")
    uv run --project tools/docs bob-docs check

# Replay the published first-day Bash tutorial in an isolated demo vault.
docs-tutorial:
    uv run --project tools/docs bob-docs tutorial

# Capture deterministic CLI SVGs from the isolated tutorial environment.
docs-media:
    uv run --project tools/docs bob-docs media

# Subset bundled OFL fonts to deterministic WOFF2.
docs-fonts: (_banner "35" "🔤" "DOCS FONTS")
    uv run --project tools/docs --group fonts bob-docs fonts

# Generate deterministic Bob identity assets (mark, favicons, social card).
docs-assets: (_banner "35" "🎨" "DOCS ASSETS")
    uv run --project tools/docs --group fonts bob-docs social-card

# Audit the built site for accessibility with Playwright and axe (dev only).
docs-a11y: (_banner "33" "♿" "DOCS A11Y")
    uv run --project tools/docs --group a11y bob-docs a11y

# Preview or apply the public documentation host (caller templates, Pages, workflows).
docs-host-bootstrap *args: (_banner "36" "🏠" "DOCS HOST BOOTSTRAP")
    uv run --project tools/docs bob-docs host-bootstrap {{args}}

# Enable the host publish workflow, dispatch it, and watch the dispatched run.
docs-publish *args: (_banner "35" "🚀" "DOCS PUBLISH")
    uv run --project tools/docs bob-docs publish {{args}}

# Show host publication status: manifest, live build, runs, workflows, hold, and issues.
docs-status *args: (_banner "36" "📡" "DOCS STATUS")
    uv run --project tools/docs bob-docs status {{args}}
