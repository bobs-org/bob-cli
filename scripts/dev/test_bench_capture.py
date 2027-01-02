#!/usr/bin/env python3
"""Offline tests for the stdlib capture-lane benchmark harness."""

import importlib.machinery
import importlib.util
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch


SCRIPT = Path(__file__).with_name("bench_capture")
LOADER = importlib.machinery.SourceFileLoader("bench_capture", str(SCRIPT))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
bench_capture = importlib.util.module_from_spec(SPEC)
sys.modules[LOADER.name] = bench_capture
LOADER.exec_module(bench_capture)


class BenchCaptureTests(unittest.TestCase):
    def make_vault(self, root: Path) -> Path:
        vault = root / "vault"
        vault.mkdir()
        subprocess.run(
            ["git", "init", "--quiet", str(vault)],
            check=True,
            capture_output=True,
        )
        return vault

    def make_fake_binary(self, path: Path, goto_flag: bool = False) -> None:
        path.write_text(
            f"#!{sys.executable}\n"
            "import json, os, pathlib, sys\n"
            "argv = sys.argv[1:]\n"
            f"goto_flag = {goto_flag!r}\n"
            "if argv == ['capture-complete', '--help']:\n"
            "    print('  -g, --goto <SCOPE>' if goto_flag else '  -h, --help')\n"
            "    raise SystemExit(0)\n"
            "if '--goto' in argv and not goto_flag:\n"
            "    print(\"unexpected argument '--goto' found\", file=sys.stderr)\n"
            "    raise SystemExit(2)\n"
            "cache = pathlib.Path(os.environ['XDG_CACHE_HOME']) / 'bob-cli'\n"
            "drawers = cache / 'drawers'\n"
            "with open(os.environ['CACHE_LOG'], 'a', encoding='utf-8') as log:\n"
            "    log.write(json.dumps({\n"
            "        'binary': pathlib.Path(sys.argv[0]).name,\n"
            "        'argv': argv,\n"
            "        'cache': os.environ['XDG_CACHE_HOME'],\n"
            "        'date': os.environ.get('DATE'),\n"
            "        'bob_now': os.environ.get('BOB_NOW'),\n"
            "        'drawers_existed': drawers.exists(),\n"
            "    }) + '\\n')\n"
            "if argv[:1] == ['capture-complete']:\n"
            "    draft = argv[-1]\n"
            "    if draft == '@':\n"
            "        rows = [{'replacement': 'sase', 'route': 'sase', 'kind': 'area'},\n"
            "                {'replacement': 'eat', 'route': 'eat', 'kind': 'record'}]\n"
            "    elif draft == '#':\n"
            "        rows = [{'replacement': '#focus', 'name': 'FOCUS', 'key': 'focus'}]\n"
            "    elif draft in ('/', '\\\\'):\n"
            "        rows = [{'replacement': draft, 'route': 'sase'}]\n"
            "        print(json.dumps({'ok': True, 'schema_version': 1, "
            "'context': 'task_goto', 'candidates': rows}))\n"
            "        raise SystemExit(0)\n"
            "    elif draft == '=#':\n"
            "        rows = [{'replacement': 'write', 'name': 'WRITE', 'creates_pomodoro': False}]\n"
            "    elif draft in ('+', ':'):\n"
            "        rows = [{'replacement': '@sase+deep-fix', 'route': 'sase',\n"
            "                 'block_id': 'deep-fix', 'requires_block_id': False}]\n"
            "    elif draft.endswith(' > @'):\n"
            "        rows = [{'replacement': 'lab', 'route': 'lab', 'kind': 'notebook'},\n"
            "                {'replacement': 'work', 'route': 'work', 'kind': 'area'},\n"
            "                {'replacement': 'eat/', 'route': 'eat/', 'kind': 'record', 'count': 2},\n"
            "                {'replacement': 'ask/', 'route': 'ask/', 'kind': 'record', 'count': 5}]\n"
            "    elif draft.endswith(' > @work#'):\n"
            "        rows = [{'replacement': 'refused'}, {'replacement': 'ideas'}]\n"
            "    elif draft == 'buy milk ~':\n"
            "        rows = [{'replacement': '~a:self', 'disabled_reason': 'no'},\n"
            "                {'replacement': '~work:plan'}]\n"
            "    elif draft == 'buy milk ~work:plan|':\n"
            "        rows = [{'replacement': '|\"merged into\"', 'merges_source': True},\n"
            "                {'replacement': '|\"closed after\"', 'closes_after': True},\n"
            "                {'replacement': '|\"inspired by\"'}]\n"
            "    else:\n"
            "        rows = [{'replacement': draft}]\n"
            "    print(json.dumps({'ok': True, 'schema_version': 1, 'candidates': rows}))\n"
            "elif argv[:1] == ['capture-parse']:\n"
            "    drawers.mkdir(parents=True, exist_ok=True)\n"
            "    (drawers / 'catalog-v1-test.json').write_text('{}', encoding='utf-8')\n"
            "    print(json.dumps({'ok': True, 'schema_version': 1, 'items': []}))\n"
            "elif argv[:1] == ['capture-rewrite']:\n"
            "    print(json.dumps({'ok': True, 'schema_version': 1, 'changed': True,\n"
            "                     'text': '#', 'rule': 'expand_sigil_alias'}))\n"
            "elif argv[:1] == ['capture'] and argv[-1].endswith('#refused'):\n"
            "    print(json.dumps({'ok': False, 'error': 'refused'}))\n"
            "    raise SystemExit(2)\n"
            "elif argv[:1] == ['capture']:\n"
            "    print(json.dumps({'ok': True, 'schema_version': 1, 'items': [{}]}))\n"
            "elif argv[:1] == ['capture-related']:\n"
            "    print(json.dumps({'ok': True, 'schema_version': 1,\n"
            "                     'items': [{'matches': [{}, {}]}]}))\n"
            "elif argv[:1] == ['capture-targets']:\n"
            "    print(json.dumps({'ok': True, 'count': 2, 'targets': [{}, {}]}))\n"
            "elif argv[:1] == ['capture-pomodoros']:\n"
            "    print(json.dumps({'ok': True, 'count': 1,\n"
            "                     'pomodoros': [{'items': [{}]}]}))\n"
            "elif os.environ.get('FAIL_ON_PARSE') == '1' and argv[:1] == ['capture-parse']:\n"
            "    print('intentional failure', file=sys.stderr)\n"
            "    raise SystemExit(7)\n"
            "else:\n"
            "    print('{}')\n",
            encoding="utf-8",
        )
        path.chmod(0o755)

    def run_main(self, extra_env, argv):
        stdout = io.StringIO()
        stderr = io.StringIO()
        with patch.dict(os.environ, extra_env, clear=False), redirect_stdout(
            stdout
        ), redirect_stderr(stderr):
            result = bench_capture.main(argv)
        return result, stdout.getvalue(), stderr.getvalue()

    def test_complete_argv_matches_the_app(self):
        self.assertEqual(
            bench_capture.complete_argv("@"),
            (
                "capture-complete",
                "--all-tasks",
                "--cursor",
                "1",
                "--format",
                "json",
                "--",
                "@",
            ),
        )
        self.assertEqual(
            bench_capture.complete_argv("(("),
            (
                "capture-complete",
                "--all-tasks",
                "--cursor",
                "2",
                "--format",
                "json",
                "--",
                "((",
            ),
        )
        self.assertEqual(
            bench_capture.dry_run_argv("buy milk"),
            (
                "capture",
                "--dry-run",
                "--no-clip",
                "--format",
                "json",
                "--",
                "buy milk",
            ),
        )
        self.assertEqual(
            bench_capture.parse_argv("buy milk"),
            ("capture-parse", "--format", "json", "--", "buy milk"),
        )
        self.assertEqual(
            bench_capture.rewrite_argv("."),
            (
                "capture-rewrite",
                "--cursor",
                "1",
                "--format",
                "json",
                "--",
                ".",
            ),
        )
        record_comma = "@eat/x\n- note ,"
        self.assertEqual(
            bench_capture.rewrite_argv(record_comma),
            (
                "capture-rewrite",
                "--cursor",
                str(bench_capture.utf8_len(record_comma)),
                "--format",
                "json",
                "--",
                record_comma,
            ),
        )
        record_plus = "@eat/x\n- note +"
        self.assertEqual(
            bench_capture.complete_argv(record_plus),
            (
                "capture-complete",
                "--all-tasks",
                "--cursor",
                str(bench_capture.utf8_len(record_plus)),
                "--format",
                "json",
                "--",
                record_plus,
            ),
        )
        self.assertEqual(
            bench_capture.related_argv("buy milk"),
            ("capture-related", "--format", "json", "--", "buy milk"),
        )
        self.assertEqual(
            bench_capture.targets_argv(),
            ("capture-targets", "--format", "json"),
        )
        self.assertEqual(
            bench_capture.lane_argv(
                bench_capture.LANE_BY_NAME["agenda"], SimpleNamespace()
            ),
            ("capture-pomodoros", "--tasks", "--format", "json"),
        )

    def test_percentile_uses_nearest_rank_and_median_is_standard(self):
        self.assertEqual(bench_capture.percentile([5, 1, 3, 4, 2], 0.95), 5)
        self.assertEqual(bench_capture.percentile([1, 2, 3, 4], 0.95), 4)
        self.assertEqual(bench_capture.percentile([5, 1, 3, 4, 2], 0.50), 3)
        self.assertEqual(bench_capture.statistics.median([1, 2, 3, 4]), 2.5)

    def test_video_lane_benchmarks_timestamped_listen_dry_run(self):
        lane = bench_capture.selected_lanes(["dry-run-video"])[0]
        draft = "https://youtu.be/CikQoscoTsQ?t=83s %l @sase"
        self.assertNotIn(
            "dry-run-video",
            [lane.name for lane in bench_capture.selected_lanes(None)],
        )
        self.assertEqual(bench_capture.lane_needs(lane), ("route",))
        self.assertEqual(
            bench_capture.lane_argv(
                lane, SimpleNamespace(video=draft)
            ),
            bench_capture.dry_run_argv(draft),
        )
        article_lane = bench_capture.selected_lanes(
            ["dry-run-article"]
        )[0]
        article = "https://example.com/capture-bench @sase"
        self.assertEqual(bench_capture.lane_needs(article_lane), ("route",))
        self.assertEqual(
            bench_capture.lane_argv(
                article_lane, SimpleNamespace(article=article)
            ),
            bench_capture.dry_run_argv(article),
        )

    def test_row_count_reads_complete_related_and_targets(self):
        self.assertEqual(
            bench_capture.row_count('{"candidates": [{}, {}, {}]}'), 3
        )
        self.assertEqual(
            bench_capture.row_count(
                '{"items": [{"matches": [{}, {}]}, {"matches": [{}]}]}'
            ),
            3,
        )
        self.assertEqual(
            bench_capture.row_count('{"count": 4, "targets": [{}, {}]}'), 2
        )

    def test_row_count_of_an_agenda_is_its_task_rows(self):
        self.assertEqual(
            bench_capture.row_count(
                '{"count": 9, "pomodoros": [{"items": [{}, {}]}, {}],'
                ' "snoozed": {"rows": [{}]}}'
            ),
            3,
        )
        self.assertEqual(
            bench_capture.row_count('{"count": 9, "pomodoros": [{}]}'), 0
        )

    def test_closed_complete_lanes_pass_scope_flags(self):
        drafts = SimpleNamespace()
        closed = bench_capture.LANE_BY_NAME["complete-tilde-closed"]
        from_closed = bench_capture.LANE_BY_NAME["complete-tilde-from-closed"]
        open_first = bench_capture.LANE_BY_NAME[
            "complete-wikilink-task-open-first"
        ]
        self.assertEqual(
            bench_capture.lane_argv(closed, drafts),
            (
                "capture-complete",
                "--all-tasks",
                "-C",
                "--cursor",
                "1",
                "--format",
                "json",
                "--",
                "~",
            ),
        )
        self.assertEqual(
            bench_capture.lane_argv(from_closed, drafts),
            (
                "capture-complete",
                "--all-tasks",
                "-C",
                "--cursor",
                "2",
                "--format",
                "json",
                "--",
                "~~",
            ),
        )
        self.assertEqual(
            bench_capture.lane_argv(open_first, drafts),
            (
                "capture-complete",
                "--all-tasks",
                "-O",
                "--cursor",
                "2",
                "--format",
                "json",
                "--",
                "((",
            ),
        )

    def test_directive_lanes_send_their_fixed_drafts(self):
        drafts = SimpleNamespace()
        self.assertEqual(
            [
                (lane.name, bench_capture.lane_argv(lane, drafts))
                for lane in bench_capture.selected_lanes(
                    ["complete-clip,complete-percent"]
                )
            ],
            [
                (
                    "complete-percent",
                    bench_capture.complete_argv("Fix sink %"),
                ),
                (
                    "complete-clip",
                    bench_capture.complete_argv("Fix sink %c"),
                ),
            ],
        )

    def test_clip_now_lane_is_opt_in_and_expands_at_the_star(self):
        self.assertNotIn(
            "rewrite-clip-now",
            [lane.name for lane in bench_capture.selected_lanes(None)],
        )
        (lane,) = bench_capture.selected_lanes(["rewrite-clip-now"])
        self.assertEqual(bench_capture.lane_needs(lane), ())
        self.assertEqual(
            bench_capture.lane_argv(lane, SimpleNamespace()),
            (
                "capture-rewrite",
                "--expand-clip",
                "--cursor",
                "12",
                "--format",
                "json",
                "--",
                "Fix sink %c*",
            ),
        )

    def test_stub_clipboard_prints_its_text_and_keeps_clips_private(self):
        with tempfile.TemporaryDirectory() as folder:
            env = {}
            bench_capture.use_stub_clipboard(env, Path(folder))
            printed = subprocess.run(
                [env["BOB_CLIPBOARD_CMD"]],
                stdout=subprocess.PIPE,
                text=True,
                check=True,
            ).stdout
            self.assertEqual(printed, bench_capture.CLIP_TEXT)
            self.assertTrue(env["XDG_STATE_HOME"].startswith(folder))

    def test_machine_lanes_send_their_fixed_drafts(self):
        selected = bench_capture.selected_lanes(
            ["rewrite-sase-shortcut,complete-tag-chain,complete-machine-menu"]
        )
        drafts = SimpleNamespace()
        self.assertEqual(
            [
                (lane.name, bench_capture.lane_argv(lane, drafts))
                for lane in selected
            ],
            [
                (
                    "complete-tag-chain",
                    bench_capture.complete_argv("Fix sink %o:a"),
                ),
                (
                    "complete-machine-menu",
                    bench_capture.complete_argv("Fix sink %o:agent %sase:"),
                ),
                (
                    "rewrite-sase-shortcut",
                    bench_capture.rewrite_argv("Fix sink %sa"),
                ),
            ],
        )
        for lane in selected:
            self.assertEqual(bench_capture.lane_needs(lane), ())

    def test_sase_auto_lanes_run_only_when_asked_for(self):
        names = ["parse-sase-auto", "dry-run-sase-auto"]
        for name in names:
            self.assertNotIn(name, [lane.name for lane in bench_capture.LANES])
        drafts = SimpleNamespace()
        draft = "Fix sink %o:agent %sase:auto"
        self.assertEqual(
            [
                bench_capture.lane_argv(lane, drafts)
                for lane in bench_capture.selected_lanes(names)
            ],
            [
                bench_capture.parse_argv(draft),
                bench_capture.dry_run_argv(draft),
            ],
        )

    def test_held_lane_runs_only_in_the_throwaway_vault(self):
        lane = bench_capture.SASE_AUTO_HELD_LANE
        self.assertNotIn(lane, bench_capture.LANES)
        with tempfile.TemporaryDirectory() as temp:
            env = bench_capture.make_note_vault(Path(temp), 45)
            work = (Path(env["BOB_DIR"]) / "work.md").read_text(encoding="utf-8")
            config = Path(env["BOB_CONFIG_FILE"]).read_text(encoding="utf-8")
        self.assertEqual(len(work.splitlines()), 45)
        self.assertIn("capacity_pacing_waits: true", config)
        draft = bench_capture.lane_argv(lane, SimpleNamespace())[-1]
        self.assertIn("- [ ] #task Ship ^ship\n", work)
        self.assertIn("~work:ship|", draft)
        stderr = io.StringIO()
        with redirect_stderr(stderr):
            result = bench_capture.main(["-o", lane.name, "-b", "bob"])
        self.assertEqual(result, 1)
        self.assertIn("needs --note-vault", stderr.getvalue())

    def test_only_selection_keeps_canonical_order(self):
        selected = bench_capture.selected_lanes(
            ["capture-targets,parse-plain", "complete-plus"]
        )
        self.assertEqual(
            [lane.name for lane in selected],
            ["parse-plain", "complete-plus", "capture-targets"],
        )
        with self.assertRaises(bench_capture.BenchError):
            bench_capture.selected_lanes(["not-a-lane"])
        selected = bench_capture.selected_lanes(
            [
                "rewrite-record-comma,complete-record-ref,"
                "complete-record-wikilink-note"
            ]
        )
        self.assertEqual(
            [lane.name for lane in selected],
            [
                "complete-record-ref",
                "complete-record-wikilink-note",
                "rewrite-record-comma",
            ],
        )

    def test_link_override_survives_routed_lane_discovery(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = self.make_vault(root)
            binary = root / "bob"
            self.make_fake_binary(binary)
            link = "@work+preview"
            result, stdout, stderr = self.run_main(
                {
                    "BOB_DIR": str(vault),
                    "CACHE_LOG": str(root / "calls"),
                    "XDG_CACHE_HOME": str(root / "cache"),
                },
                [
                    "-j",
                    "-b",
                    str(binary),
                    "-r",
                    "1",
                    "-w",
                    "0",
                    "--link-draft",
                    link,
                    "-o",
                    "parse-link,dry-run-routed,dry-run-link",
                ],
            )
            self.assertEqual(result, 0, stderr)
            lanes = json.loads(stdout)["lanes"]
            for lane in ("parse-link", "dry-run-link"):
                self.assertEqual(lanes[lane][str(binary)]["argv"][-1], link)
            self.assertEqual(
                lanes["dry-run-routed"][str(binary)]["argv"][-1], "@sase new task"
            )

    def make_note_binary(self, path: Path, **reply) -> None:
        """A `bob` that previews the draft's note on the card of `work.md`."""
        path.write_text(
            f"#!{sys.executable}\n"
            "import json, os, pathlib, sys\n"
            f"reply = {reply!r}\n"
            "vault = pathlib.Path(os.environ['BOB_DIR'])\n"
            "assert (vault / 'work.md').is_file()\n"
            "words = sys.argv[-1].split()\n"
            "note = ' '.join(w for w in words if w[0] not in '@-')\n"
            "note = reply.get('note', note)\n"
            "rows = [{'text': '- [ ] #task Ship ^ship', 'change': 'unchanged'},\n"
            "        {'text': '\\t- *2026-12-24 10:00* — ' + note,\n"
            "         'change': reply.get('change', 'added')}]\n"
            "block = {'relative_target': 'work.md', 'lines': rows,\n"
            "         'created': reply.get('created', False)}\n"
            "print(json.dumps({'ok': True,\n"
            "                  'task_blocks': [block] * reply.get('cards', 1)}))\n",
            encoding="utf-8",
        )
        path.chmod(0o755)

    def run_note_edit(self, binary: Path, *flags: str, env=None):
        return self.run_main(
            env or {},
            ["-b", str(binary), "-r", "1", "-w", "0", "-o", "dry-run-note-edit"]
            + list(flags),
        )

    def test_note_edit_lane_checks_the_card_and_reports_only_sizes(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            binary = root / "bob"
            self.make_note_binary(binary)
            secret = "@work+ship\n- TODO: a private plan"
            for flags in ((), ("--link-draft", secret)):
                result, stdout, stderr = self.run_note_edit(
                    binary, "--json", "--note-vault", "45", *flags
                )
                self.assertEqual(result, 0, stderr)
                report = json.loads(stdout)
                lane = report["lanes"]["dry-run-note-edit"][str(binary)]
                self.assertEqual(lane["target_lines"], 45)
                self.assertEqual((lane["card_rows"], lane["added_rows"]), (2, 1))
                self.assertEqual(lane["argv"][-1], "<link-draft>")
                self.assertEqual(report["drafts"]["link"], "<link-draft>")
                for private in ("private plan", "TODO: verify", "@work"):
                    self.assertNotIn(private, stdout)
            result, stdout, stderr = self.run_note_edit(
                binary, "--note-vault", "45"
            )
            self.assertEqual(result, 0, stderr)
            self.assertIn("target 45 lines, card 2 rows", stdout)
            self.assertNotIn("@work", stdout)

    def test_note_edit_lane_measures_a_real_target_of_the_chosen_size(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = self.make_vault(root)
            (vault / "work.md").write_text("one\ntwo\nthree", encoding="utf-8")
            binary = root / "bob"
            self.make_note_binary(binary)
            env = {"BOB_DIR": str(vault), "XDG_CACHE_HOME": str(root / "cache")}
            draft = ("--link-draft", "@work+ship TODO: verify")
            result, stdout, stderr = self.run_note_edit(
                binary, "-j", "--target-lines", "3", *draft, env=env
            )
            self.assertEqual(result, 0, stderr)
            lane = json.loads(stdout)["lanes"]["dry-run-note-edit"]
            self.assertEqual(lane[str(binary)]["target_lines"], 3)
            result, _, stderr = self.run_note_edit(
                binary, "--target-lines", "1014", *draft, env=env
            )
            self.assertEqual(result, 1)
            self.assertIn("target has 3 lines, not 1014", stderr)
            result, _, stderr = self.run_note_edit(binary, env=env)
            self.assertEqual(result, 1)
            self.assertIn("needs --link-draft or --note-vault", stderr)

    def test_note_edit_lane_refuses_a_preview_without_the_note(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for reply, reason in (
                ({"note": "something else"}, "does not show the new note"),
                ({"change": "unchanged"}, "does not show the new note"),
                ({"created": True}, "did not preview one existing task"),
                ({"cards": 0}, "did not preview one existing task"),
                ({"cards": 2}, "did not preview one existing task"),
            ):
                binary = root / "bob"
                self.make_note_binary(binary, **reply)
                result, stdout, stderr = self.run_note_edit(
                    binary, "--note-vault", "45"
                )
                self.assertEqual((result, stdout), (1, ""), reply)
                self.assertIn(reason, stderr)
            result, _, stderr = self.run_note_edit(
                binary, "--note-vault", "45", "--link-draft", "@work+ship"
            )
            self.assertEqual(result, 1)
            self.assertIn("must add a note", stderr)

    def test_note_text_is_what_the_last_line_adds(self):
        for draft, text in (
            ("@work+ship TODO: verify", "TODO: verify"),
            ("TODO: verify @work+ship", "TODO: verify"),
            ("@work+ship\n- one\n- TODO: two\n", "TODO: two"),
            ("@work+ship", ""),
            ("", ""),
        ):
            self.assertEqual(bench_capture.note_text(draft), text, draft)

    def test_failure_summary_reads_only_the_json_error(self):
        summary = bench_capture.failure_summary
        self.assertEqual(
            summary(1, '{"error":"missing link","items":["private"]}', ""),
            "missing link",
        )
        self.assertEqual(summary(2, '{"error":{"message":"invalid"}}', ""), "invalid")
        self.assertEqual(summary(1, "private", ""), "exit code 1")
        self.assertEqual(summary(1, "private", "stderr"), "stderr")

    def test_help_is_available_without_a_vault(self):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--help"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        # argparse wraps long lane names at a hyphen; join them again.
        help_text = " ".join(re.sub(r"-\n\s*", "-", result.stdout).split())
        self.assertIn("--date-env", help_text)
        self.assertIn("--cold", help_text)
        self.assertIn("your own cache is never touched", help_text)
        self.assertIn("nearest-rank percentiles", help_text)
        self.assertIn("parse-after-commit", help_text)
        self.assertIn("complete-field-key", help_text)
        self.assertIn("complete-percent, complete-clip", help_text)
        self.assertIn("rewrite-record-comma", help_text)
        self.assertIn("rewrite-clip-now expands `%c*`", help_text)
        self.assertIn("complete-record-ref", help_text)
        self.assertIn("complete-record-wikilink-note", help_text)
        self.assertIn("complete-wikilink-note-query", help_text)
        self.assertIn("parse-transfer", help_text)
        self.assertIn(
            "complete-transfer-route, complete-transfer-section, "
            "complete-transfer-record",
            help_text,
        )
        self.assertIn("dry-run-transfer-section", help_text)
        self.assertIn("dry-run-note-edit files the --link-draft note", help_text)
        self.assertIn("DATE and BOB_NOW are unset", help_text)

    def test_status_change_reports_the_command_that_caused_it(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = root / "vault"
            vault.mkdir()
            subprocess.run(["git", "init", str(vault)], check=True, capture_output=True)
            subprocess.run(
                ["git", "-C", str(vault), "config", "user.email", "bench@example.test"],
                check=True,
            )
            subprocess.run(
                ["git", "-C", str(vault), "config", "user.name", "Benchmark Test"],
                check=True,
            )
            (vault / "tracked.md").write_text("tracked\n", encoding="utf-8")
            subprocess.run(["git", "-C", str(vault), "add", "tracked.md"], check=True)
            subprocess.run(
                ["git", "-C", str(vault), "commit", "-m", "seed"],
                check=True,
                capture_output=True,
            )

            binary = root / "bob"
            binary.write_text(
                "#!/usr/bin/env python3\n"
                "from pathlib import Path\n"
                "Path.cwd().joinpath('changed.md').write_text('changed\\n')\n",
                encoding="utf-8",
            )
            binary.chmod(0o755)
            with self.assertRaisesRegex(
                bench_capture.BenchError,
                r"status changed while running .*/bob capture-parse",
            ):
                bench_capture.invoke(
                    str(binary),
                    ("capture-parse", "--format", "json", "--", "buy milk"),
                    vault,
                    {},
                    measure=False,
                )

    def test_end_to_end_discovers_ids_and_isolates_cache(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = self.make_vault(root)
            (vault / "eat").mkdir()
            (vault / "eat" / "first.md").write_text("note\n", encoding="utf-8")
            home = root / "home"
            home_cache = home / ".cache" / "bob-cli"
            home_cache.mkdir(parents=True)
            (home_cache / "sentinel").write_text("keep", encoding="utf-8")
            drawers = home_cache / "drawers"
            drawers.mkdir()
            (drawers / "live.json").write_text("live", encoding="utf-8")
            user_xdg = root / "user-xdg"
            user_cache = user_xdg / "bob-cli"
            user_cache.mkdir(parents=True)
            (user_cache / "sentinel").write_text("keep", encoding="utf-8")
            cache_log = root / "cache-log.jsonl"
            binary = root / "bob-a"
            self.make_fake_binary(binary)

            result, stdout, stderr = self.run_main(
                {
                    "BOB_DIR": str(vault),
                    "HOME": str(home),
                    "XDG_CACHE_HOME": str(user_xdg),
                    "CACHE_LOG": str(cache_log),
                    "DATE": "gdate",
                    "BOB_NOW": "2026-01-01 00:00:00",
                },
                [
                    "--only",
                    "parse-plain,parse-typed,dry-run-link,dry-run-video,dry-run-article,complete-plus,complete-slash,complete-star,parse-after-commit,rewrite-record-comma,complete-record-ref,complete-record-wikilink-note,complete-wikilink-note-query",
                    "--runs",
                    "1",
                    "--warmup",
                    "1",
                    "--bob",
                    str(binary),
                    "--json",
                ],
            )

            self.assertEqual(result, 0, stderr)
            self.assertEqual(
                (home_cache / "sentinel").read_text(encoding="utf-8"), "keep"
            )
            self.assertEqual(
                (user_cache / "sentinel").read_text(encoding="utf-8"), "keep"
            )
            self.assertEqual((drawers / "live.json").read_text(encoding="utf-8"), "live")
            payload = json.loads(stdout)
            self.assertEqual(payload["cache"], "private-per-binary")
            self.assertIsNone(payload["date_env"])
            self.assertEqual(payload["drafts"]["route"], "sase")
            self.assertEqual(payload["drafts"]["block_id"], "deep-fix")
            self.assertEqual(payload["drafts"]["type_name"], "focus")
            self.assertEqual(payload["drafts"]["link"], "@sase+deep-fix")
            self.assertEqual(
                payload["drafts"]["video"],
                "https://youtu.be/CikQoscoTsQ?t=83s %l @sase",
            )
            self.assertEqual(
                payload["drafts"]["article"],
                "https://example.com/capture-bench @sase",
            )
            self.assertEqual(payload["drafts"]["typed"], "#focus buy milk")
            self.assertEqual(payload["drafts"]["star"], "buy milk *")
            self.assertEqual(payload["drafts"]["goto"], "/")
            self.assertEqual(payload["drafts"]["record_comma"], "@eat/first\n- note ,")
            self.assertEqual(payload["drafts"]["record_plus"], "@eat/first\n- note +")
            self.assertEqual(
                payload["drafts"]["record_wikilink"], "@eat/first\n- note [[d"
            )
            self.assertEqual(
                payload["lanes"]["rewrite-record-comma"][str(binary)]["argv"][-1],
                "@eat/first\n- note ,",
            )
            self.assertEqual(
                payload["lanes"]["complete-record-ref"][str(binary)]["argv"][-1],
                "@eat/first\n- note +",
            )
            self.assertEqual(
                payload["lanes"]["complete-record-wikilink-note"][str(binary)]["argv"][-1],
                "@eat/first\n- note [[d",
            )
            self.assertEqual(
                payload["lanes"]["complete-wikilink-note-query"][str(binary)]["argv"][-1],
                "[[d",
            )
            self.assertEqual(
                payload["lanes"]["dry-run-video"][str(binary)]["argv"][-1],
                "https://youtu.be/CikQoscoTsQ?t=83s %l @sase",
            )
            self.assertEqual(
                payload["lanes"]["dry-run-article"][str(binary)]["argv"][-1],
                "https://example.com/capture-bench @sase",
            )
            self.assertEqual(
                payload["lanes"]["complete-slash"][str(binary)]["argv"][-1],
                "/",
            )
            self.assertEqual(
                payload["lanes"]["complete-star"][str(binary)]["argv"][-1],
                "buy milk *",
            )
            self.assertEqual(
                payload["lanes"]["complete-plus"][str(binary)]["argv"][:4],
                ["capture-complete", "--all-tasks", "--cursor", "1"],
            )
            self.assertGreater(
                payload["lanes"]["parse-plain"][str(binary)]["peak_rss_bytes"], 0
            )
            self.assertEqual(
                payload["lanes"]["dry-run-link"][str(binary)]["row_count"], 1
            )

            records = [json.loads(line) for line in cache_log.read_text().splitlines()]
            self.assertTrue(records)
            self.assertTrue(all(row["date"] is None for row in records))
            self.assertTrue(all(row["bob_now"] is None for row in records))
            self.assertTrue(
                all(row["cache"] != str(user_xdg) for row in records)
            )
            self.assertTrue(
                all(row["cache"] != str(home / ".cache") for row in records)
            )
            after_commit = [
                row
                for row in records
                if row["argv"][:1] == ["capture-parse"]
                and row["argv"][-1] == "buy milk"
            ]
            # Discovery does not parse. Warmup + measured for parse-plain and
            # parse-after-commit each run parse twice (warmup, measured).
            self.assertGreaterEqual(len(after_commit), 4)
            stripped = [row for row in after_commit if not row["drawers_existed"]]
            self.assertTrue(stripped, "parse-after-commit should strip drawer caches")

    def run_transfer_lanes(self, root: Path, binary: Path):
        return self.run_main(
            {
                "BOB_DIR": str(root / "vault"),
                "HOME": str(root / "home"),
                "XDG_CACHE_HOME": str(root / "xdg"),
                "CACHE_LOG": str(root / "cache-log.jsonl"),
            },
            [
                "--only",
                "parse-transfer,complete-transfer-route,"
                "complete-transfer-section,complete-transfer-record,"
                "dry-run-transfer-section",
                "--runs",
                "1",
                "--warmup",
                "0",
                "--bob",
                str(binary),
                "--json",
            ],
        )

    def test_transfer_lanes_use_the_first_merge_that_dry_runs(self):
        with tempfile.TemporaryDirectory(prefix="bob-cli-bench-capture-") as temp:
            root = Path(temp)
            self.make_vault(root)
            binary = root / "bob"
            self.make_fake_binary(binary)
            result, stdout, stderr = self.run_transfer_lanes(root, binary)

            self.assertEqual(result, 0, stderr)
            payload = json.loads(stdout)
            source = "@sase+deep-fix"
            self.assertEqual(
                payload["drafts"]["transfer"], f"{source} > @work#ideas"
            )
            self.assertEqual(
                {
                    name: lane[str(binary)]["argv"]
                    for name, lane in payload["lanes"].items()
                },
                {
                    "parse-transfer": list(
                        bench_capture.parse_argv(f"{source} > @work#ideas")
                    ),
                    "complete-transfer-route": list(
                        bench_capture.complete_argv(f"{source} > @")
                    ),
                    "complete-transfer-section": list(
                        bench_capture.complete_argv(f"{source} > @work#")
                    ),
                    "complete-transfer-record": list(
                        bench_capture.complete_argv(f"{source} > @ask/")
                    ),
                    "dry-run-transfer-section": list(
                        bench_capture.dry_run_argv(f"{source} > @work#ideas")
                    ),
                },
            )

    def test_transfer_lanes_name_what_the_vault_lacks(self):
        with tempfile.TemporaryDirectory(prefix="bob-cli-bench-capture-") as temp:
            root = Path(temp)
            self.make_vault(root)
            binary = root / "bob"
            self.make_fake_binary(binary)
            binary.write_text(
                binary.read_text(encoding="utf-8").replace(
                    ", {'replacement': 'ideas'}", ""
                ),
                encoding="utf-8",
            )
            result, _, stderr = self.run_transfer_lanes(root, binary)

            self.assertNotEqual(result, 0)
            self.assertIn("a task that merges into a note section with >", stderr)

    def test_the_record_lane_needs_an_album_with_records(self):
        with tempfile.TemporaryDirectory(prefix="bob-cli-bench-capture-") as temp:
            root = Path(temp)
            self.make_vault(root)
            binary = root / "bob"
            self.make_fake_binary(binary)
            text = binary.read_text(encoding="utf-8")
            for count in ("'count': 2", "'count': 5"):
                text = text.replace(count, "'count': 0")
            binary.write_text(text, encoding="utf-8")
            result, _, stderr = self.run_transfer_lanes(root, binary)

            self.assertNotEqual(result, 0)
            self.assertIn("an album that holds records", stderr)

    def run_relation_lanes(self, root: Path, binary: Path):
        return self.run_main(
            {
                "BOB_DIR": str(root / "vault"),
                "HOME": str(root / "home"),
                "XDG_CACHE_HOME": str(root / "xdg"),
                "CACHE_LOG": str(root / "cache-log.jsonl"),
            },
            [
                "--only",
                "complete-relation-label,dry-run-relation-label",
                "--runs",
                "1",
                "--warmup",
                "0",
                "--bob",
                str(binary),
                "--json",
            ],
        )

    def test_relation_lanes_link_with_the_first_label_without_an_effect(self):
        with tempfile.TemporaryDirectory(prefix="bob-cli-bench-capture-") as temp:
            root = Path(temp)
            self.make_vault(root)
            binary = root / "bob"
            self.make_fake_binary(binary)
            result, stdout, stderr = self.run_relation_lanes(root, binary)

            self.assertEqual(result, 0, stderr)
            lanes = json.loads(stdout)["lanes"]
            menu = "buy milk ~work:plan|"
            self.assertEqual(
                lanes["complete-relation-label"][str(binary)]["argv"],
                list(bench_capture.complete_argv(menu)),
            )
            self.assertEqual(
                lanes["dry-run-relation-label"][str(binary)]["argv"],
                list(bench_capture.dry_run_argv(f'{menu}"inspired by"')),
            )

            binary.write_text(
                binary.read_text(encoding="utf-8").replace(
                    "{'replacement': '|\"inspired by\"'}", ""
                ),
                encoding="utf-8",
            )
            result, _, stderr = self.run_relation_lanes(root, binary)
            self.assertNotEqual(result, 0)
            self.assertIn("a relation label without an effect", stderr)

    def test_goto_lane_uses_the_flag_and_falls_back_to_the_sigil(self):
        with tempfile.TemporaryDirectory(prefix="bob-cli-bench-capture-") as temp:
            root = Path(temp)
            vault = self.make_vault(root)
            old = root / "bob-old"
            new = root / "bob-new"
            self.make_fake_binary(old)
            self.make_fake_binary(new, goto_flag=True)
            result, stdout, stderr = self.run_main(
                {
                    "BOB_DIR": str(vault),
                    "HOME": str(root / "home"),
                    "XDG_CACHE_HOME": str(root / "xdg"),
                    "CACHE_LOG": str(root / "cache-log.jsonl"),
                },
                [
                    "--only",
                    "complete-slash",
                    "--runs",
                    "1",
                    "--warmup",
                    "0",
                    "--bob",
                    str(old),
                    "--bob",
                    str(new),
                    "--json",
                ],
            )

            self.assertEqual(result, 0, stderr)
            payload = json.loads(stdout)
            self.assertEqual(payload["drafts"]["goto"], "/")
            lane = payload["lanes"]["complete-slash"]
            self.assertEqual(
                lane[str(old)]["argv"], list(bench_capture.complete_argv("/"))
            )
            self.assertEqual(
                lane[str(new)]["argv"],
                [
                    "capture-complete",
                    "--all-tasks",
                    "--goto",
                    "tasks",
                    "--cursor",
                    "0",
                    "--format",
                    "json",
                    "--",
                    "",
                ],
            )

    def test_private_cache_is_removed_after_benchmark_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = self.make_vault(root)
            cache_log = root / "cache-log.jsonl"
            binary = root / "bob-failing"
            binary.write_text(
                f"#!{sys.executable}\n"
                "import json, os, pathlib, sys\n"
                "argv = sys.argv[1:]\n"
                "with open(os.environ['CACHE_LOG'], 'a', encoding='utf-8') as log:\n"
                "    log.write(json.dumps({'cache': os.environ['XDG_CACHE_HOME'],"
                " 'argv': argv}) + '\\n')\n"
                "if argv[:1] == ['capture-complete']:\n"
                "    print(json.dumps({'ok': True, 'candidates': "
                "[{'route': 'sase', 'replacement': 'sase'}]}))\n"
                "else:\n"
                "    print('intentional failure', file=sys.stderr)\n"
                "    raise SystemExit(7)\n",
                encoding="utf-8",
            )
            binary.chmod(0o755)
            result, _stdout, stderr = self.run_main(
                {
                    "BOB_DIR": str(vault),
                    "CACHE_LOG": str(cache_log),
                    "XDG_CACHE_HOME": str(root / "cache"),
                },
                [
                    "--only",
                    "parse-plain",
                    "--runs",
                    "1",
                    "--warmup",
                    "0",
                    "--bob",
                    str(binary),
                ],
            )
            self.assertEqual(result, 1)
            self.assertIn("intentional failure", stderr)
            records = [json.loads(line) for line in cache_log.read_text().splitlines()]
            cache = Path(records[-1]["cache"])
            self.assertTrue(cache.is_absolute())
            self.assertFalse(cache.exists())

    def test_cold_cache_refuses_a_cache_inside_the_vault(self):
        with tempfile.TemporaryDirectory() as temp:
            vault = Path(temp)
            cache = vault / ".cache" / "bob-cli"
            cache.mkdir(parents=True)
            with self.assertRaisesRegex(bench_capture.BenchError, "inside BOB_DIR"):
                bench_capture.clear_cli_cache(
                    {"XDG_CACHE_HOME": str(vault / ".cache")}, vault
                )


if __name__ == "__main__":
    unittest.main()
