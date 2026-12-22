from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Optional, Sequence

_PACKAGE = Path(__file__).resolve().parent
# Python puts this directory first, where these modules could shadow others.
sys.path[:] = [str(_PACKAGE.parent)] + [
    entry for entry in sys.path if entry and Path(entry).resolve() != _PACKAGE
]

from ci_build import archive, installer, publisher  # noqa: E402
from ci_build.contract import asset_name  # noqa: E402
from ci_build.gitrepo import GitError, Repo, compile_reason  # noqa: E402
from ci_build.root import InstallRoot, RootError  # noqa: E402


def cmd_force(args: argparse.Namespace) -> int:
    try:
        return 0 if InstallRoot(Path(args.root)).needs_force() else 1
    except RootError:
        return 1


def cmd_install(args: argparse.Namespace) -> int:
    return installer.run(args.repo, args.root, args.result)


def cmd_mode(args: argparse.Namespace) -> int:
    try:
        reason = compile_reason(Repo(args.repo))
    except GitError as exc:
        reason = str(exc)
    if reason:
        sys.stderr.write(f"  – compiling here: {reason}\n")
    sys.stdout.write("source\n" if reason else "ci\n")
    return 0


def cmd_needed(args: argparse.Namespace) -> int:
    repo = Repo(args.repo)
    sha = repo.head()
    build, reason = publisher.needed(repo, sha)
    sys.stderr.write(f"{'building' if build else 'skipping'} {sha[:7]}: {reason}\n")
    sys.stdout.write(f"sha={sha}\nneeded={'true' if build else 'false'}\n")
    return 0


def cmd_pack(args: argparse.Namespace) -> int:
    output = Path(args.output_dir) / asset_name(args.sha)
    output.parent.mkdir(parents=True, exist_ok=True)
    archive.pack(Path(args.bin_dir), output)
    sys.stdout.write(f"{output} · {output.stat().st_size / 1_000_000:.0f} MB\n")
    return 0


def cmd_publish(args: argparse.Namespace) -> int:
    path = Path(args.dir) / asset_name(args.sha)
    for line in publisher.publish(path, args.sha):
        sys.stdout.write(line + "\n")
    return 0


def cmd_retry(args: argparse.Namespace) -> int:
    sys.stdout.write(publisher.retry(args.run_id, args.retry) + "\n")
    return 0


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="ci_build", description="Build, publish, and install Mac builds of master."
    )
    sub = parser.add_subparsers(dest="command", metavar="command", required=True)

    force = sub.add_parser(
        "force", help="Exit 0 when Cargo needs --force to replace a CI build."
    )
    force.add_argument("-r", "--root", required=True, metavar="DIR")
    force.set_defaults(func=cmd_force)

    install = sub.add_parser(
        "install", help="Install the best CI build; exit 10 when there is none."
    )
    install.add_argument("-C", "--repo", required=True, metavar="DIR")
    install.add_argument("-o", "--result", default="", metavar="PATH")
    install.add_argument("-r", "--root", required=True, metavar="DIR")
    install.set_defaults(func=cmd_install)

    mode = sub.add_parser(
        "mode", help="Print ci or source for this checkout, without the network."
    )
    mode.add_argument("-C", "--repo", required=True, metavar="DIR")
    mode.set_defaults(func=cmd_mode)

    needed = sub.add_parser("needed", help="Tell CI whether HEAD needs a build.")
    needed.add_argument("-C", "--repo", default=".", metavar="DIR")
    needed.set_defaults(func=cmd_needed)

    pack = sub.add_parser("pack", help="Pack the four release binaries.")
    pack.add_argument("-b", "--bin-dir", required=True, metavar="DIR")
    pack.add_argument("-o", "--output-dir", required=True, metavar="DIR")
    pack.add_argument("-s", "--sha", required=True, metavar="SHA")
    pack.set_defaults(func=cmd_pack)

    publish = sub.add_parser("publish", help="Upload one packed build and prune.")
    publish.add_argument("-d", "--dir", required=True, metavar="DIR")
    publish.add_argument("-s", "--sha", required=True, metavar="SHA")
    publish.set_defaults(func=cmd_publish)

    retry = sub.add_parser(
        "retry", help="Start another CI run if the build never got a runner."
    )
    retry.add_argument("-i", "--run-id", required=True, type=int, metavar="ID")
    retry.add_argument("-n", "--retry", default=0, type=int, metavar="COUNT")
    retry.set_defaults(func=cmd_retry)
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    args = _build_parser().parse_args(argv)
    try:
        return args.func(args)
    except (publisher.PublishError, GitError, ValueError) as exc:
        sys.stderr.write(f"ci_build: {exc}\n")
        return 1


if __name__ == "__main__":
    sys.exit(main())
