"""Sort a crate's source files by whether a normal build can reach them.

Cargo verifies a package by compiling it on one platform without `cfg(test)`,
so it notices neither test-only files in the archive nor a missing module that
only another platform compiles. Both questions need the module tree. This
walks out-of-line `mod name;` declarations from the crate roots and treats a
declaration as test-only when its `cfg` can never hold while `test` is off.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
import re


# A quick filter: files without this never need the lexer below.
_CANDIDATE_RE = re.compile(r"\bmod\s+(?:r#)?\w+\s*;")
_LEXEME_RE = re.compile(
    r"""
      (?P<comment>//[^\n]*|/\*.*?\*/)
    | (?P<raw>\bb?r(?P<hashes>\#*)".*?"(?P=hashes))
    | (?P<string>b?"(?:\\.|[^"\\])*")
    | (?P<char>b?'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^'\\\n])')
    """,
    re.DOTALL | re.VERBOSE,
)
_ATTRIBUTE = r"\#\[(?:[^\[\]]|\[[^\[\]]*\])*\]"
_STRUCTURE_RE = re.compile(
    rf"(?P<attributes>(?:{_ATTRIBUTE}\s*)*)"
    r"(?:\bpub(?:\s*\([^)]*\))?\s+)?\bmod\s+(?:r\#)?(?P<name>\w+)\s*(?P<end>[;{])"
    r"|(?P<brace>[{}])"
)
_PATH_RE = re.compile(r"#\[\s*path\s*=\s*\"(?P<path>[^\"]*)\"\s*\]")
_CFG_RE = re.compile(r"#!?\[\s*cfg\s*\((?P<expression>.*)\)\s*\]", re.DOTALL)
_CFG_TOKEN_RE = re.compile(r"\w+|\"[^\"]*\"|[(),=]")


@dataclass
class ModuleFiles:
    """Root-relative paths of the files a crate's module tree reaches."""

    shipped: set[str] = field(default_factory=set)
    test_only: set[str] = field(default_factory=set)
    unresolved: list[str] = field(default_factory=list)


def _blank_literals(source: str) -> str:
    """Drop comments and literals, keeping short strings for attributes."""

    def replace(match: re.Match[str]) -> str:
        if match.lastgroup == "string" and "\n" not in match.group():
            text = match.group()
            return text if not re.search(r"[{};\[\]]", text) else '""'
        return " " if match.group("comment") else '""'

    return _LEXEME_RE.sub(replace, source)


def _cfg_without_test(expression: str) -> bool | None:
    """Evaluate a `cfg` with `test` off; None when the platform decides."""
    tokens = _CFG_TOKEN_RE.findall(expression)
    position = 0

    def parse() -> bool | None:
        nonlocal position
        name = tokens[position]
        position += 1
        if position < len(tokens) and tokens[position] == "(":
            position += 1
            values = []
            while tokens[position] != ")":
                values.append(parse())
                if tokens[position] == ",":
                    position += 1
            position += 1
            if name == "not":
                return None if values[0] is None else not values[0]
            decisive = name == "any"
            if decisive in values:
                return decisive
            return None if None in values else not decisive
        if position < len(tokens) and tokens[position] == "=":
            position += 2
            return None
        return False if name == "test" else None

    return parse()


def is_test_only(attributes: str) -> bool:
    """Whether any `cfg` among the attributes rules out a normal build."""
    return any(
        (match := _CFG_RE.fullmatch(attribute)) is not None
        and _cfg_without_test(match.group("expression")) is False
        for attribute in re.findall(_ATTRIBUTE, attributes)
    )


def _child_modules(
    source: str, file: Path, *, owns_directory: bool
) -> list[tuple[list[Path], bool]]:
    """Return each out-of-line child's candidate paths and test-only flag."""
    children: list[tuple[list[Path], bool]] = []
    module_directory = file.parent if owns_directory else file.with_suffix("")
    # One entry per open brace: the inline module it opens, or None.
    scopes: list[tuple[str, bool] | None] = []
    for match in _STRUCTURE_RE.finditer(_blank_literals(source)):
        if match.group("brace") == "}":
            if scopes:
                scopes.pop()
            continue
        if match.group("brace") == "{":
            scopes.append(None)
            continue
        name, attributes = match.group("name"), match.group("attributes")
        test_only = is_test_only(attributes)
        if match.group("end") == "{":
            scopes.append((name, test_only))
            continue
        inline = [scope for scope in scopes if scope is not None]
        directory = module_directory.joinpath(*(scope[0] for scope in inline))
        test_only = test_only or any(scope[1] for scope in inline)
        if path := _PATH_RE.search(attributes):
            base = directory if inline else file.parent
            candidates = [base / path.group("path")]
        else:
            candidates = [directory / f"{name}.rs", directory / name / "mod.rs"]
        children.append((candidates, test_only))
    return children


def module_files(root: Path, crate_roots: list[Path]) -> ModuleFiles:
    """Walk the module trees below `crate_roots`, relative to `root`."""
    root = root.resolve()
    result = ModuleFiles()
    pending = [(path.resolve(), False, True) for path in crate_roots]
    while pending:
        file, test_only, owns_directory = pending.pop()
        relative = file.relative_to(root).as_posix()
        if relative in result.shipped or (test_only and relative in result.test_only):
            continue
        # A file both trees reach ships, whichever tree found it first.
        result.test_only.discard(relative)
        (result.test_only if test_only else result.shipped).add(relative)
        source = file.read_text(encoding="utf-8")
        if _CANDIDATE_RE.search(source) is None:
            continue
        for candidates, child_test_only in _child_modules(
            source, file, owns_directory=owns_directory
        ):
            child = next((path for path in candidates if path.is_file()), None)
            if child is None:
                result.unresolved.append(f"{relative}: {candidates[0].name}")
                continue
            child = child.resolve()
            # `#[path]` targets and mod.rs files own their directory.
            owns = child.name == "mod.rs" or len(candidates) == 1
            pending.append((child, test_only or child_test_only, owns))
    return result
