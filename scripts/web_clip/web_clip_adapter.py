#!/usr/bin/env python3
"""Pinned web-clip adapter for `bob ref create` (adapter protocol v1).

The Rust side writes one compact JSON request to this script's stdin and
closes it. This script writes exactly one JSON response to stdout and logs
to stderr. It exits 0 whenever it wrote a response, whether ``ok`` is true
or false. Every request carries ``"protocol": 1``.

Ops:

- ``ping``: no auth, no network. Reports the interpreter, pinned
  dependency versions, the discovered browser, headed capability, and
  bundled fonts.
- ``capture``: launch Chrome (headless, with a headed Xvfb fallback on bot
  challenges), snapshot a stable DOM, run vendored Defuddle in isolation,
  layer metadata, check fidelity, sanitize with ``nh3``, localize images,
  and print a reader PDF via the bundled template renderer. Optional
  ``"render": false`` writes ``article.json`` and ``assets/`` then skips
  printing (``pdf_bytes`` is null; the response adds ``article_json``).
- ``compose``: typeset ordered ``article.json`` parts into one collection
  PDF (opening page, linked contents, a fresh page and bookmark per part).
- ``diagrams``: render up to 200 Mermaid sources in one offline Chrome page
  as fitted vector PDFs with per-diagram error isolation.
- ``render``: print one Bob-built ``article.json`` offline (no network,
  no Defuddle, no fidelity verdict). ``podcast_episode`` payloads print as
  episode dossiers; ``audiobook`` payloads print as Book Dossiers;
  ``youtube_video`` payloads print as Video Dossiers.

Siblings loaded at runtime (same directory, on ``sys.path``):

- ``snapshot.js``: in-page probe and snapshot code (``window.__bobClip``).
- ``web_clip_render.py``: reader renderer (Pillow image normalization,
  ``template/reader.css`` print template, bundled ``fonts/``).
- ``diagram_render.py``: offline Mermaid renderer (vendored bundle and static TTF).
- ``vendor/defuddle.full.js``: pinned Defuddle UMD bundle.
- ``vendor/mermaid.min.js``: pinned Mermaid IIFE bundle.

Run ``python3 -m py_compile`` plus ``--self-test`` via
``just check-web-clip-adapter``.
"""

# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright==1.62.0", "pillow==12.3.0", "nh3==0.3.7", "fonttools==4.64.0"]
# [tool.uv]
# exclude-newer = "2026-09-01T00:00:00Z"
# ///

from __future__ import annotations

import base64
import datetime
import hashlib
import html as html_module
import ipaddress
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
import traceback
import unicodedata
from urllib.parse import urljoin, urlsplit

PROTOCOL_VERSION = 1
DEFUDDLE_VERSION = "0.19.4"
MERMAID_VERSION = "12.2.0"
MERMAID_SHA256 = "a8a6a6f805b074a8261a2825c86f99c8054acb3b35f50bb7e24a4f9f2c3c3b9f"

WEB_CLIP_DIR = os.path.dirname(os.path.abspath(__file__))
SNAPSHOT_JS_PATH = os.path.join(WEB_CLIP_DIR, "snapshot.js")
# Byte-identical payloads moved to the `bob-obsidian-assets` crate. Installed
# copies live next to this script; direct source execution falls back to the
# crate's repository locations.
ASSETS_CRATE_DIR = os.path.normpath(
    os.path.join(WEB_CLIP_DIR, "..", "..", "crates", "bob-obsidian-assets"))
ASSETS_VENDOR_DIR = os.path.join(
    ASSETS_CRATE_DIR, "scripts", "web_clip", "vendor")
ASSETS_FONTS_DIR = os.path.join(
    ASSETS_CRATE_DIR, "scripts", "web_clip", "fonts")
ASSETS_PRINT_FONTS_DIR = os.path.join(
    ASSETS_CRATE_DIR, "assets", "print_fonts")


def _first_existing(*paths: str) -> str:
    """Return the first existing path, or the installed candidate."""
    for path in paths:
        if os.path.isfile(path) or os.path.isdir(path):
            return path
    return paths[0] if paths else ""


def vendor_path(name: str) -> str:
    """Return the installed vendor file, falling back to the assets crate."""
    if not name or name in (".", "..") or "/" in name or "\\" in name:
        return os.path.join(WEB_CLIP_DIR, "vendor", name)
    return _first_existing(
        os.path.join(WEB_CLIP_DIR, "vendor", name),
        os.path.join(ASSETS_VENDOR_DIR, name),
    )


def reader_font_source_path(name: str) -> str:
    """Return the installed reader font, falling back to the assets crate."""
    if not name or name in (".", "..") or "/" in name or "\\" in name:
        return os.path.join(WEB_CLIP_DIR, "fonts", name)
    return _first_existing(
        os.path.join(WEB_CLIP_DIR, "fonts", name),
        os.path.join(ASSETS_FONTS_DIR, name),
        os.path.join(ASSETS_PRINT_FONTS_DIR, name),
    )


DEFUDDLE_JS_PATH = _first_existing(
    os.path.join(WEB_CLIP_DIR, "vendor", "defuddle.full.js"),
    os.path.join(ASSETS_VENDOR_DIR, "defuddle.full.js"),
)
MERMAID_JS_PATH = _first_existing(
    os.path.join(WEB_CLIP_DIR, "vendor", "mermaid.min.js"),
    os.path.join(ASSETS_VENDOR_DIR, "mermaid.min.js"),
)

OVERALL_TIMEOUT_SECS = 150
GOTO_TIMEOUT_MS = 45000
POLL_MAX_SECS = 20
POLL_INTERVAL_SECS = 0.25
STABLE_SECS = 1.0
LAZY_MAX_SECS = 12
HEADED_WAIT_SECS = 30
REQUEST_TIMEOUT_MS = 15000
IMAGE_MAX_BYTES = 15 * 1024 * 1024
IMAGES_TOTAL_MAX_BYTES = 60 * 1024 * 1024
PDF_MAX_BYTES = 95 * 1024 * 1024
# Match src/native/highlights_ref/fetch.rs: walk this many hops, then refuse.
MAX_FETCH_REDIRECTS = 10
PDF_WARN_BYTES = 50 * 1024 * 1024
FIXTURE_HOST = "fixture.bob-clip.invalid"

BROWSER_CANDIDATE_PATHS = (
    "/opt/google/chrome/chrome",
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
)

CHROME_ARGS = ["--disable-blink-features=AutomationControlled"]
# The single automation-related switch exists only because openai.com tears
# down its own DOM when navigator.webdriver is true (measured 2026-10-01).

BLOCKED_NETWORKS = [
    ipaddress.ip_network(cidr)
    for cidr in (
        "127.0.0.0/8",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "0.0.0.0/8",
        "100.64.0.0/10",
        "192.0.0.0/24",
        "192.0.2.0/24",
        "198.51.100.0/24",
        "203.0.113.0/24",
        "224.0.0.0/4",
        "240.0.0.0/4",
        "255.255.255.255/32",
        "::1/128",
        "::/128",
        "fe80::/10",
        "fc00::/7",
        "ff00::/8",
        "2001:db8::/32",
    )
]


class AdapterFail(Exception):
    """A controlled adapter failure: print an ``ok:false`` response."""

    def __init__(self, kind: str, message: str, hint: str | None = None) -> None:
        super().__init__(message)
        self.kind = kind
        self.message = message
        self.hint = hint


class GuardedFetchError(Exception):
    """A page-derived URL resolved to a private host or a redirect loop."""


def _table_settings(request: dict) -> dict:
    """Validate optional print-table settings and apply protocol defaults."""
    if "tables" not in request:
        return {"layout": "auto", "prose_words": 12}
    value = request["tables"]
    if not isinstance(value, dict):
        raise AdapterFail("invalid_request", "tables must be an object")
    layout = value.get("layout", "auto")
    if not isinstance(layout, str) or layout.strip().lower() not in (
            "auto", "records", "grid"):
        raise AdapterFail(
            "invalid_request", "tables.layout must be auto, records, or grid")
    prose_words = value.get("prose_words", 12)
    if (isinstance(prose_words, bool) or not isinstance(prose_words, int)
            or not 1 <= prose_words <= 200):
        raise AdapterFail(
            "invalid_request", "tables.prose_words must be an integer from 1 to 200")
    return {"layout": layout.strip().lower(), "prose_words": prose_words}


def error_response(
    op: str, kind: str, message: str, hint: str | None = None
) -> dict:
    """Shape an ``ok:false`` protocol response."""
    error: dict = {"kind": kind, "message": message}
    if hint is not None:
        error["hint"] = hint
    return {"protocol": PROTOCOL_VERSION, "ok": False, "op": op, "error": error}


def log(message: str) -> None:
    """Write a debug line to stderr (stdout carries only the response)."""
    sys.stderr.write(f"web-clip: {message}\n")


BLOCKED_HINT = (
    "this site blocks headless browsers; rerun on a host that can run "
    "headed Chrome (Linux with Xvfb such as athena, or the Mac), or save "
    "the page from your browser and pass --html FILE"
)
CHALLENGE_STUCK_HINT = (
    "the bot challenge did not clear; save the page from your browser "
    "and pass --html FILE"
)
LOGIN_HINT = (
    "the page needs a login this tool will not perform; save the page "
    "from your browser (logged in) and pass --html FILE"
)
BROWSER_HINT = "install Google Chrome or set BOB_CHROME=/path/to/chrome"
THIN_HINT = "retry with --html from a browser-saved page, or accept that the page is not an article"


def _package_version(name: str) -> str:
    """Best-effort version lookup: ``"unknown"`` when it fails."""
    try:
        from importlib import metadata

        return metadata.version(name)
    except Exception:  # noqa: BLE001 - version lookup is best effort
        return "unknown"


# ---------------------------------------------------------------------------
# Date parsing and metadata layering (pure; covered by the self-test).
# ---------------------------------------------------------------------------

_DATE_FORMATS = (
    "%B %d, %Y",
    "%b %d, %Y",
    "%d %B %Y",
    "%d %b %Y",
    "%B %d %Y",
    "%Y-%m-%d",
)


def parse_published(raw: object) -> str | None:
    """Normalize a raw date to ``YYYY-MM-DD``, or ``None`` when unknown."""
    if not isinstance(raw, str):
        return None
    text = raw.strip()
    if not text:
        return None
    iso = re.match(r"^(\d{4})-(\d{2})-(\d{2})", text)
    if iso:
        try:
            datetime.date(int(iso.group(1)), int(iso.group(2)), int(iso.group(3)))
        except ValueError:
            return None
        return f"{iso.group(1)}-{iso.group(2)}-{iso.group(3)}"
    text = re.sub(r"\s+", " ", text)
    text = text.replace("Sept.", "Sep").replace("Sept ", "Sep ")
    for fmt in _DATE_FORMATS:
        try:
            parsed = datetime.datetime.strptime(text, fmt)
        except ValueError:
            continue
        return parsed.strftime("%Y-%m-%d")
    return None


def _norm_key(text: str) -> str:
    """Case-folded, punctuation-stripped comparison key for fuzzy matching."""
    folded = text.casefold()
    stripped = "".join(
        ch for ch in folded if not unicodedata.category(ch).startswith("P")
    )
    return re.sub(r"\s+", " ", stripped).strip()


def strip_site_suffix(title: str) -> str:
    """Remove one trailing ``| Site`` or ``- Site`` suffix, if present."""
    cleaned = re.sub(r"\s+[|\-–—]\s*[^|\-–—]+?\s*$", "", title).strip()
    return cleaned or title


def layer_title(
    h1: str | None,
    og_title: str | None,
    defuddle_title: str | None,
    url_slug: str | None,
) -> tuple[str | None, str | None]:
    """Pick the title; overrides are applied by the caller (source override)."""
    base = og_title or defuddle_title or None
    base_source = "og:title" if og_title else ("defuddle" if defuddle_title else None)
    if h1:
        if base and (
            _norm_key(h1) in _norm_key(base) or _norm_key(base) in _norm_key(h1)
        ):
            return h1, "h1"
        if not base:
            return h1, "h1"
    if base and base_source:
        return strip_site_suffix(base), base_source
    if url_slug:
        return re.sub(r"_+", " ", url_slug).strip().capitalize() or None, "url-slug"
    return None, None


def gist_owner(url: str) -> str | None:
    """Read the owner from a standard owner/id GitHub Gist URL only."""
    try:
        parts = urlsplit(url)
    except ValueError:
        return None
    if (parts.hostname or "").casefold() != "gist.github.com":
        return None
    path = [part for part in parts.path.split("/") if part]
    if len(path) < 2 or not re.fullmatch(r"[A-Za-z0-9-]+", path[0]):
        return None
    return path[0]


def layer_gist_title(files: object) -> tuple[str | None, str | None]:
    """Choose a Gist Markdown H1, or the first file's readable basename.

    Gists can contain several files. A content heading in page order wins;
    when none has an H1, the first file name is the stable fallback.
    """
    if not isinstance(files, list):
        return None, None
    valid_files = [item for item in files if isinstance(item, dict)]
    for item in valid_files:
        headings = item.get("headings")
        if not isinstance(headings, list):
            continue
        for heading in headings:
            if isinstance(heading, str) and heading.strip():
                return heading.strip(), "gist-heading"
    for item in valid_files:
        name = item.get("name")
        if not isinstance(name, str) or not name.strip():
            continue
        filename = name.strip().rsplit("/", 1)[-1]
        stem = re.sub(r"\.[^.]+$", "", filename)
        readable = re.sub(r"[-_]+", " ", stem).strip()
        if readable:
            return readable, "gist-filename"
    return None, None


def _handle_key(name: str) -> str:
    return name.strip().casefold().lstrip("@").strip()


def layer_author(
    jsonld_author: str | None,
    meta_author: str | None,
    byline: str | None,
    defuddle_author: str | None,
    embed_authors: list[str],
) -> tuple[str | None, str | None]:
    """Pick the author, discarding candidates owned by embedded posts."""
    blocked = {_handle_key(name) for name in embed_authors if name}

    def usable(candidate: str | None) -> str | None:
        if not candidate:
            return None
        text = re.sub(r"^\s*By\s+", "", candidate.strip()).strip()
        if not text or _handle_key(text) in blocked:
            return None
        return text

    for candidate, source in (
        (jsonld_author, "json-ld"),
        (meta_author, "meta"),
        (byline, "byline"),
        (defuddle_author, "defuddle"),
    ):
        picked = usable(candidate)
        if picked:
            return picked, source
    return None, None


def layer_published(
    jsonld_date: str | None,
    article_time: str | None,
    visible_dates: list[str],
    defuddle_published: str | None,
    embed_dates: list[str],
) -> tuple[str | None, str | None]:
    """Pick the publish date; Defuddle loses to dates found inside embeds."""
    for raw, source in (
        [(jsonld_date, "json-ld"), (article_time, "article:published_time")]
        + [(raw, "visible-date") for raw in visible_dates]
    ):
        parsed = parse_published(raw)
        if parsed:
            return parsed, source
    if defuddle_published:
        candidate = parse_published(defuddle_published)
        if candidate:
            for raw in embed_dates:
                if parse_published(raw) == candidate:
                    return None, None
            return candidate, "defuddle"
    return None, None


def layer_site(
    og_site: str | None, defuddle_site: str | None, host: str
) -> tuple[str, str]:
    """Pick the site name, falling back to the URL host."""
    if og_site:
        return og_site, "og:site_name"
    if defuddle_site:
        return defuddle_site, "defuddle"
    return host, "host"


def url_slug(url: str) -> str:
    """Last resort title words: snake_case of the last URL path segment."""
    try:
        path = urlsplit(url).path
    except ValueError:
        return ""
    parts = [part for part in path.split("/") if part]
    slug = parts[-1] if parts else ""
    slug = re.sub(r"\.(html?|php|aspx?|shtml)$", "", slug, flags=re.IGNORECASE)
    slug = re.sub(r"[^0-9A-Za-z]+", "_", slug).strip("_").lower()
    return slug[:80]


# ---------------------------------------------------------------------------
# Text cleanup and sanitizing (pure; covered by the self-test).
# ---------------------------------------------------------------------------

_ZERO_WIDTH_RE = re.compile("[\u200b-\u200d\u2060\ufeff\u00ad]")
_OPEN_SUFFIX_RE = re.compile(r" \((opens in a new (?:window|tab))\)", re.IGNORECASE)

_TEXT_TAGS = {
    "p", "h1", "h2", "h3", "h4", "h5", "h6",
    "ul", "ol", "li", "dl", "dt", "dd",
    "table", "thead", "tbody", "tfoot", "tr", "th", "td",
    "caption", "colgroup", "col",
    "pre", "code", "blockquote", "q",
    "figure", "figcaption",
    "details", "summary", "time", "abbr", "mark",
    "sub", "sup", "br", "hr",
    "img", "a",
    "div", "span", "section",
    "kbd", "samp", "var", "cite", "dfn", "small",
    "strong", "em", "b", "i", "u", "s", "del", "ins", "wbr",
}
_MATHML_TAGS = {
    "math", "mi", "mn", "mo", "mrow", "msup", "msub", "msubsup",
    "mfrac", "msqrt", "mroot", "mtable", "mtr", "mtd", "mtext",
    "mspace", "menclose", "maction", "semantics", "annotation",
    "annotation-xml",
}
_SVG_TAGS = {
    "svg", "g", "defs", "use", "symbol", "title", "desc",
    "circle", "ellipse", "line", "path", "polygon", "polyline",
    "rect", "text", "tspan", "stop", "linearGradient",
    "radialGradient", "clipPath", "mask", "pattern", "marker",
}
_SVG_ATTRS = {
    "viewBox", "width", "height", "fill", "stroke", "stroke-width",
    "cx", "cy", "r", "x", "y", "x1", "y1", "x2", "y2", "d",
    "points", "transform", "opacity", "fill-opacity",
    "stroke-opacity", "font-size", "text-anchor", "offset",
    "stop-color", "stroke-linecap", "stroke-linejoin",
}


_PRE_CODE_BLOCK_RE = re.compile(
    r"<pre\b([^>]*)>\s*<code\b([^>]*)>(.*?)</code>\s*</pre>",
    re.IGNORECASE | re.DOTALL,
)
_CLASS_ATTR_RE = re.compile(
    r"""\bclass\s*=\s*(?:"([^"]*)"|'([^']*)')""",
    re.IGNORECASE,
)
_LANGUAGE_TOKEN_RE = re.compile(r"(?:^|\s)(language-[\w+-]+)(?:\s|$)")


def _language_class(attrs: str) -> str | None:
    """Return the first ``language-*`` class in an HTML attribute string."""
    match = _CLASS_ATTR_RE.search(attrs)
    if match is None:
        return None
    classes = match.group(1) if match.group(1) is not None else match.group(2)
    found = _LANGUAGE_TOKEN_RE.search(classes or "")
    return found.group(1) if found else None


def _normalize_code_text(text: str) -> str:
    """Match Defuddle's code-text cleanup enough to key language restore."""
    text = html_module.unescape(re.sub(r"<[^>]+>", "", text))
    text = text.replace("\t", "    ").replace("\xa0", " ")
    return re.sub(r"\n{3,}", "\n\n", text).strip()


def restore_code_languages(source_html: str, extracted_html: str) -> str:
    """Re-apply ``language-*`` classes Defuddle dropped, keyed by code text."""
    by_text: dict[str, str] = {}
    for match in _PRE_CODE_BLOCK_RE.finditer(source_html):
        language = (_language_class(match.group(1))
                    or _language_class(match.group(2)))
        if language is None:
            continue
        key = _normalize_code_text(match.group(3))
        if key:
            by_text[key] = language
    if not by_text:
        return extracted_html

    def restore(match: re.Match[str]) -> str:
        pre_attrs, code_attrs, body = match.group(1), match.group(2), match.group(3)
        if _language_class(pre_attrs) or _language_class(code_attrs):
            return match.group(0)
        language = by_text.get(_normalize_code_text(body))
        if language is None:
            return match.group(0)
        if _CLASS_ATTR_RE.search(code_attrs):
            def add_class(attr: re.Match[str]) -> str:
                classes = attr.group(1)
                if classes is None:
                    classes = attr.group(2) or ""
                if _LANGUAGE_TOKEN_RE.search(classes):
                    return attr.group(0)
                merged = f"{classes} {language}".strip()
                return f'class="{merged}"'

            code_attrs = _CLASS_ATTR_RE.sub(add_class, code_attrs, count=1)
        else:
            code_attrs += f' class="{language}"'
        return f"<pre{pre_attrs}><code{code_attrs}>{body}</code></pre>"

    return _PRE_CODE_BLOCK_RE.sub(restore, extracted_html)


def sanitize_html(dirty: str) -> str:
    """Filter Defuddle HTML through the ``nh3`` allowlist."""
    import nh3

    tags = _TEXT_TAGS | _MATHML_TAGS | _SVG_TAGS
    attributes: dict[str, set[str]] = {
        "a": {"href", "title"},
        "img": {"src", "alt", "title", "width", "height"},
        "pre": {"class"},
        "code": {"class"},
        "th": {"colspan", "rowspan", "scope"},
        "td": {"colspan", "rowspan"},
        "time": {"datetime"},
        "abbr": {"title"},
        "ol": {"start", "type"},
        "li": {"value"},
        "*": {"id"},
    }
    for tag in _SVG_TAGS:
        attributes[tag] = set(_SVG_ATTRS)
    # snapshot.js marks live SVGs; sanitize runs before localization, so
    # the marker has to survive nh3 or inline SVGs are never externalized.
    attributes["svg"].add("data-bob-svg")
    return nh3.clean(
        dirty,
        tags=tags,
        attributes=attributes,
        url_schemes={"http", "https", "mailto"},
        link_rel=None,
    )


def strip_tags(markup: str) -> str:
    """Best-effort visible text of an HTML fragment for word counts."""
    text = re.sub(r"<[^>]*>", " ", markup)
    return html_module.unescape(text)


def html_word_count(markup: str) -> int:
    """Count whitespace-separated words in an HTML fragment."""
    return len([word for word in strip_tags(markup).split() if word])


def count_tag(markup: str, tag: str) -> int:
    """Count opening tags (case-insensitive) in an HTML fragment."""
    return len(re.findall(rf"<{tag}\b", markup, flags=re.IGNORECASE))


def clean_text_html(content: str, title: str | None) -> tuple[str, bool]:
    """Drop a title-repeating lead heading and invisible characters."""
    dropped = False
    if title:
        lead = re.match(
            r"\s*<(h[1-6])[^>]*>(.*?)</\1>\s*", content, flags=re.DOTALL
        )
        if lead and _norm_key(strip_tags(lead.group(2))) == _norm_key(title):
            content = content[lead.end():]
            dropped = True
    content = _ZERO_WIDTH_RE.sub("", content)
    content = _OPEN_SUFFIX_RE.sub("", content)
    return content, dropped


def fidelity_verdict(
    page_counts: dict, kept_counts: dict
) -> tuple[str, list[str], AdapterFail | None]:
    """Grade the extraction against the live-page counts."""
    warnings: list[str] = []
    page_words = page_counts.get("words", 0)
    kept_words = kept_counts.get("words", 0)
    if kept_words < 300 and page_words >= 400:
        return (
            "thin",
            warnings,
            AdapterFail(
                "thin",
                f"extraction kept only {kept_words} words from a "
                f"{page_words}-word page",
                THIN_HINT,
            ),
        )
    page_media = page_counts.get("large_media", 0)
    kept_media = kept_counts.get("large_media", 0)
    if kept_media < page_media:
        warnings.append(
            f"page showed {page_media} large images below the title; "
            f"extraction kept {kept_media}"
        )
    page_code = page_counts.get("code_blocks", 0)
    kept_code = kept_counts.get("code_blocks", 0)
    if kept_code < page_code:
        warnings.append(
            f"page showed {page_code} code blocks; extraction kept {kept_code}"
        )
    if page_words > 0 and kept_words < 0.4 * page_words:
        warnings.append(
            f"extraction kept {kept_words} of {page_words} page words "
            "(under 40%)"
        )
    return ("warn" if warnings else "ok", warnings, None)


def classify_probe(probe: dict, cf_mitigated: bool) -> tuple[str, str]:
    """Classify a snapshot.js probe dict: challenged, login, ready, loading."""
    if probe.get("challengeDom") or cf_mitigated:
        return ("challenged", "bot-challenge markers present")
    title = probe.get("title") or ""
    if not title.strip():
        return ("loading", "empty title")
    phrases = probe.get("loginPhrases") or []
    words = probe.get("visibleWords") or 0
    if phrases and words < 300:
        return ("login", f"login-wall phrases: {', '.join(phrases)}")
    return ("ready", "page looks navigable")


# ---------------------------------------------------------------------------
# Private-network guard and browser discovery (ping uses these too).
# ---------------------------------------------------------------------------

# Verdict cache scoped to one capture. The route guard and guarded API
# fetches resolve with getaddrinfo, then Chrome re-resolves on continue;
# a 0-TTL attacker name can still flip public→loopback between those two
# lookups. Pinning the connection to the vetted IP would close that
# window; the residual race is accepted (dns_rebinding_depth = cache_scope).
_host_global_cache: dict[str, bool] = {}
# Self-test seam: hostname → addresses. When set, replaces DNS entirely
# and an unlisted host fails closed.
_resolve_override: dict[str, list[str]] | None = None


def _begin_capture_host_cache() -> None:
    """Drop cached host verdicts so the next capture re-resolves DNS."""
    _host_global_cache.clear()


def _set_resolve_override(mapping: dict[str, list[str]] | None) -> None:
    """Replace DNS for tests; ``None`` restores getaddrinfo."""
    global _resolve_override
    _resolve_override = mapping


def _host_addresses(host: str) -> set[str] | None:
    """Resolved addresses for ``host``, or ``None`` when lookup fails."""
    stripped = host.strip("[]")
    try:
        ipaddress.ip_address(stripped)
        return {stripped}
    except ValueError:
        pass
    if _resolve_override is not None:
        mapped = _resolve_override.get(host.lower())
        return set(mapped) if mapped else None
    try:
        infos = socket.getaddrinfo(host, None, type=socket.SOCK_STREAM)
    except socket.gaierror:
        return None
    addresses = {info[4][0] for info in infos}
    return addresses or None


def host_is_global(host: str) -> bool:
    """Whether every resolved address of ``host`` is a global unicast one."""
    key = host.lower()
    if key in _host_global_cache:
        return _host_global_cache[key]
    addresses = _host_addresses(host)
    if not addresses:
        _host_global_cache[key] = False
        return False
    result = True
    for raw in addresses:
        try:
            addr = ipaddress.ip_address(raw)
        except ValueError:
            result = False
            break
        if any(addr in net for net in BLOCKED_NETWORKS):
            result = False
            break
    _host_global_cache[key] = result
    return result


def _response_header(response, name: str) -> str | None:
    """Read a response header, matching names case-insensitively."""
    headers = getattr(response, "headers", None) or {}
    wanted = name.lower()
    for key, value in headers.items():
        if str(key).lower() == wanted:
            return value
    return None


def _request_host_is_global(url: str) -> bool:
    """Whether ``url`` is http(s) to a host that passes ``host_is_global``."""
    try:
        parts = urlsplit(url)
    except ValueError:
        return False
    if parts.scheme not in ("http", "https") or not parts.hostname:
        return False
    return host_is_global(parts.hostname)


def guarded_fetch(api, url: str, *, method: str = "get", **kwargs):
    """GET/HEAD ``url`` with per-hop ``host_is_global`` checks.

    Playwright's ``APIRequestContext`` is not covered by ``context.route``,
    so image and PDF fetches re-apply the private-network guard themselves.
    Automatic redirects are disabled; each ``Location`` is resolved and
    re-checked, matching the curl walker in
    ``src/native/highlights_ref/fetch.rs``.
    """
    current = url
    extra = dict(kwargs)
    extra["max_redirects"] = 0
    fetch = getattr(api, method)
    for _ in range(MAX_FETCH_REDIRECTS + 1):
        if not _request_host_is_global(current):
            raise GuardedFetchError(
                f"refused a private-network request for {current}")
        response = fetch(current, **extra)
        status = int(getattr(response, "status", 0) or 0)
        if not (300 <= status < 400):
            return response
        location = _response_header(response, "location")
        if not location:
            return response
        current = urljoin(current, location)
    raise GuardedFetchError(f"too many redirects for {url}")


def _chrome_version(executable: str) -> str:
    """Best-effort ``<major>.<minor>.<build>.<patch>`` of a Chrome binary."""
    try:
        proc = subprocess.run(
            [executable, "--version"],
            capture_output=True,
            text=True,
            timeout=15,
        )
    except (OSError, subprocess.SubprocessError):
        return "unknown"
    match = re.search(r"(\d+\.\d+\.\d+\.\d+)", proc.stdout or "")
    return match.group(1) if match else "unknown"


def discover_browser() -> dict | None:
    """Find a usable browser; ``None`` when there is nothing to launch."""
    override = os.environ.get("BOB_CHROME")
    if override:
        if os.path.isfile(override) and os.access(override, os.X_OK):
            return {
                "kind": "chrome",
                "path": override,
                "version": _chrome_version(override),
                "launch": {"executable_path": override},
            }
        log(f"BOB_CHROME={override} is not an executable file")
    for path in BROWSER_CANDIDATE_PATHS:
        if os.path.isfile(path) and os.access(path, os.X_OK):
            return {
                "kind": "chrome",
                "path": path,
                "version": _chrome_version(path),
                "launch": {"channel": "chrome"},
            }
    for bundled in _bundled_chromium_candidates():
        return {
            "kind": "chromium",
            "path": bundled,
            "version": _chrome_version(bundled),
            "launch": {"executable_path": bundled},
        }
    return None


def _bundled_chromium_candidates() -> list[str]:
    """Installed Playwright bundled-Chromium executables, newest first.

    Read from the browser registry on disk so discovery never starts a
    driver (starting one prints shutdown noise and needs a display).
    """
    import glob

    roots = []
    override = os.environ.get("PLAYWRIGHT_BROWSERS_PATH")
    if override:
        roots.append(override)
    else:
        roots.append(os.path.join(os.path.expanduser("~"), ".cache",
                                  "ms-playwright"))
    found = []
    for root in roots:
        for pattern in _bundled_chromium_patterns(root, sys.platform):
            for path in glob.glob(pattern):
                if os.path.isfile(path) and os.access(path, os.X_OK):
                    found.append(path)

    def revision(path: str) -> int:
        match = re.search(r"(?:^|[/\\])chromium-(\d+)(?:[/\\]|$)", path)
        return int(match.group(1)) if match else -1

    return sorted(found, key=revision, reverse=True)


def _bundled_chromium_patterns(root: str, platform: str) -> list[str]:
    """Browser layouts, parameterized so every host can test macOS paths."""
    if platform == "darwin":
        return [
            os.path.join(root, "chromium-*", "chrome-mac-*",
                         "Google Chrome for Testing.app", "Contents", "MacOS",
                         "Google Chrome for Testing"),
            os.path.join(root, "chromium-*", "chrome-mac", "Chromium.app",
                         "Contents", "MacOS", "Chromium"),
        ]
    return [os.path.join(root, "chromium-*", "chrome-linux*", "chrome")]


def headed_capability() -> str | None:
    """Headed fallback the current host can offer: xvfb, display, macos."""
    if sys.platform == "darwin":
        return "macos"
    if sys.platform.startswith("linux"):
        if shutil.which("Xvfb"):
            return "xvfb"
        if os.environ.get("DISPLAY"):
            return "display"
    return None


def _reader_font_dirs() -> list[str]:
    """Installed ``fonts/`` plus the assets-crate source directories."""
    dirs = []
    for candidate in (
        os.path.join(WEB_CLIP_DIR, "fonts"),
        ASSETS_FONTS_DIR,
        ASSETS_PRINT_FONTS_DIR,
    ):
        candidate = os.path.normpath(candidate)
        if os.path.isdir(candidate) and candidate not in dirs:
            dirs.append(candidate)
    return dirs


def available_fonts() -> list[str]:
    """Bundled reader families present next to this script (empty pre-template)."""
    names: list[str] = []
    for directory in _reader_font_dirs():
        try:
            names.extend(os.listdir(directory))
        except OSError:
            pass
    lowered = [name.lower() for name in names]
    found = []
    for prefixes, family in (
        (("sourceserif", "source-serif"), "Source Serif 4"),
        (("inter",), "Inter"),
        (("jetbrainsmono", "jetbrains-mono"), "JetBrains Mono"),
    ):
        if any(name.startswith(prefix)
               for name in lowered for prefix in prefixes):
            found.append(family)
    return found


# ---------------------------------------------------------------------------
def op_ping(request: dict) -> dict:
    """No auth, no network: report versions, browser, and headed support."""
    browser = discover_browser()
    return {
        "protocol": PROTOCOL_VERSION,
        "ok": True,
        "op": "ping",
        "python": ".".join(str(part) for part in sys.version_info[:3]),
        "playwright": _package_version("playwright"),
        "pillow": _package_version("pillow"),
        "nh3": _package_version("nh3"),
        "defuddle": DEFUDDLE_VERSION,
        "mermaid": MERMAID_VERSION,
        "browser": (
            None
            if browser is None
            else {
                "kind": browser["kind"],
                "path": browser["path"],
                "version": browser["version"],
            }
        ),
        "headed": headed_capability() if browser is not None else None,
        "fonts": available_fonts(),
    }


# Browser pipeline (needs Playwright; browser paths stay covered offline).
# ---------------------------------------------------------------------------

CONTEXT_OPTIONS: dict = {
    "viewport": {"width": 1280, "height": 1600},
    "color_scheme": "light",
    "reduced_motion": "reduce",
    "service_workers": "block",
    "accept_downloads": False,
    "locale": "en-US",
}

PRIVATE_HINT = (
    "the URL resolves to a private or local address; captures of "
    "intranet URLs are refused"
)


def _launch_with_fallback(pw, launch_kwargs: dict, *, headless: bool,
                           warnings: list[str], env: dict | None = None):
    """Launch Chromium; retry without the sandbox only when it is missing.

    ``env`` is passed through to the browser process explicitly: the
    driver does not reliably pick up ``os.environ`` changes made after it
    started, so the private Xvfb ``DISPLAY`` must travel this way.
    """
    from playwright.sync_api import Error as PlaywrightError

    args = list(CHROME_ARGS)
    extra: dict = {"env": env} if env is not None else {}
    try:
        return pw.chromium.launch(
            headless=headless,
            chromium_sandbox=True,
            args=args,
            **extra,
            **launch_kwargs,
        )
    except PlaywrightError as exc:
        if "sandbox" not in str(exc).lower():
            raise
        log("sandbox launch failed; retrying with chromium_sandbox=False")
        warnings.append("browser sandbox unavailable; ran without it")
        return pw.chromium.launch(
            headless=headless,
            chromium_sandbox=False,
            args=args,
            **extra,
            **launch_kwargs,
        )


def _start_xvfb() -> tuple[object, str]:
    """Start a private Xvfb display; return ``(proc, ":N")``."""
    for number in range(99, 200):
        socket_path = f"/tmp/.X11-unix/X{number}"
        lock_path = f"/tmp/.X{number}-lock"
        if os.path.exists(socket_path) or os.path.exists(lock_path):
            continue
        display = f":{number}"
        try:
            proc = subprocess.Popen(
                ["Xvfb", display, "-nolisten", "tcp",
                 "-screen", "0", "1440x1000x24"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        except OSError as exc:
            raise AdapterFail("browser", f"could not start Xvfb: {exc}",
                              BROWSER_HINT) from exc
        for _ in range(50):
            if os.path.exists(socket_path):
                break
            if proc.poll() is not None:
                break
            time.sleep(0.1)
        if not os.path.exists(socket_path) or proc.poll() is not None:
            try:
                proc.terminate()
            except OSError:
                pass
            raise AdapterFail("browser",
                              "Xvfb exited before serving its display",
                              BROWSER_HINT)
        # The socket file appears before Xvfb accepts connections; a blind
        # headed launch loses that race, so wait for a real accept.
        import socket as socket_module

        ready_by = time.monotonic() + 5
        connected = False
        while time.monotonic() < ready_by:
            if proc.poll() is not None:
                break
            try:
                probe = socket_module.socket(socket_module.AF_UNIX,
                                             socket_module.SOCK_STREAM)
                try:
                    probe.settimeout(0.5)
                    probe.connect(socket_path)
                    connected = True
                finally:
                    probe.close()
                if connected:
                    return proc, display
            except OSError:
                time.sleep(0.1)
        try:
            proc.terminate()
        except OSError:
            pass
        raise AdapterFail("browser",
                          "Xvfb did not accept connections in time",
                          BROWSER_HINT)
    raise AdapterFail("browser", "no free X11 display for Xvfb (tried :99-:199)",
                      BROWSER_HINT)


def _stop_xvfb(proc: object) -> None:
    try:
        proc.terminate()  # type: ignore[union-attr]
        try:
            proc.wait(timeout=5)  # type: ignore[union-attr]
        except subprocess.SubprocessError:
            proc.kill()  # type: ignore[union-attr]
    except OSError:
        pass


def _same_document(left: str, right: str) -> bool:
    try:
        a, b = urlsplit(left), urlsplit(right)
    except ValueError:
        return False
    return (a.scheme, a.netloc, a.path, a.query) == (
        b.scheme, b.netloc, b.path, b.query)


def _install_guard(context, *, target_url: str, html_bytes: bytes | None,
                   hook, aborted: list[str]) -> None:
    """Abort private-network requests; fulfill replay/hook documents."""

    def _handle(route) -> None:
        request = route.request
        url = request.url
        try:
            parts = urlsplit(url)
        except ValueError:
            route.abort()
            return
        if parts.scheme not in ("http", "https"):
            route.continue_()
            return
        if hook is not None:
            try:
                if hook(route):
                    return
            except Exception as exc:  # noqa: BLE001 - a bad hook must not hang
                log(f"route hook failed for {url}: {exc}")
        if (html_bytes is not None and request.is_navigation_request()
                and _same_document(url, target_url)):
            route.fulfill(
                status=200,
                headers={"content-type": "text/html; charset=utf-8"},
                body=html_bytes,
            )
            return
        host = parts.hostname or ""
        if not host_is_global(host):
            if request.is_navigation_request():
                aborted.append(url)
            route.abort()
            return
        route.continue_()

    context.route("**/*", _handle)


def _private_landing_url(page, nav, fallback_url: str) -> str | None:
    """URL of a private-network hop in the landed navigation, if any.

    ``context.route()`` only sees the first URL of a redirect chain — the
    browser follows server redirects internally — so re-validate the final
    URL and every redirect hop after ``goto``. Fail-closed: any hop that is
    not http(s) to a globally routable host is refused.
    """
    hops: list[str] = []
    request = getattr(nav, "request", None) if nav is not None else None
    seen: set[int] = set()
    while request is not None and id(request) not in seen:
        seen.add(id(request))
        try:
            hops.append(request.url)
        except Exception:  # noqa: BLE001 - best effort
            pass
        request = getattr(request, "redirected_from", None)
    try:
        final_url = page.url
    except Exception:  # noqa: BLE001 - best effort
        final_url = None
    if final_url and final_url not in hops:
        hops.append(final_url)
    if not hops:
        hops.append(fallback_url)
    for hop in hops:
        if not _request_host_is_global(hop):
            return hop
    return None


def _install_ws_guard(context, *, ws_blocked: list[str]) -> None:
    """Block WebSocket handshakes to private-network hosts.

    ``context.route()`` never sees WebSocket handshakes, so install the
    separate ``route_web_socket`` handler next to each ``_install_guard``.
    Sockets to globally routable http(s) hosts are proxied to the server;
    anything else is closed before it connects.
    """

    def _handle_ws(wsroute) -> None:
        try:
            ws_url = wsroute.url
        except Exception:  # noqa: BLE001 - best effort
            ws_url = ""
        try:
            parts = urlsplit(ws_url)
            hostname = parts.hostname or ""
            allowed = (parts.scheme in ("ws", "wss")
                       and bool(hostname)
                       and host_is_global(hostname))
        except (ValueError, AttributeError):  # noqa: BLE001 - fail closed
            allowed = False
        if not allowed:
            try:
                ws_blocked.append(ws_url)
            except Exception:  # noqa: BLE001 - best effort
                pass
            try:
                wsroute.close()
            except Exception:  # noqa: BLE001 - best effort
                pass
            return
        try:
            wsroute.connect_to_server()
        except Exception:  # noqa: BLE001 - best effort
            try:
                wsroute.close()
            except Exception:  # noqa: BLE001 - best effort
                pass

    route_ws = getattr(context, "route_web_socket", None)
    if route_ws is None:
        log("route_web_socket is unavailable; WebSocket guard not installed")
        return
    route_ws("**/*", _handle_ws)


def _watch_popups(context, keep: list) -> dict:
    """Close popups as they open; returns a guard to disarm around new_page.

    The ``page`` event can fire synchronously inside ``new_page()``, before
    the caller can record the intentional page, so callers set
    ``guard["armed"] = False`` around intentional creations.
    """
    guard = {"armed": True}

    def _on_page(page) -> None:
        if guard["armed"] and page not in keep:
            try:
                page.close()
            except Exception:  # noqa: BLE001 - best effort
                pass

    context.on("page", _on_page)
    return guard


def _settle_page(page, snapshot_js: str, *, poll_secs: float) -> dict:
    """Poll the probe, keep the richest healthy snapshot, lazy-load, finish."""
    page.evaluate(snapshot_js)
    best: dict | None = None
    best_words = -1
    last_gain = time.monotonic()
    end_state = "loading"
    reason = "poll exhausted"
    cf_mitigated = False
    deadline = time.monotonic() + poll_secs
    while time.monotonic() < deadline:
        probe = page.evaluate("window.__bobClip.probe()")
        cf_mitigated = cf_mitigated or bool(
            page.evaluate("window.__bobClipCfMitigated === true"))
        state, reason = classify_probe(probe, cf_mitigated)
        end_state = state
        words = probe.get("visibleWords") or 0
        if state == "ready" and words > best_words:
            best = page.evaluate("window.__bobClip.snapshot()")
            best_words = words
            last_gain = time.monotonic()
        if (state == "ready" and best is not None
                and probe.get("articleCandidate")
                and time.monotonic() - last_gain >= STABLE_SECS):
            break
        time.sleep(POLL_INTERVAL_SECS)
    warnings: list[str] = []
    if best is not None and end_state in ("ready", "loading"):
        _lazy_pass(page, best)
        final = page.evaluate("window.__bobClip.snapshot()")
        final_words = final["facts"]["counts"]["words"]
        probe = page.evaluate("window.__bobClip.probe()")
        final_ok = (
            final_words >= 0.8 * best_words
            and bool(probe.get("articleCandidate"))
            and not probe.get("challengeDom")
        )
        if final_ok:
            best = final
        else:
            warnings.append("page decayed after lazy-load; kept the best snapshot")
        end_state = "ready"
    return {"best": best, "end_state": end_state, "reason": reason,
            "warnings": warnings}


def _lazy_pass(page, best: dict) -> None:
    """Bounded scroll/font/image settle so lazy content materializes."""
    _ = best
    end = time.monotonic() + LAZY_MAX_SECS
    page.evaluate(
        "document.querySelectorAll('img').forEach("
        "(i) => { try { i.loading = 'eager'; } catch (e) {} });"
        "document.querySelectorAll('details').forEach((d) => { d.open = true; });"
    )
    height = page.evaluate("document.body ? document.body.scrollHeight : 0") or 0
    step = 0
    while time.monotonic() < end and step * 800 < (height or 0) + 800:
        page.evaluate("(y) => window.scrollTo(0, y)", step * 800)
        step += 1
        time.sleep(0.3)
    page.evaluate(
        "Promise.race([document.fonts.ready.then(() => 1), "
        "new Promise((r) => setTimeout(() => r(0), 5000))])"
    )
    while time.monotonic() < end:
        done = page.evaluate(
            "Array.from(document.images || []).every((i) => i.complete)")
        if done:
            break
        time.sleep(0.25)


def _extract_isolated(context, keep: list, snapshot_html: str,
                      final_url: str, popup_guard: dict | None = None) -> dict:
    """Run vendored Defuddle against the snapshot in an offline page."""
    with open(DEFUDDLE_JS_PATH, encoding="utf-8") as handle:
        defuddle_js = handle.read()
    if popup_guard is not None:
        popup_guard["armed"] = False
    try:
        page = context.new_page()
        keep.append(page)
    finally:
        if popup_guard is not None:
            popup_guard["armed"] = True
    try:
        page.route("**/*", lambda route: route.abort())
        page.goto("about:blank")
        page.evaluate(
            "(markup) => { document.open(); document.write(markup); "
            "document.close(); }",
            snapshot_html,
        )
        page.add_script_tag(content=defuddle_js)
        result = page.evaluate(
            """(url) => {
              // Defuddle 0.19.4 rebuilds every <pre>/<code> and copies
              // language-* only for its highlighter allowlist; mermaid is
              // not on it. data-lang is read without that check and written
              // back as class="language-<name>".
              const languageName = (element) => {
                const fromLang = (element.getAttribute("data-lang")
                  || element.getAttribute("data-language")
                  || "").trim();
                if (fromLang) {
                  return fromLang.replace(/^language-/i, "");
                }
                const fromClass = Array.from(element.classList || [])
                  .find((name) => name.startsWith("language-"));
                return fromClass ? fromClass.slice("language-".length) : "";
              };
              document.querySelectorAll("pre, code").forEach((element) => {
                if (element.getAttribute("data-lang")) {
                  return;
                }
                const language = languageName(element);
                if (language) {
                  element.setAttribute("data-lang", language);
                }
              });
              document.querySelectorAll("pre").forEach((pre) => {
                if (pre.getAttribute("data-lang")) {
                  return;
                }
                const code = pre.querySelector("code");
                const language = languageName(pre)
                  || (code && languageName(code));
                if (language) {
                  pre.setAttribute("data-lang", language);
                }
              });
              return new Defuddle(document, { url }).parse();
            }""", final_url)
    except Exception as exc:  # noqa: BLE001 - mapped to thin below
        raise AdapterFail("thin", f"article extraction failed: {exc}",
                          THIN_HINT) from exc
    finally:
        try:
            page.close()
        except Exception:  # noqa: BLE001 - best effort
            pass
    if not isinstance(result, dict):
        raise AdapterFail("thin", "article extraction returned no content",
                          THIN_HINT)
    log("extraction: isolated Defuddle page")
    return result


# ---------------------------------------------------------------------------
# Image localization.
# ---------------------------------------------------------------------------

_IMG_TAG_RE = re.compile(r"<img\b[^>]*>", re.IGNORECASE)
# Positional attribute scan: a whole-tag ``src=`` search matches the first
# occurrence anywhere, including inside ``data-bob-origin`` query strings
# and ``alt``/``title`` prose, so image URLs are parsed here by attribute
# position instead.
_IMG_ATTR_RE = re.compile(
    r'''\s([a-zA-Z_:][\w:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))''')
_DATA_URI_RE = re.compile(r"^data:([^;,]+)?(;base64)?,(.*)$", re.DOTALL)
_SVG_TAG_RE = re.compile(
    r"""<svg\b[^>]*data-bob-svg\s*=\s*(["']?)1\1[^>]*>.*?</svg>""",
    re.IGNORECASE | re.DOTALL,
)
_DATA_BOB_SVG_ATTR_RE = re.compile(
    r"""\s+data-bob-svg\s*=\s*(["'][^"']*["']|[^\s>]+)""",
    re.IGNORECASE,
)
_CONTENT_TYPE_EXT = {
    "image/jpeg": "jpg",
    "image/png": "png",
    "image/gif": "gif",
    "image/webp": "webp",
    "image/avif": "avif",
    "image/svg+xml": "svg",
}
_PIL_FORMAT_EXT = {
    "JPEG": "jpg",
    "PNG": "png",
    "GIF": "gif",
    "WEBP": "webp",
    "AVIF": "avif",
}


def _img_attr(tag: str, name: str) -> str | None:
    """Read one serialized image attribute, case-insensitively."""
    for match in _IMG_ATTR_RE.finditer(tag):
        if match.group(1).lower() == name:
            return html_module.unescape(next(
                value for value in match.groups()[1:] if value is not None))
    return None


def _set_img_src(tag: str, new_src: str) -> str:
    """Replace the ``src`` attribute value positionally, preserving quotes."""
    for match in _IMG_ATTR_RE.finditer(tag):
        if match.group(1).lower() != "src":
            continue
        for index in (2, 3, 4):
            value = match.group(index)
            if value is None:
                continue
            start, end = match.span(index)
            escaped = html_module.escape(new_src, quote=True)
            if index in (2, 3):
                return tag[:start] + escaped + tag[end:]
            return tag[:start] + f'"{escaped}"' + tag[end:]
    return tag


def decode_data_uri(src: str) -> tuple[bytes, str | None] | None:
    """Split a ``data:`` URI into ``(bytes, mime)``; ``None`` when invalid."""
    match = _DATA_URI_RE.match(src.strip())
    if not match:
        return None
    mime, encoding, payload = match.group(1), match.group(2), match.group(3)
    try:
        if encoding:
            return base64.b64decode(payload, validate=False), mime
        from urllib.parse import unquote_to_bytes

        return unquote_to_bytes(payload), mime
    except (ValueError, base64.binascii.Error):
        return None


def sniff_extension(data: bytes, content_type: str | None) -> str | None:
    """Map bytes (plus a header hint) to an image extension, or ``None``."""
    mime = (content_type or "").split(";")[0].strip().lower()
    if mime in _CONTENT_TYPE_EXT:
        return _CONTENT_TYPE_EXT[mime]
    head = data[:1024].lstrip()
    if head.startswith(b"<svg") or (head.startswith(b"<?xml")
                                    and b"<svg" in data[:4096]):
        return "svg"
    try:
        from PIL import Image

        with Image.open(__import__("io").BytesIO(data)) as img:
            return _PIL_FORMAT_EXT.get((img.format or "").upper())
    except Exception:  # noqa: BLE001 - unknown bytes are not images
        return None


def image_dimensions(data: bytes) -> tuple[int, int] | None:
    """Pixel dimensions of raster bytes; ``None`` for SVG or unknowns."""
    try:
        from PIL import Image

        with Image.open(__import__("io").BytesIO(data)) as img:
            return (int(img.width), int(img.height))
    except Exception:  # noqa: BLE001 - SVG and unknowns have no raster size
        return None


def _clean_inline_svg(markup: str) -> str:
    """Strip active content from an inline SVG before saving it as a file."""
    markup = re.sub(r"<script\b.*?</script\s*>", "", markup,
                    flags=re.IGNORECASE | re.DOTALL)
    markup = re.sub(r"<foreignObject\b.*?</foreignObject\s*>", "", markup,
                    flags=re.IGNORECASE | re.DOTALL)
    markup = re.sub(r"""\s+on[a-zA-Z]+\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)""",
                    "", markup)
    markup = re.sub(r"""\s+(?:xlink:)?href\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)""",
                    "", markup)
    markup = _DATA_BOB_SVG_ATTR_RE.sub("", markup)
    return markup


def _localize_images(api, markup: str, assets_dir: str, page_url: str,
                     deadline: float, warnings: list[str]) -> tuple[str, dict]:
    """Download kept images into ``assets_dir``; drop the ones that fail."""
    manifest = {"total": 0, "kept": 0, "skipped_small": 0, "failed": 0}
    total_bytes = 0
    counter = 0

    def _replace_img(match: re.Match) -> str:
        nonlocal counter, total_bytes
        tag = match.group(0)
        manifest["total"] += 1
        # Positional read: the serialized tag carries data-bob-origin before
        # src, and origin queries or alt/title prose may contain "src=".
        raw_src = _img_attr(tag, "src") or ""
        if time.monotonic() > deadline:
            manifest["failed"] += 1
            warnings.append(f"image skipped past the time budget: {raw_src}")
            return ""
        data: bytes | None = None
        content_type: str | None = None
        if raw_src.startswith("data:"):
            decoded = decode_data_uri(raw_src)
            if decoded is None:
                manifest["failed"] += 1
                warnings.append("dropped an undecodable data: image")
                return ""
            data, content_type = decoded
        elif raw_src.startswith(("http://", "https://")):
            try:
                response = guarded_fetch(
                    api, raw_src,
                    headers={"Referer": page_url},
                    timeout=REQUEST_TIMEOUT_MS,
                )
            except Exception as exc:  # noqa: BLE001 - drop and continue
                manifest["failed"] += 1
                warnings.append(f"dropped image {raw_src}: {exc}")
                return ""
            if response.status >= 400:
                manifest["failed"] += 1
                warnings.append(
                    f"dropped image {raw_src}: HTTP {response.status}")
                return ""
            content_type = (response.headers.get("content-type")
                            or response.headers.get("Content-Type"))
            try:
                data = response.body()
            except Exception as exc:  # noqa: BLE001 - drop and continue
                manifest["failed"] += 1
                warnings.append(f"dropped image {raw_src}: {exc}")
                return ""
        else:
            manifest["failed"] += 1
            warnings.append(f"dropped image with unsupported src: {raw_src}")
            return ""
        if data is None or len(data) > IMAGE_MAX_BYTES:
            manifest["failed"] += 1
            warnings.append(f"dropped oversize image {raw_src[:120]}")
            return ""
        if total_bytes + len(data) > IMAGES_TOTAL_MAX_BYTES:
            manifest["failed"] += 1
            warnings.append("dropped image past the 60 MiB total image budget")
            return ""
        dims = image_dimensions(data)
        if dims is not None and dims[0] < 64 and dims[1] < 64:
            manifest["skipped_small"] += 1
            return ""
        ext = sniff_extension(data, content_type)
        if ext is None:
            manifest["failed"] += 1
            warnings.append(f"dropped image of unknown type {raw_src[:120]}")
            return ""
        counter += 1
        name = f"img-{counter:03d}.{ext}"
        with open(os.path.join(assets_dir, name), "wb") as handle:
            handle.write(data)
        total_bytes += len(data)
        manifest["kept"] += 1
        localized = _set_img_src(tag, f"assets/{name}")
        if raw_src.startswith(("http://", "https://")):
            origin = html_module.escape(raw_src, quote=True)
            # Callable replacement: the origin URL is inserted literally, so
            # a "\1" or "\g" in its query cannot raise invalid group reference.
            localized = re.sub(
                r"<img\b", lambda _m: f'<img data-bob-origin="{origin}"',
                localized, count=1, flags=re.IGNORECASE)
        return localized

    markup = _IMG_TAG_RE.sub(_replace_img, markup)

    svg_counter = 0

    def _replace_svg(match: re.Match) -> str:
        nonlocal svg_counter
        manifest["total"] += 1
        cleaned = _clean_inline_svg(match.group(0))
        svg_counter += 1
        name = f"svg-{svg_counter:03d}.svg"
        with open(os.path.join(assets_dir, name), "w",
                   encoding="utf-8") as handle:
            handle.write(cleaned)
        manifest["kept"] += 1
        return f'<img src="assets/{name}" alt="">'

    markup = _SVG_TAG_RE.sub(_replace_svg, markup)
    markup = _DATA_BOB_SVG_ATTR_RE.sub("", markup)
    return markup, manifest


# ---------------------------------------------------------------------------
# Capture orchestration.
# ---------------------------------------------------------------------------

def _check_deadline(deadline: float) -> None:
    if time.monotonic() > deadline:
        raise AdapterFail("timeout", "capture took longer than 150 s",
                          "retry with --html from a browser-saved page")


def _direct_pdf_response(*, browser_info: dict, mode: str, final_url: str,
                         host: str, overrides: dict, out_pdf: str | None,
                         pdf_bytes: int | None, dry_run: bool) -> dict:
    title = overrides.get("title")
    author = overrides.get("author")
    published = overrides.get("published")
    sources = {}
    if title:
        sources["title"] = "override"
    if author:
        sources["author"] = "override"
    if published:
        sources["published"] = "override"
    return {
        "protocol": PROTOCOL_VERSION,
        "ok": True,
        "op": "capture",
        "kind": "pdf",
        "final_url": final_url,
        "title": title,
        "author": author,
        "published": published,
        "site": host,
        "description": None,
        "metadata_sources": sources,
        "word_count": 0,
        "capture": {
            "browser": browser_info["kind"],
            "browser_version": browser_info["version"],
            "mode": mode,
            "retried_after_challenge": False,
        },
        "fidelity": {
            "status": "ok",
            "page_large_media": 0,
            "kept_large_media": 0,
            "page_code_blocks": 0,
            "kept_code_blocks": 0,
            "page_words": 0,
            "kept_words": 0,
        },
        "images": {"total": 0, "kept": 0, "skipped_small": 0, "failed": 0},
        "pdf_bytes": pdf_bytes,
        "warnings": [],
    }


def _is_pdf_response(response) -> bool:
    try:
        headers = response.headers or {}
    except Exception:  # noqa: BLE001 - treat header failures as non-PDF
        return False
    ctype = headers.get("content-type", "")
    return "application/pdf" in ctype.lower()


def _probe_pdf(api, url: str) -> bool:
    """HEAD (falling back to ranged GET) to spot PDF URLs before navigating."""
    try:
        response = guarded_fetch(
            api, url, method="head", timeout=REQUEST_TIMEOUT_MS)
        if response.status < 400:
            return _is_pdf_response(response)
    except GuardedFetchError:
        return False
    except Exception:  # noqa: BLE001 - fall back to a ranged GET
        pass
    try:
        response = guarded_fetch(
            api, url, method="get",
            headers={"Range": "bytes=0-0"},
            timeout=REQUEST_TIMEOUT_MS)
        return _is_pdf_response(response)
    except GuardedFetchError:
        return False
    except Exception:  # noqa: BLE001 - navigation will surface real errors
        return False


def _download_remote_pdf(api, url: str, out_pdf: str) -> int:
    try:
        response = guarded_fetch(api, url, timeout=60000)
    except GuardedFetchError as exc:
        raise AdapterFail("network", str(exc), PRIVATE_HINT) from exc
    except Exception as exc:  # noqa: BLE001 - network failure
        raise AdapterFail("network", f"could not download the PDF: {exc}",
                          PRIVATE_HINT) from exc
    if response.status >= 400:
        raise AdapterFail("network", f"server returned HTTP {response.status}",
                          PRIVATE_HINT)
    try:
        body = response.body()
    except Exception as exc:  # noqa: BLE001 - truncated download
        raise AdapterFail("network", f"could not read the PDF: {exc}",
                          PRIVATE_HINT) from exc
    if len(body) > PDF_MAX_BYTES:
        raise AdapterFail(
            "render", "the source PDF is larger than 95 MiB",
            "vault sync refuses files of 95 MiB or more")
    with open(out_pdf, "wb") as handle:
        handle.write(body)
    return len(body)


def run_capture(request: dict, *, allow_headed: bool = True,
                route_hook=None) -> tuple[dict, dict]:
    """Run one capture request; return ``(response, debug)``.

    ``route_hook`` is a test seam: ``hook(route) -> True`` fulfills the
    request itself (fixtures), ``False`` falls through to the guard.
    """
    from playwright.sync_api import (
        Error as PlaywrightError,
        TimeoutError as PlaywrightTimeoutError,
        sync_playwright,
    )

    start = time.monotonic()
    deadline = start + OVERALL_TIMEOUT_SECS
    debug: dict = {"images": {}, "fidelity": {}, "mode": None}
    warnings: list[str] = []
    tables = _table_settings(request)

    url = request.get("url")
    if not isinstance(url, str):
        raise AdapterFail("invalid_request", "capture request needs a url")
    try:
        parts = urlsplit(url)
    except ValueError as exc:
        raise AdapterFail("invalid_request", f"unparsable URL: {exc}") from exc
    if parts.scheme not in ("http", "https") or not parts.hostname:
        raise AdapterFail("invalid_request",
                          "only http(s) URLs with a host can be captured")
    host = parts.hostname
    workdir = request.get("workdir")
    if not isinstance(workdir, str) or not os.path.isabs(workdir):
        raise AdapterFail("invalid_request",
                          "capture request needs an absolute workdir")
    render_value = request.get("render", None)
    if render_value is None or render_value is True:
        should_render = True
    elif render_value is False:
        should_render = False
    else:
        raise AdapterFail("invalid_request", "render must be a boolean")
    out_pdf = request.get("out_pdf")
    if should_render:
        if not isinstance(out_pdf, str):
            raise AdapterFail("invalid_request",
                              "capture request needs an out_pdf path")
    elif out_pdf is not None and not isinstance(out_pdf, str):
        raise AdapterFail("invalid_request", "out_pdf must be a path")
    dry_run = bool(request.get("dry_run", False))
    html_path = request.get("html_path")
    html_bytes: bytes | None = None
    if html_path is not None:
        if not isinstance(html_path, str):
            raise AdapterFail("invalid_request", "html_path must be a path")
        try:
            with open(html_path, "rb") as handle:
                html_bytes = handle.read()
        except OSError as exc:
            raise AdapterFail("invalid_request",
                              f"html file not found: {exc}") from exc
    overrides = request.get("overrides") or {}
    if not isinstance(overrides, dict):
        raise AdapterFail("invalid_request", "overrides must be an object")
    for key in ("title", "author", "published"):
        if overrides.get(key) is not None and not isinstance(
                overrides.get(key), str):
            raise AdapterFail("invalid_request",
                              f"override {key} must be a string or null")

    os.makedirs(workdir, mode=0o700, exist_ok=True)
    assets_dir = os.path.join(workdir, "assets")
    os.makedirs(assets_dir, exist_ok=True)
    # Chrome's profile and socket paths break under SASE's deep per-agent
    # TMPDIR, so keep everything under the short scratch directory.
    os.environ["TMPDIR"] = workdir

    try:
        with open(SNAPSHOT_JS_PATH, encoding="utf-8") as handle:
            snapshot_js = handle.read()
    except OSError as exc:
        raise AdapterFail("internal",
                          f"snapshot.js is missing: {exc}") from exc
    if "window.__bobClip" not in snapshot_js:
        raise AdapterFail("internal", "snapshot.js defines no __bobClip")

    # Each capture re-resolves DNS; see _host_global_cache.
    _begin_capture_host_cache()

    # With a route hook (self-test fixtures) the hook fulfills the document
    # before any DNS happens, so skip the fail-fast check; the per-request
    # guard still aborts anything the hook does not serve.
    if html_bytes is None and route_hook is None and not host_is_global(host):
        raise AdapterFail("network",
                          f"{host} resolves to a private or local address",
                          PRIVATE_HINT)

    browser_info = discover_browser()
    if browser_info is None:
        raise AdapterFail("browser",
                          "no usable browser found", BROWSER_HINT)

    with sync_playwright() as pw:
        contexts: list = []
        browser = None
        xvfb_proc = None
        try:
            probe_api_context = pw.request.new_context()
            try:
                if html_bytes is None and _probe_pdf(probe_api_context, url):
                    if dry_run or not isinstance(out_pdf, str):
                        return (_direct_pdf_response(
                            browser_info=browser_info, mode="direct-pdf",
                            final_url=url, host=host, overrides=overrides,
                            out_pdf=out_pdf, pdf_bytes=None, dry_run=True),
                            debug)
                    size = _download_remote_pdf(probe_api_context, url, out_pdf)
                    return (_direct_pdf_response(
                        browser_info=browser_info, mode="direct-pdf",
                        final_url=url, host=host, overrides=overrides,
                        out_pdf=out_pdf, pdf_bytes=size, dry_run=False),
                        debug)
            finally:
                probe_api_context.dispose()

            mode = "headless"
            if html_bytes is not None:
                mode = "html-file"
            browser = _launch_with_fallback(
                pw, browser_info["launch"], headless=True, warnings=warnings)
            context = browser.new_context(**CONTEXT_OPTIONS)
            contexts.append(context)
            keep: list = []
            aborted: list[str] = []
            ws_blocked: list[str] = []
            _install_guard(context, target_url=url, html_bytes=html_bytes,
                           hook=route_hook, aborted=aborted)
            _install_ws_guard(context, ws_blocked=ws_blocked)
            page = context.new_page()
            keep.append(page)
            popup_guard = _watch_popups(context, keep)
            try:
                nav = page.goto(url, wait_until="domcontentloaded",
                                timeout=GOTO_TIMEOUT_MS)
            except PlaywrightTimeoutError as exc:
                raise AdapterFail(
                    "timeout", f"navigation timed out after 45 s: {url}",
                    THIN_HINT) from exc
            except PlaywrightError as exc:
                if aborted:
                    raise AdapterFail(
                        "network",
                        f"refused a private-network request for {url}",
                        PRIVATE_HINT) from exc
                raise AdapterFail("network", f"navigation failed: {exc}",
                                  PRIVATE_HINT) from exc
            if nav is not None and _is_pdf_response(nav):
                if dry_run or not isinstance(out_pdf, str):
                    return (_direct_pdf_response(
                        browser_info=browser_info, mode="direct-pdf",
                        final_url=nav.url or url, host=host,
                        overrides=overrides, out_pdf=out_pdf, pdf_bytes=None,
                        dry_run=True), debug)
                size = _download_remote_pdf(
                    context.request, nav.url or url, out_pdf)
                return (_direct_pdf_response(
                    browser_info=browser_info, mode="direct-pdf",
                    final_url=nav.url or url, host=host,
                    overrides=overrides, out_pdf=out_pdf, pdf_bytes=size,
                    dry_run=False), debug)
            if nav is not None and nav.status is not None and nav.status >= 400:
                if nav.status == 403:
                    # Cloudflare serves its bot challenge as a 403 page;
                    # let the probe and the headed fallback decide.
                    log("navigation returned HTTP 403; treating as a "
                        "possible challenge")
                else:
                    raise AdapterFail(
                        "network", f"server returned HTTP {nav.status}",
                        PRIVATE_HINT)
            cf_headers = {}
            if nav is not None:
                try:
                    headers = nav.headers or {}
                    cf_headers = {
                        key: headers.get(key)
                        for key in ("cf-mitigated", "server") if headers.get(key)
                    }
                except Exception:  # noqa: BLE001 - headers are best effort
                    pass
            debug["nav_headers"] = cf_headers
            if cf_headers.get("cf-mitigated") == "challenge":
                page.evaluate("window.__bobClipCfMitigated = true")
            final_url = page.url or url
            # The route guard only sees the first URL of a redirect chain,
            # so re-validate the landed navigation (skipped for fixture
            # hooks and --html captures, which serve no live network).
            if html_bytes is None and route_hook is None:
                private_hop = _private_landing_url(page, nav, url)
                if private_hop is not None:
                    raise AdapterFail(
                        "network",
                        "refused a private-network navigation "
                        f"for {private_hop}",
                        PRIVATE_HINT)
            debug["ws_blocked"] = ws_blocked

            _check_deadline(deadline)
            settled = _settle_page(page, snapshot_js, poll_secs=POLL_MAX_SECS)
            warnings.extend(settled["warnings"])
            retried = False
            if (settled["end_state"] == "challenged"
                    and html_bytes is None and allow_headed):
                for old in contexts:
                    try:
                        old.close()
                    except Exception:  # noqa: BLE001 - best effort
                        pass
                contexts = []
                try:
                    browser.close()
                except Exception:  # noqa: BLE001 - best effort
                    pass
                browser, mode, xvfb_proc = _launch_headed(
                    pw, browser_info, warnings)
                debug["mode"] = mode
                context = browser.new_context(**CONTEXT_OPTIONS)
                contexts.append(context)
                keep = []
                aborted = []
                ws_blocked = []
                _install_guard(context, target_url=url, html_bytes=None,
                               hook=route_hook, aborted=aborted)
                _install_ws_guard(context, ws_blocked=ws_blocked)
                page = context.new_page()
                keep.append(page)
                popup_guard = _watch_popups(context, keep)
                try:
                    nav = page.goto(url, wait_until="domcontentloaded",
                                    timeout=GOTO_TIMEOUT_MS)
                except PlaywrightTimeoutError as exc:
                    raise AdapterFail(
                        "timeout",
                        f"headed navigation timed out after 45 s: {url}",
                        CHALLENGE_STUCK_HINT) from exc
                except PlaywrightError as exc:
                    raise AdapterFail(
                        "network", f"headed navigation failed: {exc}",
                        CHALLENGE_STUCK_HINT) from exc
                final_url = page.url or url
                if route_hook is None:
                    private_hop = _private_landing_url(page, nav, url)
                    if private_hop is not None:
                        raise AdapterFail(
                            "network",
                            "refused a private-network navigation "
                            f"for {private_hop}",
                            PRIVATE_HINT)
                debug["ws_blocked"] = ws_blocked
                _check_deadline(deadline)
                settled = _settle_page(page, snapshot_js,
                                       poll_secs=HEADED_WAIT_SECS)
                warnings.extend(settled["warnings"])
                retried = True
            if settled["end_state"] == "challenged":
                if html_bytes is not None or not allow_headed:
                    raise AdapterFail("blocked",
                                      "the page still shows a bot challenge",
                                      CHALLENGE_STUCK_HINT)
                raise AdapterFail("blocked",
                                  "the bot challenge did not clear",
                                  CHALLENGE_STUCK_HINT)
            if settled["end_state"] == "login":
                raise AdapterFail("blocked",
                                  f"the page needs a login ({settled['reason']})",
                                  LOGIN_HINT)
            snapshot = settled["best"]
            if snapshot is None:
                raise AdapterFail("thin",
                                  "no readable snapshot settled in time",
                                  THIN_HINT)
            facts = snapshot.get("facts", {})
            counts = facts.get("counts", {})
            meta = facts.get("meta", {})
            jsonld = facts.get("jsonLd", {}) or {}

            _check_deadline(deadline)
            extracted = _extract_isolated(context, keep, snapshot["html"],
                                          final_url, popup_guard)
            content = restore_code_languages(
                snapshot["html"], extracted.get("content") or "")

            slug = url_slug(final_url)
            owner = gist_owner(final_url)
            if owner:
                title, title_source = layer_gist_title(
                    facts.get("gistFiles"))
                if title is None:
                    title, title_source = layer_title(
                        facts.get("h1"), meta.get("ogTitle"),
                        extracted.get("title"), slug)
                author, author_source = owner, "gist-owner"
            else:
                title, title_source = layer_title(
                    facts.get("h1"), meta.get("ogTitle"),
                    extracted.get("title"), slug)
                author, author_source = layer_author(
                    jsonld.get("author"),
                    meta.get("articleAuthor") or meta.get("author"),
                    facts.get("byline"), extracted.get("author"),
                    facts.get("embedAuthors") or [])
            published, published_source = layer_published(
                jsonld.get("datePublished"), meta.get("publishedTime"),
                facts.get("visibleDates") or [],
                extracted.get("published"),
                facts.get("embedDates") or [])
            site, site_source = layer_site(
                meta.get("siteName"), extracted.get("site"), host)
            sources: dict = {}
            if title_source:
                sources["title"] = title_source
            if author_source:
                sources["author"] = author_source
            if published_source:
                sources["published"] = published_source
            if site_source:
                sources["site"] = site_source
            if overrides.get("title"):
                title, sources["title"] = overrides["title"], "override"
            if overrides.get("author"):
                author, sources["author"] = overrides["author"], "override"
            if overrides.get("published"):
                published = parse_published(overrides["published"])
                if published is None:
                    raise AdapterFail(
                        "invalid_request",
                        "override published must be YYYY-MM-DD")
                sources["published"] = "override"

            cleaned, dropped_heading = clean_text_html(content, title)
            if dropped_heading:
                log("dropped a leading heading repeating the title")
            sanitized = sanitize_html(cleaned)

            images = {"total": 0, "kept": 0, "skipped_small": 0, "failed": 0}
            pdf_bytes: int | None = None
            if not dry_run:
                _check_deadline(deadline)
                sanitized, images = _localize_images(
                    context.request, sanitized, assets_dir, final_url,
                    deadline, warnings)
            kept_counts = {
                "large_media": count_tag(sanitized, "img"),
                "code_blocks": count_tag(sanitized, "pre"),
                "words": html_word_count(sanitized),
            }
            page_counts = {
                "large_media": counts.get("largeMedia", 0),
                "code_blocks": counts.get("codeBlocks", 0),
                "words": counts.get("words", 0),
            }
            # One verdict on the final markup, so dropped images degrade
            # the reported status instead of vanishing from it.
            status, fidelity_warnings, thin = fidelity_verdict(
                page_counts, kept_counts)
            if thin is not None:
                raise thin
            warnings.extend(fidelity_warnings)

            article_json_path: str | None = None
            rendered_output: dict | None = None
            if not dry_run:
                # The masthead prints the recorded URL: Rust already cleaned
                # the request URL, and the PDF marker records the same one.
                # The post-redirect page URL is only the base for relative
                # links. The response's final_url stays the landed URL for
                # Rust's redirect guards.
                article = {
                    "title": title,
                    "author": author,
                    "published": published,
                    "site": site,
                    "description": extracted.get("description"),
                    "html": sanitized,
                    "source_url": url,
                    "base_url": final_url,
                    "captured": request.get("captured"),
                    "fidelity": {"status": status, **page_counts},
                    "images": images,
                    "metadata_sources": sources,
                    "word_count": kept_counts["words"],
                }
                article_json = os.path.join(workdir, "article.json")
                with open(article_json, "w", encoding="utf-8") as handle:
                    json.dump(article, handle)
                article_json_path = os.path.abspath(article_json)
                if should_render:
                    if WEB_CLIP_DIR not in sys.path:
                        sys.path.insert(0, WEB_CLIP_DIR)
                    import web_clip_render

                    try:
                        rendered = web_clip_render.render(
                            article_json, out_pdf,
                            _RendererLauncher(pw, browser_info), tables)
                    except web_clip_render.RenderError as exc:
                        raise AdapterFail(
                            "render", str(exc),
                            "retry with --html from a browser-saved page") from exc
                    rendered_output = rendered
                    pdf_bytes = rendered["pdf_bytes"]
                    images = rendered.get("images") or images
                    warnings.extend(rendered.get("warnings") or [])
                    # The fidelity verdict above ran on the localized markup;
                    # normalization may drop a few more, so report the PDF's
                    # own image count.
                    kept_counts = dict(kept_counts,
                                       large_media=images["kept"])
                    if pdf_bytes > PDF_MAX_BYTES:
                        raise AdapterFail(
                            "render", "the printed PDF is larger than 95 MiB",
                            "vault sync refuses files of 95 MiB or more")
                    if pdf_bytes > PDF_WARN_BYTES:
                        warnings.append(
                            f"printed PDF is {pdf_bytes / 1048576:.1f} MiB "
                            "(vault sync refuses 95 MiB or more)")

            response = {
                "protocol": PROTOCOL_VERSION,
                "ok": True,
                "op": "capture",
                "kind": "article",
                "final_url": final_url,
                "title": title,
                "author": author,
                "published": published,
                "site": site,
                "description": extracted.get("description"),
                "metadata_sources": sources,
                "word_count": kept_counts["words"],
                "capture": {
                    "browser": browser_info["kind"],
                    "browser_version": browser_info["version"],
                    "mode": mode,
                    "retried_after_challenge": retried,
                },
                "fidelity": {
                    "status": status,
                    "page_large_media": page_counts["large_media"],
                    "kept_large_media": kept_counts["large_media"],
                    "page_code_blocks": page_counts["code_blocks"],
                    "kept_code_blocks": kept_counts["code_blocks"],
                    "page_words": page_counts["words"],
                    "kept_words": kept_counts["words"],
                },
                "images": images,
                "pdf_bytes": pdf_bytes,
                "warnings": warnings,
            }
            if request.get("render") is False and article_json_path is not None:
                response["article_json"] = article_json_path
            debug.update({"images": images,
                          "fidelity": response["fidelity"], "mode": mode,
                          "snapshot_html": snapshot["html"],
                          "sanitized_html": sanitized,
                          "facts": facts})
            if rendered_output is not None:
                response["source_html"] = rendered_output["source_html"]
                response["code_anchors"] = rendered_output["code_anchors"]
                response["tables"] = rendered_output["tables"]
                debug["dom_code_blocks"] = rendered_output["code_blocks"]
            return response, debug
        finally:
            for old in contexts:
                try:
                    old.close()
                except Exception:  # noqa: BLE001 - best effort
                    pass
            if browser is not None:
                try:
                    browser.close()
                except Exception:  # noqa: BLE001 - best effort
                    pass
            if xvfb_proc is not None:
                _stop_xvfb(xvfb_proc)


class _RendererLauncher:
    """Headless-only browser factory for the reader renderer."""

    def __init__(self, pw, browser_info: dict) -> None:
        self._pw = pw
        self._browser_info = browser_info

    def __call__(self, *, headless: bool = True):
        """Launch a separate headless browser for ``page.pdf``."""
        return self.launch(headless=headless)

    def launch(self, *, headless: bool = True):
        """Launch a separate headless browser for ``page.pdf``."""
        return _launch_with_fallback(
            self._pw, self._browser_info["launch"], headless=True,
            warnings=[])


def _launch_headed(pw, browser_info: dict,
                   warnings: list[str]) -> tuple[object, str, object | None]:
    """Relaunch headed after a headless bot challenge; return browser, mode."""
    capability = headed_capability()
    if capability is None:
        raise AdapterFail("blocked",
                          "this site blocks headless browsers and no headed "
                          "display is available",
                          BLOCKED_HINT)
    if capability == "xvfb":
        proc, display = _start_xvfb()
        os.environ["DISPLAY"] = display
        headed_env = dict(os.environ, DISPLAY=display)
        try:
            browser = _launch_with_fallback(
                pw, browser_info["launch"], headless=False,
                warnings=warnings, env=headed_env)
        except Exception as exc:
            _stop_xvfb(proc)
            raise _headed_launch_fail(exc) from exc
        return browser, "headed-xvfb", proc
    try:
        if capability == "display":
            browser = _launch_with_fallback(
                pw, browser_info["launch"], headless=False,
                warnings=warnings)
            return browser, "headed-display", None
        browser = pw.chromium.launch(
            headless=False,
            chromium_sandbox=True,
            args=CHROME_ARGS + ["--window-position=-32000,-32000"],
            **browser_info["launch"],
        )
    except Exception as exc:
        raise _headed_launch_fail(exc) from exc
    return browser, "headed-macos", None


def _headed_launch_fail(exc: Exception) -> AdapterFail:
    """Map a headed-launch crash to a ``browser`` failure, never ``internal``."""
    if isinstance(exc, AdapterFail):
        return exc
    return AdapterFail("browser", f"headed browser launch failed: {exc}",
                       BROWSER_HINT)


def op_capture(request: dict) -> dict:
    """Run one capture and return its protocol response."""
    response, _debug = run_capture(request)
    return response


def op_compose(request: dict) -> dict:
    """Typeset ordered article.json parts into one collection PDF."""
    tables = _table_settings(request)
    parts = request.get("parts")
    if not isinstance(parts, list) or not parts:
        raise AdapterFail(
            "invalid_request",
            "compose request needs a non-empty parts array")
    article_paths: list[str] = []
    for index, part in enumerate(parts, 1):
        if not isinstance(part, dict):
            raise AdapterFail(
                "invalid_request", f"parts[{index - 1}] must be an object")
        path = part.get("article_json")
        if not isinstance(path, str) or not os.path.isabs(path):
            raise AdapterFail(
                "invalid_request",
                f"parts[{index - 1}].article_json must be an absolute path")
        if not os.path.isfile(path):
            raise AdapterFail(
                "invalid_request",
                f"parts[{index - 1}].article_json is missing: {path}")
        try:
            with open(path, encoding="utf-8") as handle:
                article = json.load(handle)
        except (OSError, ValueError) as exc:
            raise AdapterFail(
                "invalid_request",
                f"parts[{index - 1}].article_json is unreadable or malformed: {exc}") from exc
        if not isinstance(article, dict):
            raise AdapterFail(
                "invalid_request",
                f"parts[{index - 1}].article_json must contain an object")
        article_paths.append(path)
    collection = request.get("collection")
    if not isinstance(collection, dict):
        raise AdapterFail(
            "invalid_request", "compose request needs a collection object")
    title = collection.get("title")
    if not isinstance(title, str) or not title.strip():
        raise AdapterFail(
            "invalid_request", "collection.title must be a non-empty string")
    for key in ("author", "published"):
        value = collection.get(key)
        if value is not None and not isinstance(value, str):
            raise AdapterFail(
                "invalid_request",
                f"collection.{key} must be a string or null")
    captured = collection.get("captured")
    if not isinstance(captured, str):
        raise AdapterFail(
            "invalid_request",
            "collection.captured must be a YYYY-MM-DD string")
    workdir = request.get("workdir")
    if not isinstance(workdir, str) or not os.path.isabs(workdir):
        raise AdapterFail(
            "invalid_request", "compose request needs an absolute workdir")
    out_pdf = request.get("out_pdf")
    if not isinstance(out_pdf, str) or not out_pdf:
        raise AdapterFail(
            "invalid_request", "compose request needs an out_pdf path")

    os.makedirs(workdir, mode=0o700, exist_ok=True)
    os.environ["TMPDIR"] = workdir

    browser_info = discover_browser()
    if browser_info is None:
        raise AdapterFail("browser", "no usable browser found", BROWSER_HINT)

    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import web_clip_render
    from playwright.sync_api import sync_playwright

    try:
        with sync_playwright() as pw:
            rendered = web_clip_render.render_collection(
                article_paths,
                {
                    "title": title,
                    "author": collection.get("author"),
                    "published": collection.get("published"),
                    "captured": captured,
                },
                workdir,
                out_pdf,
                _RendererLauncher(pw, browser_info),
                tables,
            )
    except web_clip_render.BrowserLaunchError as exc:
        raise AdapterFail("browser", str(exc), BROWSER_HINT) from exc
    except web_clip_render.RenderError as exc:
        raise AdapterFail(
            "render", str(exc),
            "retry with --html from a browser-saved page") from exc

    pdf_bytes = rendered["pdf_bytes"]
    if pdf_bytes > PDF_MAX_BYTES:
        raise AdapterFail(
            "render", "the printed PDF is larger than 95 MiB",
            "vault sync refuses files of 95 MiB or more")
    return {
        "protocol": PROTOCOL_VERSION,
        "ok": True,
        "op": "compose",
        "pdf_bytes": pdf_bytes,
        "source_html": rendered["source_html"],
        "code_anchors": rendered["code_anchors"],
        "tables": rendered["tables"],
        "images": rendered.get("images") or {},
        "warnings": rendered.get("warnings") or [],
    }


RENDER_HINT = "run bob ref doctor to check the web clip adapter and its browser"


def _render_request(request: dict) -> tuple[str, dict, str, str, dict]:
    """Validate a ``render`` request; return its paths, article, and tables."""
    tables = _table_settings(request)
    paths: dict[str, str] = {}
    for key in ("article_json", "workdir", "out_pdf"):
        value = request.get(key)
        if not isinstance(value, str) or not os.path.isabs(value):
            raise AdapterFail(
                "invalid_request", f"render request needs an absolute {key}")
        paths[key] = value
    article_json = paths["article_json"]
    if not os.path.isfile(article_json):
        raise AdapterFail(
            "invalid_request", f"article_json is missing: {article_json}")
    try:
        with open(article_json, encoding="utf-8") as handle:
            article = json.load(handle)
    except (OSError, ValueError) as exc:
        raise AdapterFail(
            "invalid_request",
            f"article_json is unreadable or malformed: {exc}") from exc
    if not isinstance(article, dict):
        raise AdapterFail(
            "invalid_request", "article_json must contain an object")
    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import web_clip_render
    if (web_clip_render.is_podcast_episode(article)
            or web_clip_render.is_audiobook(article)
            or web_clip_render.is_youtube_video(article)):
        try:
            if web_clip_render.is_podcast_episode(article):
                web_clip_render.validate_episode(article)
            elif web_clip_render.is_audiobook(article):
                web_clip_render.validate_audiobook(article)
            else:
                web_clip_render.validate_youtube_video(article)
        except web_clip_render.PayloadError as exc:
            raise AdapterFail(
                "invalid_request", f"article_json: {exc}") from exc
    return article_json, article, paths["workdir"], paths["out_pdf"], tables


def op_render(request: dict) -> dict:
    """Print one Bob-built article.json offline (no network, no Defuddle).

    Rust writes the payload (a ``podcast_episode``, ``audiobook``, or
    ``youtube_video`` dossier,
    or an ordinary article) and its ``assets/``; this op only typesets and
    prints it, so there is no fidelity verdict.
    """
    article_json, _article, workdir, out_pdf, tables = _render_request(request)
    os.makedirs(workdir, mode=0o700, exist_ok=True)
    os.environ["TMPDIR"] = workdir

    browser_info = discover_browser()
    if browser_info is None:
        raise AdapterFail("browser", "no usable browser found", BROWSER_HINT)

    import web_clip_render
    from playwright.sync_api import sync_playwright

    try:
        with sync_playwright() as pw:
            rendered = web_clip_render.render(
                article_json, out_pdf, _RendererLauncher(pw, browser_info),
                tables, sanitize=sanitize_html, workdir=workdir)
    except web_clip_render.PayloadError as exc:
        raise AdapterFail(
            "invalid_request", f"article_json: {exc}") from exc
    except web_clip_render.BrowserLaunchError as exc:
        raise AdapterFail("browser", str(exc), BROWSER_HINT) from exc
    except web_clip_render.RenderError as exc:
        raise AdapterFail("render", str(exc), RENDER_HINT) from exc

    pdf_bytes = rendered["pdf_bytes"]
    if pdf_bytes > PDF_MAX_BYTES:
        raise AdapterFail(
            "render", "the printed PDF is larger than 95 MiB",
            "vault sync refuses files of 95 MiB or more")
    return {
        "protocol": PROTOCOL_VERSION,
        "ok": True,
        "op": "render",
        "pdf_bytes": pdf_bytes,
        "source_html": rendered["source_html"],
        "code_anchors": rendered["code_anchors"],
        "tables": rendered["tables"],
        "images": rendered.get("images") or {},
        "warnings": rendered.get("warnings") or [],
    }


def op_diagrams(request: dict) -> dict:
    """Render a bounded diagram batch in one offline Chrome page."""
    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import diagram_render
    from playwright.sync_api import sync_playwright

    try:
        diagram_render.validate_request(request)
    except diagram_render.DiagramRequestError as exc:
        raise AdapterFail("invalid_request", str(exc)) from exc

    workdir = request["workdir"]
    os.makedirs(workdir, mode=0o700, exist_ok=True)
    os.chmod(workdir, 0o700)
    os.environ["TMPDIR"] = workdir

    browser_info = discover_browser()
    if browser_info is None:
        raise AdapterFail("browser", "no usable browser found", BROWSER_HINT)

    try:
        with sync_playwright() as pw:
            try:
                browser = _launch_with_fallback(
                    pw, browser_info["launch"], headless=True, warnings=[]
                )
            except Exception as exc:  # noqa: BLE001 - public adapter error
                raise AdapterFail(
                    "browser", f"browser launch failed: {exc}", BROWSER_HINT
                ) from exc
            try:
                response, _attempted_requests = diagram_render.render(
                    request, browser, browser_info
                )
                return response
            except diagram_render.DiagramRenderError as exc:
                raise AdapterFail("render", str(exc), BROWSER_HINT) from exc
            finally:
                try:
                    browser.close()
                except Exception:  # noqa: BLE001 - best effort
                    pass
    except AdapterFail:
        raise
    except Exception as exc:  # noqa: BLE001 - protect the JSON protocol
        raise AdapterFail("render", f"diagram rendering failed: {exc}", BROWSER_HINT) from exc


OPS = {
    "ping": op_ping,
    "capture": op_capture,
    "compose": op_compose,
    "diagrams": op_diagrams,
    "render": op_render,
}


def _parent_alive(pid: int) -> bool:
    """Whether the parent process still exists (for the watchdog)."""
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    except OSError:
        return True
    return True


def _maybe_start_parent_watchdog() -> None:
    """Exit when the Rust parent is gone (Ctrl-C orphan fix).

    `spawn_adapter` sets `BOB_WEB_CLIP_PARENT_PID`; a daemon thread checks
    every 0.5s and exits when the parent disappears. Unset or invalid
    values start no watchdog.
    """
    raw = os.environ.get("BOB_WEB_CLIP_PARENT_PID")
    if not raw:
        return
    try:
        pid = int(raw)
    except ValueError:
        return
    if pid <= 0:
        return

    def _watch() -> None:
        while True:
            time.sleep(0.5)
            if not _parent_alive(pid):
                os._exit(1)

    thread = threading.Thread(target=_watch, daemon=True)
    thread.start()


def validate_request(data: object) -> dict:
    """Check the request envelope and return it, or raise ``AdapterFail``."""
    if not isinstance(data, dict):
        raise AdapterFail("invalid_request",
                          "adapter request must be a JSON object")
    protocol = data.get("protocol")
    if protocol != PROTOCOL_VERSION:
        raise AdapterFail(
            "invalid_request",
            f"unsupported protocol {protocol!r}: this adapter speaks "
            f"protocol {PROTOCOL_VERSION}",
        )
    op = data.get("op")
    if not isinstance(op, str) or op not in OPS:
        raise AdapterFail(
            "invalid_request",
            f"unknown op {op!r}: expected one of {', '.join(sorted(OPS))}",
        )
    return data


def dispatch(data: dict) -> dict:
    """Run one validated request and return its response object."""
    return OPS[data["op"]](data)


def _fixture_hook_factory(directory: str, statuses: dict | None = None,
                          landings: dict | None = None):
    """Serve ``directory/*.html`` at ``https://fixture.bob-clip.invalid/``.

    ``statuses`` maps a fixture name to its HTTP status (default 200); the
    403 entry proves a challenge page served as HTTP 403 still reaches the
    challenge fallback instead of failing as a network error.

    ``landings`` maps a requested name to ``(fixture, landed_path)``: the
    hook serves that fixture plus a relative ``next-part`` link, and a head
    script moves the page to ``landed_path``. A fulfilled 3xx cannot stand
    in for a redirect (Chromium sends the next hop past the route, to DNS),
    so this is how fixtures land on a URL other than the request URL.
    """

    def _hook(route) -> bool:
        try:
            name = urlsplit(route.request.url).path.lstrip("/")
        except ValueError:
            return False
        if urlsplit(route.request.url).hostname != FIXTURE_HOST:
            return False
        if name in (landings or {}):
            fixture, landed = landings[name]
            with open(os.path.join(directory, fixture), "rb") as handle:
                body = handle.read()
            script = ("<script>history.replaceState(null, '', "
                      f"{json.dumps(landed)});</script>").encode()
            body = body.replace(b"<head>", b"<head>" + script, 1)
            body = body.replace(
                b"</article>",
                b'<p>Read the <a href="next-part">next part</a> of the '
                b"series.</p></article>", 1)
            route.fulfill(status=200,
                          headers={"content-type":
                                   "text/html; charset=utf-8"},
                          body=body)
            return True
        if not name or "/" in name or not name.endswith(".html"):
            return False
        path = os.path.join(directory, name)
        if not os.path.isfile(path):
            return False
        with open(path, "rb") as handle:
            body = handle.read()
        status = (statuses or {}).get(name, 200)
        route.fulfill(status=status,
                      headers={"content-type": "text/html; charset=utf-8"},
                      body=body)
        return True

    return _hook


def _qpdf_top_level_count(payload: dict) -> int | None:
    """Read qpdf's top-level outline entries across supported JSON shapes."""
    outlines = payload.get("outlines")
    if isinstance(outlines, list):
        return len(outlines)
    if isinstance(outlines, dict):
        top = outlines.get("kids") or outlines.get("open") or []
        return len(top) if isinstance(top, list) else None
    return None


def _mutool_top_level_count(output: str) -> int:
    """Count mutool outline rows at zero tab depth.

    MuPDF prints the outline state marker first, followed by a tab-delimited
    title column. Each additional tab after that column's first tab adds one
    nesting level. Older output can instead indent the marker itself.
    """
    count = 0
    for line in output.splitlines():
        if not line.strip():
            continue
        prefix_tabs = len(line) - len(line.lstrip("\t"))
        row = line[prefix_tabs:]
        if not row.startswith(("-", "+", "|")):
            continue
        title_column = row[1:]
        column_tabs = len(title_column) - len(title_column.lstrip("\t"))
        depth = prefix_tabs + max(column_tabs - 1, 0)
        if depth == 0:
            count += 1
    return count


def _page_has_content(text: str, number: int, page_count: int,
                      footer_title: str | None = None) -> bool:
    """Ignore the printed footer when deciding whether a page is blank."""
    content = re.sub(rf"\b{number}\s*/\s*{page_count}\b", "", text)
    if footer_title:
        content = content.replace(footer_title, "")
        collapsed = re.sub(r"\s+", " ", footer_title).strip()
        if len(collapsed) > 60:
            cut = collapsed[:60].rsplit(" ", 1)[0] or collapsed[:60]
            content = content.replace(cut + "…", "")
    return bool(content.strip())


def _inspect_collection_pdf(
    pdf_path: str,
    footer_title: str | None = None,
) -> tuple[bool, bool, bool, str]:
    """Check outline, blank pages, and continuous counters. Best-effort."""
    notes: list[str] = []
    outline_ok = False
    blank_ok = False
    counters_ok = False

    if shutil.which("qpdf"):
        try:
            proc = subprocess.run(
                ["qpdf", "--json", pdf_path],
                check=True, capture_output=True, text=True, timeout=60)
            payload = json.loads(proc.stdout)
            pages = payload.get("pages") or []
            notes.append(f"qpdf pages={len(pages)}")
            top_count = _qpdf_top_level_count(payload)
            if top_count is not None:
                outline_ok = top_count == 2
                notes.append(f"qpdf outline top={top_count}")
        except (subprocess.SubprocessError, OSError, ValueError,
                AttributeError, TypeError, KeyError) as exc:
            notes.append(f"qpdf failed: {exc}")

    if shutil.which("mutool"):
        try:
            info = subprocess.run(
                ["mutool", "show", pdf_path, "outline"],
                check=True, capture_output=True, text=True, timeout=60)
            top_count = _mutool_top_level_count(info.stdout)
            if not outline_ok:
                outline_ok = top_count == 2
            notes.append(f"mutool outline top={top_count}")
            pages_proc = subprocess.run(
                ["mutool", "info", pdf_path],
                check=True, capture_output=True, text=True, timeout=60)
            page_count = 0
            match = re.search(r"Pages:\s+(\d+)", pages_proc.stdout)
            if match:
                page_count = int(match.group(1))
            if page_count <= 0:
                match = re.search(r"(\d+)\s+pages", pages_proc.stdout,
                                  flags=re.IGNORECASE)
                if match:
                    page_count = int(match.group(1))
            notes.append(f"mutool pages={page_count}")
            empty = 0
            found_counters = []
            for number in range(1, max(page_count, 0) + 1):
                drawn = subprocess.run(
                    ["mutool", "draw", "-F", "txt", "-o", "-",
                     pdf_path, str(number)],
                    check=True, capture_output=True, text=True, timeout=60)
                text = drawn.stdout
                if not _page_has_content(text, number, page_count,
                                         footer_title):
                    empty += 1
                counter = re.search(
                    rf"\b{number}\s*/\s*{page_count}\b", text)
                if counter:
                    found_counters.append(number)
            blank_ok = page_count >= 2 and empty == 0
            counters_ok = (
                page_count >= 2 and found_counters == list(range(1, page_count + 1))
            )
            notes.append(f"empty_pages={empty} counters={found_counters}")
        except (subprocess.SubprocessError, OSError, ValueError,
                AttributeError, TypeError, KeyError) as exc:
            notes.append(f"mutool failed: {exc}")

    if not notes:
        notes.append("no qpdf or mutool")
    # A missing inspector cannot fail the self-test closed: the HTML
    # assertions already cover layout. Treat "no tool" as skipped-true.
    if "no qpdf or mutool" in notes[0]:
        return True, True, True, "; ".join(notes)
    return outline_ok, blank_ok, counters_ok, "; ".join(notes)


def _pdf_has_named_destinations(pdf_path: str, names: list[str]) -> bool:
    """Check Chrome's catalog-level /Dests names in the raw PDF bytes."""
    try:
        with open(pdf_path, "rb") as handle:
            data = handle.read()
    except OSError:
        return False
    direct = re.search(rb"/Dests\s*<<(.*?)>>", data, flags=re.DOTALL)
    if direct:
        destinations = direct.group(1)
    else:
        reference = re.search(rb"/Dests\s+(\d+)\s+(\d+)\s+R", data)
        if reference is None:
            return False
        object_marker = (reference.group(1) + b" " + reference.group(2)
                         + b" obj")
        object_start = data.find(object_marker)
        if object_start < 0:
            return False
        object_end = data.find(b"endobj", object_start)
        if object_end < 0:
            return False
        destinations = data[object_start:object_end]
    return all(re.search(rb"/" + re.escape(name.encode("ascii"))
                         + rb"(?:\s|/|\[)", destinations) is not None
               for name in names)


def _compose_error_kind_checks(
    workdir: str,
    article_json: str,
) -> tuple[bool, bool]:
    """Exercise compose's invalid-input and renderer-launch mappings."""
    global discover_browser, _RendererLauncher

    malformed_json = os.path.join(workdir, "malformed.json")
    with open(malformed_json, "w", encoding="utf-8") as handle:
        handle.write("{broken")
    malformed_error = None
    try:
        op_compose({
            "parts": [{"article_json": malformed_json}],
            "collection": {"title": "Fixture", "captured": "2026-10-15"},
            "workdir": os.path.join(workdir, "malformed-compose"),
            "out_pdf": os.path.join(workdir, "bad.pdf"),
        })
    except AdapterFail as exc:
        malformed_error = exc

    original_discover_browser = discover_browser
    original_renderer_launcher = _RendererLauncher

    class FailingRendererLauncher:
        def __init__(self, _pw, _browser_info):
            pass

        def __call__(self, *, headless=True):
            raise RuntimeError("fixture launch failure")

    discover_browser = lambda: {"kind": "fixture", "launch": "fixture"}
    _RendererLauncher = FailingRendererLauncher
    browser_error = None
    try:
        op_compose({
            "parts": [{"article_json": article_json}],
            "collection": {"title": "Fixture", "captured": "2026-10-15"},
            "workdir": os.path.join(workdir, "browser-compose"),
            "out_pdf": os.path.join(workdir, "browser.pdf"),
        })
    except AdapterFail as exc:
        browser_error = exc
    finally:
        discover_browser = original_discover_browser
        _RendererLauncher = original_renderer_launcher
    return (
        malformed_error is not None
        and malformed_error.kind == "invalid_request",
        browser_error is not None and browser_error.kind == "browser",
    )


def _diagram_browser_test_failures(browser_info: dict) -> list[str]:
    """Run the Mermaid bundle, font, error-isolation, and PDF checks."""
    import tempfile

    import diagram_render
    from playwright.sync_api import sync_playwright

    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(label)

    flowchart = (
        "flowchart LR\n"
        '    A["Agent finishes its work"] --> B["git push<br/>straight to master"]\n'
        '    B --> C["Master Gate tests run<br/>AFTER the push"]\n'
        '    C --> D{"Green?"}\n'
        '    D -- "yes (8 of 98 recent runs)" --> E["Fine, for now"]\n'
        '    D -- "no" --> F["master is already broken<br/>for every other agent"]'
    )
    sequence = (
        "sequenceDiagram\n"
        "    participant Alice\n"
        "    participant Bob\n"
        "    Alice->>Bob: Hello Bob, how are you?\n"
        "    Bob-->>Alice: Great!"
    )
    # Mermaid 12.2 accepts a dangling arrow as an incomplete edge, so use a
    # token sequence it rejects to exercise per-item parse-error isolation.
    malformed = "flowchart LR\n    A @@@ B"
    sources = [flowchart, sequence, malformed]
    items = [
        {"id": hashlib.sha1(source.encode("utf-8")).hexdigest(), "source": source}
        for source in sources
    ]
    with tempfile.TemporaryDirectory(prefix="bob-diagrams-test-") as root:
        workdir = os.path.join(root, "render")
        request = {
            "protocol": 1,
            "op": "diagrams",
            "workdir": workdir,
            "items": items,
            "item_timeout_s": 10,
        }
        try:
            with sync_playwright() as pw:
                browser = _launch_with_fallback(
                    pw, browser_info["launch"], headless=True, warnings=[]
                )
                try:
                    response, attempted_requests = diagram_render.render(
                        request, browser, browser_info
                    )
                finally:
                    browser.close()
        except Exception as exc:  # noqa: BLE001 - reported as one test failure
            return [f"Mermaid browser fixture ({exc})"]

        results = response.get("results", [])
        check("Mermaid batch response", response.get("ok") is True
              and response.get("mermaid") == MERMAID_VERSION
              and len(results) == 3)
        check("Mermaid flowchart and sequence render",
              len(results) == 3 and all(row.get("ok") for row in results[:2]))
        check("Mermaid parse error is isolated",
              len(results) == 3 and not results[2].get("ok")
              and "Parse error" in results[2].get("error", ""))
        check("Mermaid renderer makes no requests", attempted_requests == [])

        pdffonts = shutil.which("pdffonts")
        pdfimages = shutil.which("pdfimages")
        pdftotext = shutil.which("pdftotext")
        for index, _item in enumerate(items[:2]):
            if len(results) <= index or not results[index].get("ok"):
                continue
            pdf_path = results[index].get("pdf", "")
            try:
                with open(pdf_path, "rb") as handle:
                    pdf = handle.read()
            except OSError:
                check(f"Mermaid PDF {index + 1} readable", False)
                continue
            check(f"Mermaid PDF {index + 1} is one page",
                  diagram_render.pdf_page_count(pdf_path) == 1)
            check(f"Mermaid PDF {index + 1} embeds TrueType without Type 3",
                  b"/Type3" not in pdf and b"/FontFile2" in pdf)
            if pdffonts:
                try:
                    proc = subprocess.run(
                        [pdffonts, pdf_path], capture_output=True,
                        text=True, timeout=10,
                    )
                    check(f"Mermaid pdffonts {index + 1} succeeds",
                          proc.returncode == 0 and "Type 3" not in proc.stdout
                          and re.search(r"\byes\b", proc.stdout) is not None)
                except (OSError, subprocess.SubprocessError):
                    check(f"Mermaid pdffonts {index + 1} succeeds", False)
            if pdfimages:
                try:
                    proc = subprocess.run(
                        [pdfimages, "-list", pdf_path], capture_output=True,
                        text=True, timeout=10,
                    )
                    image_rows = [
                        line for line in proc.stdout.splitlines()
                        if re.match(r"^\s*\d+\s+\d+\s+\w+\s+\d+\s+\d+", line)
                    ]
                    check(f"Mermaid PDF {index + 1} has no raster images",
                          proc.returncode == 0 and not image_rows)
                except (OSError, subprocess.SubprocessError):
                    check(f"Mermaid PDF {index + 1} has no raster images", False)
            elif re.search(rb"/Subtype\s*/Image\b", pdf):
                check(f"Mermaid PDF {index + 1} has no raster images", False)
            if index == 0 and pdftotext:
                try:
                    proc = subprocess.run(
                        [pdftotext, pdf_path, "-"], capture_output=True,
                        text=True, timeout=10,
                    )
                    extracted = re.sub(r"\s+", " ", proc.stdout)
                    check("Mermaid flowchart text extraction",
                          proc.returncode == 0
                          and "Agent finishes its work" in extracted)
                except (OSError, subprocess.SubprocessError):
                    check("Mermaid flowchart text extraction", False)

        # -- SVG root sanitization: root on* stripped like descendants ----
        malicious_svg = (
            '<svg xmlns="http://www.w3.org/2000/svg" width="200" height="80" '
            'viewBox="0 0 200 80" onmouseover="window.bobRootHandlerRan=true">'
            '<script>alert(1)</script>'
            '<g onload="window.bobDescendantRan=true">'
            '<circle cx="10" cy="10" r="5"/></g>'
            '<foreignObject x="8" y="20" width="184" height="40">'
            '<div xmlns="http://www.w3.org/1999/xhtml">VectorLabel</div>'
            '</foreignObject></svg>'
        )
        svg_id = hashlib.sha1(b"svg-root-sanitize").hexdigest()
        svg_item = {"id": svg_id, "source": malicious_svg, "kind": "svg"}
        try:
            with sync_playwright() as pw:
                browser = _launch_with_fallback(
                    pw, browser_info["launch"], headless=True, warnings=[]
                )
                try:
                    with open(diagram_render.MERMAID_JS_PATH,
                              encoding="utf-8") as handle:
                        mermaid_js = handle.read()
                    with open(diagram_render.DIAGRAM_FONT_PATH, "rb") as handle:
                        import base64 as _b64
                        font_b64 = _b64.b64encode(handle.read()).decode("ascii")
                    context = browser.new_context(
                        offline=True,
                        service_workers="block",
                        accept_downloads=False,
                        color_scheme="light",
                    )
                    attempted: list[str] = []

                    def _abort(route) -> None:
                        attempted.append(route.request.url)
                        route.abort()

                    context.route("**/*", _abort)
                    page = diagram_render._new_page(
                        context, mermaid_js, font_b64)
                    try:
                        original_pdf = page.pdf
                        inspected: dict[str, object] = {}

                        def _inspecting_pdf(*args, **kwargs):
                            root_on = page.evaluate(
                                "() => { const svg = document.querySelector('svg');"
                                " return svg ? svg.hasAttribute('onmouseover') : 'missing'; }")
                            script_left = page.evaluate(
                                "() => { const svg = document.querySelector('svg');"
                                " return svg ? !!svg.querySelector('script') : false; }")
                            desc_on = page.evaluate(
                                "() => { const g = document.querySelector('g');"
                                " return g ? g.hasAttribute('onload') : 'missing'; }")
                            page.evaluate(
                                "() => { window.bobRootHandlerRan = undefined;"
                                " window.bobDescendantRan = undefined;"
                                " const svg = document.querySelector('svg');"
                                " if (svg) svg.dispatchEvent(new Event('mouseover')); }")
                            ran = page.evaluate(
                                "() => !!window.bobRootHandlerRan"
                                " || !!window.bobDescendantRan")
                            inspected["root_on"] = root_on
                            inspected["script_left"] = script_left
                            inspected["desc_on"] = desc_on
                            inspected["ran"] = ran
                            return original_pdf(*args, **kwargs)

                        page.pdf = _inspecting_pdf  # type: ignore[method-assign]
                        svg_result = diagram_render._render_svg_one(
                            page, svg_item, 10, workdir)
                    finally:
                        try:
                            page.close()
                        except Exception:  # noqa: BLE001 - best effort
                            pass
                        context.close()
                finally:
                    browser.close()
        except Exception as exc:  # noqa: BLE001 - reported as one test failure
            check(f"SVG sanitization fixture ({exc})", False)
            svg_result = {"ok": False}
            inspected = {}
            attempted = ["setup-failed"]
        else:
            check("SVG malicious render ok",
                  isinstance(svg_result, dict) and svg_result.get("ok") is True)
            check("SVG root handler stripped",
                  inspected.get("root_on") is False)
            check("SVG descendant handler stripped",
                  inspected.get("desc_on") is False)
            check("SVG script element removed",
                  inspected.get("script_left") is False)
            check("SVG root handler cannot execute",
                  inspected.get("ran") is False)
            check("SVG renderer makes no requests", attempted == [])
            svg_pdf = svg_result.get("pdf", "") if isinstance(
                svg_result, dict) else ""
            if svg_pdf and os.path.isfile(svg_pdf):
                check("SVG malicious PDF is one page",
                      diagram_render.pdf_page_count(svg_pdf) == 1)
                if pdftotext:
                    try:
                        proc = subprocess.run(
                            [pdftotext, svg_pdf, "-"], capture_output=True,
                            text=True, timeout=10,
                        )
                        check("SVG foreignObject label prints",
                              proc.returncode == 0
                              and "VectorLabel" in proc.stdout)
                    except (OSError, subprocess.SubprocessError):
                        check("SVG foreignObject label prints", False)
            else:
                check("SVG malicious PDF is one page", False)
    return failures


def _episode_fixture(fixtures_dir: str) -> dict:
    """The podcast-episode payload built from a real episode's notes."""
    with open(os.path.join(fixtures_dir, "podcast_episode.json"),
              encoding="utf-8") as handle:
        return json.load(handle)


def _audiobook_fixture(fixtures_dir: str) -> dict:
    """The catalog-card payload used by the audiobook dossier renderer."""
    with open(os.path.join(fixtures_dir, "audiobook.json"),
              encoding="utf-8") as handle:
        return json.load(handle)


def _youtube_short_fixture(fixtures_dir: str) -> dict:
    """The Short Poster payload used by the video dossier renderer."""
    with open(os.path.join(fixtures_dir, "youtube_short.json"),
              encoding="utf-8") as handle:
        return json.load(handle)


def _youtube_longform_fixture(fixtures_dir: str) -> dict:
    """The Long-Form Video Dossier payload."""
    with open(os.path.join(fixtures_dir, "youtube_longform.json"),
              encoding="utf-8") as handle:
        return json.load(handle)


def _write_test_cover(path: str, size: int = 300) -> None:
    from PIL import Image

    os.makedirs(os.path.dirname(path), exist_ok=True)
    Image.new("RGB", (size, size), (43, 76, 126)).save(path, "JPEG")


def _write_portrait_cover(path: str, width: int = 720, height: int = 1280) -> None:
    """Realistic tall portrait Short thumbnail (oar2.jpg shape)."""
    from PIL import Image

    os.makedirs(os.path.dirname(path), exist_ok=True)
    Image.new("RGB", (width, height), (43, 76, 126)).save(path, "JPEG")


def _episode_render_failures(fixtures_dir: str) -> list[str]:
    """Pure podcast-episode dossier checks: no browser, no network."""
    import copy
    import tempfile

    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import web_clip_render as render

    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(f"episode: {label}")

    payload = _episode_fixture(fixtures_dir)
    title = payload["title"]

    def build(mutate=None, cover_size: int | None = 300
              ) -> tuple[str, str, dict, list[str]]:
        """Return (page, source view, image manifest, warnings)."""
        article = copy.deepcopy(payload)
        if mutate is not None:
            mutate(article)
        render.validate_episode(article)
        warnings: list[str] = []
        with tempfile.TemporaryDirectory(prefix="bob-episode-") as root:
            assets = os.path.join(root, "assets")
            render_assets = os.path.join(root, "render", "assets")
            os.makedirs(render_assets)
            if cover_size is not None:
                _write_test_cover(os.path.join(assets, "cover.jpg"),
                                  cover_size)
            prepared, images = render.prepare_episode(
                article, sanitize_html, assets, render_assets, warnings)
        return (render.assemble_episode(prepared),
                render.assemble_episode_source(prepared), images, warnings)

    def body_of(page: str) -> str:
        return page.split("<body", 1)[1]

    page, source, images, warnings = build()
    body = body_of(page)
    check("title appears once in the page body",
          body.count(title) == 1)
    check("title appears once in the source view", source.count(title) == 2
          and source.count(f"<h1>{title}</h1>") == 1)
    check("kicker names the show",
          '<p class="episode-kicker">The Pragmatic Engineer</p>' in body)
    check("meta line has the absolute date and duration, no word count",
          "Podcast episode · November 18, 2026 · 1 h 26 min" in body
          and " words" not in body)
    check("cover is the dossier's only image",
          body.count("<img") == 1 and 'src="assets/cover.jpg"' in body
          and images == {"total": 1, "kept": 1, "skipped_small": 0,
                         "failed": 0} and warnings == [])
    check("listen pill links the episode",
          'href="https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC">'
          in body and "Listen on Spotify" in body)
    check("16 chapters flow into two columns with hour-wide times",
          body.count('<span class="chapter-time">') == 16
          and "episode-chapters-columns" in body
          and "episode-chapters-hours" in body
          and ">1:24:30</a>" in body)
    check("chapter deep links appear when chapter_links is set",
          'href="https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC'
          '?t=197">3:17</a>' in body)
    no_links = body_of(build(lambda a: a["episode"].update(
        chapter_links=False))[0])
    check("chapter deep links vanish without chapter_links",
          "?t=197" not in no_links
          and '<span class="chapter-time">3:17</span>' in no_links)
    check("publisher shows when it differs from the show",
          '<p class="episode-publisher">Gergely Orosz</p>' in body)
    same = body_of(build(lambda a: a["episode"].update(
        publisher=" the pragmatic  ENGINEER "))[0])
    check("publisher omitted when it equals the show",
          "episode-publisher" not in same)
    check("show notes heading precedes the notes",
          '<h2 class="episode-label episode-notes-label">Show notes</h2>'
          in body)
    aside = body.find('<aside class="episode-sponsors">')
    check("sponsor aside comes after the notes and before the footer",
          0 < body.rfind("Get full access") < aside
          < body.find('<footer class="episode-footer">'))
    check("sponsors left the notes",
          body.count(">turbopuffer</a>") == 1
          and aside < body.find(">turbopuffer</a>"))
    check("provenance footer lists sources and Content from Spotify",
          "Episode details and show notes: Spotify&#x27;s public episode "
          "page" in body
          and ">Content from Spotify</a> · Captured November 21, 2026"
          in body)
    check("lang attribute is set from the payload",
          page.startswith('<!DOCTYPE html>\n<html lang="en">'))
    german = build(lambda a: a.update(language="de"))
    check("lang attribute follows the episode language",
          '<html lang="de">' in german[0] and '<html lang="de">' in german[1])
    bogus = build(lambda a: a.update(language="not a tag!"))[0]
    check("a malformed language falls back to en",
          '<html lang="en">' in bogus)

    def hostile(article: dict) -> None:
        article["episode"]["blocks"][0]["html"] = (
            '<p onclick="steal()">Hello<img src="https://evil.example/x.png"'
            ' onerror="boom()"><script>alert(1)</script>'
            "<style>p{color:red}</style> world</p>"
            '<a href="javascript:alert(2)">bad</a>')
        article["episode"]["sponsors_html"] = (
            '<p onmouseover="z()">Sponsor<img src="assets/x.png"></p>')

    hostile_page, hostile_source, _images, _warnings = build(hostile)
    hostile_body = body_of(hostile_page)
    for needle in ("<script", "<style", "onclick", "onerror", "onmouseover",
                   "evil.example", "javascript:", "assets/x.png"):
        check(f"publisher HTML loses {needle!r}",
              needle not in hostile_body and needle not in hostile_source)
    check("hostile notes keep their text",
          "Hello" in hostile_body and "world" in hostile_body
          and "Sponsor" in hostile_body
          and hostile_body.count("<img") == 1)
    check("empty publisher anchors are dropped",
          'href="https://penname.co/"></a>' not in page
          and 'href="https://penname.co/"></a>' not in source)

    duration_secs = payload["episode"]["duration_ms"] // 1000
    for shared, shown in ((1235, True), (0, False), (None, False),
                          (duration_secs, True), (duration_secs + 1, False)):
        shared_body = body_of(build(lambda a, s=shared: a["episode"].update(
            shared_at_secs=s))[0])
        check(f"shared-at pill for {shared!r} is "
              f"{'shown' if shown else 'hidden'}",
              ("episode-pill-shared" in shared_body) == shown)
    check("shared-at pill links the shared moment",
          '?t=1235"' in body and "Shared at 20:35" in body)
    unknown = body_of(build(lambda a: a["episode"].update(
        duration_ms=None))[0])
    check("shared-at pill needs a known duration",
          "episode-pill-shared" not in unknown
          and "Podcast episode · November 18, 2026</p>" in unknown)

    bare_body = body_of(build(cover_size=None)[0])
    check("a missing cover prints a bare card",
          "<img" not in bare_body and "episode-card-bare" in bare_body)
    _page, _source, small_images, small_warnings = build(cover_size=32)
    check("a tiny cover is skipped with a warning",
          small_images["skipped_small"] == 1 and len(small_warnings) == 1)

    few = body_of(build(lambda a: a["episode"]["blocks"][1].update(
        chapters=[{"start_secs": 0, "title": "Intro"},
                  {"start_secs": 197, "title": "Next"}]))[0])
    check("eight or fewer short chapters stay in one column",
          "episode-chapters-columns" not in few
          and "episode-chapters-hours" not in few)

    check("source view lists chapters as plain text",
          "<li>3:17 How Harjot shipped over 5,000 pull requests in a month"
          "</li>" in source and "?t=" not in source)
    check("source view has meta, provenance, and sponsors",
          "<p>The Pragmatic Engineer · Gergely Orosz</p>" in source
          and "<p>Podcast episode · November 18, 2026 · 1 h 26 min</p>"
          in source
          and "<h2>Show notes</h2>" in source
          and source.find("<h2>Sponsors</h2>")
          > source.find("Get full access"))
    check("a null transcript adds no transcript section",
          "episode-transcript" not in body
          and "<h2>Transcript</h2>" not in source)

    def sample_transcript(**overrides):
        attached = {
            "format": "vtt",
            "words": 240,
            "roles_inferred": True,
            "names_from_file": False,
            "link_times": True,
            "paragraphs": [
                {"start_secs": 0, "speaker": "Host",
                 "text": "Welcome to the show today."},
                {"start_secs": 197, "speaker": "Guest",
                 "text": "Thanks for having me on."},
                {"start_secs": 210, "speaker": "Guest",
                 "text": "We shipped five thousand pull requests."},
            ],
            "chapter_marks": [
                {"start_secs": 0, "title": "Intro", "paragraph_index": 0},
                {"start_secs": 197,
                 "title": "How Harjot shipped over 5,000 pull requests in a month",
                 "paragraph_index": 1},
            ],
        }
        attached.update(overrides)
        return attached

    with_tx = build(lambda a: a["episode"].update(
        transcript=sample_transcript()))
    tx_body = body_of(with_tx[0])
    tx_source = with_tx[1]
    check("transcript heading starts a new page",
          '<h2 class="episode-label episode-transcript-label">Transcript</h2>'
          in tx_body
          and tx_body.find("episode-footer")
          < tx_body.find("episode-transcript-label"))
    check("transcript credit names the publisher format",
          "Publisher transcript (VTT) from the show&#x27;s RSS feed · "
          "roles inferred, names not guessed" in tx_body)
    check("speaker labels appear only at a speaker change",
          tx_body.count('<p class="transcript-speaker">Host</p>') == 1
          and tx_body.count('<p class="transcript-speaker">Guest</p>') == 1)
    check("transcript times link when link_times is set",
          'href="https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC'
          '?t=197">3:17</a>' in tx_body)
    tx_section = tx_body[tx_body.find('<section class="episode-transcript">'):]
    check("chapter headings sit on the marked paragraph",
          tx_section.find('<h3 class="transcript-chapter">Intro</h3>')
          < tx_section.find("Welcome to the show today.")
          < tx_section.find("How Harjot shipped over 5,000 pull requests")
          < tx_section.find("Thanks for having me on."))
    check("source view uses speaker names and plain times",
          "<h2>Transcript</h2>" in tx_source
          and "<p><strong>Host</strong> (0:00)</p>" in tx_source
          and "<p><strong>Guest</strong> (3:17)</p>" in tx_source
          and "?t=" not in tx_source)
    drifted = body_of(build(lambda a: a["episode"].update(
        transcript=sample_transcript(link_times=False)))[0])
    drifted_section = drifted[drifted.find(
        '<section class="episode-transcript">'):]
    check("drift mutes transcript times and notes the publisher file",
          "?t=" not in drifted_section
          and '<span class="transcript-time">3:17</span>' in drifted_section
          and "Timestamps follow the publisher&#x27;s file and may differ "
          "from Spotify&#x27;s playback" in drifted_section)
    named = body_of(build(lambda a: a["episode"].update(
        transcript=sample_transcript(roles_inferred=False,
                                     names_from_file=True)))[0])
    check("named speakers credit the file",
          "speaker names from the file" in named
          and "roles inferred" not in named)

    check("duration formats",
          render.format_episode_duration(5197032) == "1 h 26 min"
          and render.format_episode_duration(48 * 60_000 + 59_000)
          == "48 min"
          and render.format_episode_duration(45_000) == "45 s"
          and render.format_episode_duration(3_600_000) == "1 h"
          and render.format_episode_duration(None) is None)
    check("timestamp formats",
          render.format_timestamp(0) == "0:00"
          and render.format_timestamp(197) == "3:17"
          and render.format_timestamp(3599) == "59:59"
          and render.format_timestamp(3600) == "1:00:00"
          and render.format_timestamp(5070) == "1:24:30")
    check("date format",
          render.format_long_date(payload["published"])
          == "November 18, 2026")

    def rejects(label: str, mutate) -> None:
        article = copy.deepcopy(payload)
        mutate(article)
        try:
            render.validate_episode(article)
            check(f"payload rejects {label}", False)
        except render.PayloadError:
            pass

    rejects("a missing title", lambda a: a.update(title="  "))
    rejects("a non-http source_url",
            lambda a: a.update(source_url="spotify:episode:x"))
    rejects("a missing episode object", lambda a: a.pop("episode"))
    rejects("an unknown block type", lambda a: a["episode"]["blocks"]
            .append({"type": "video", "html": ""}))
    rejects("a negative chapter start", lambda a: a["episode"]["blocks"][1]
            ["chapters"][0].update(start_secs=-1))
    rejects("an empty chapter title", lambda a: a["episode"]["blocks"][1]
            ["chapters"][0].update(title=""))
    rejects("a boolean duration",
            lambda a: a["episode"].update(duration_ms=True))
    rejects("a cover outside assets/",
            lambda a: a["episode"].update(cover="../cover.jpg"))
    rejects("a nested cover path",
            lambda a: a["episode"].update(cover="assets/x/cover.jpg"))
    rejects("a malformed provenance entry",
            lambda a: a["episode"].update(provenance=[{"label": "x"}]))
    rejects("a non-boolean chapter_links",
            lambda a: a["episode"].update(chapter_links="yes"))
    rejects("a transcript that is not an object",
            lambda a: a["episode"].update(transcript="vtt"))
    rejects("an unknown transcript format",
            lambda a: a["episode"].update(transcript=sample_transcript(
                format="pdf")))
    rejects("a transcript without paragraphs",
            lambda a: a["episode"].update(transcript=sample_transcript(
                paragraphs=[])))
    rejects("a non-boolean transcript link_times",
            lambda a: a["episode"].update(transcript=sample_transcript(
                link_times="yes")))

    with tempfile.TemporaryDirectory(prefix="bob-episode-req-") as root:
        good = os.path.join(root, "article.json")
        with open(good, "w", encoding="utf-8") as handle:
            json.dump(payload, handle)
        bad_payload = copy.deepcopy(payload)
        bad_payload["episode"]["blocks"] = "notes"
        bad = os.path.join(root, "bad.json")
        with open(bad, "w", encoding="utf-8") as handle:
            json.dump(bad_payload, handle)
        broken = os.path.join(root, "broken.json")
        with open(broken, "w", encoding="utf-8") as handle:
            handle.write("{not json")
        base = {"protocol": 1, "op": "render", "workdir": root,
                "out_pdf": os.path.join(root, "out.pdf")}
        for label, extra in (
                ("a relative article_json", {"article_json": "article.json"}),
                ("a missing article_json",
                 {"article_json": os.path.join(root, "nope.json")}),
                ("malformed JSON", {"article_json": broken}),
                ("a malformed episode payload", {"article_json": bad}),
                ("a relative out_pdf",
                 {"article_json": good, "out_pdf": "out.pdf"}),
                ("a bad tables setting",
                 {"article_json": good, "tables": {"layout": "wide"}})):
            try:
                _render_request(dict(base, **extra))
                check(f"render request rejects {label}", False)
            except AdapterFail as exc:
                check(f"render request rejects {label} as invalid_request",
                      exc.kind == "invalid_request")
        try:
            accepted = _render_request(dict(base, article_json=good))
            check("render request accepts the fixture payload",
                  accepted[0] == good and accepted[3] == base["out_pdf"])
        except AdapterFail as exc:
            check(f"render request accepts the fixture payload ({exc})",
                  False)
        try:
            render.render(good, os.path.join(root, "out.pdf"), None)
            check("episode render without a sanitizer fails", False)
        except render.PayloadError:
            check("episode render without a sanitizer is not a payload "
                  "error", False)
        except render.RenderError:
            pass
    check("render op is dispatched", OPS.get("render") is op_render)
    return failures


def _audiobook_render_failures(fixtures_dir: str) -> list[str]:
    """Pure audiobook dossier checks: no browser, no network."""
    import copy
    import tempfile

    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import web_clip_render as render

    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(f"audiobook: {label}")

    payload = _audiobook_fixture(fixtures_dir)
    title = payload["title"]

    def build(mutate=None, cover_size: int | None = 300
              ) -> tuple[str, str, dict, list[str]]:
        article = copy.deepcopy(payload)
        if mutate is not None:
            mutate(article)
        render.validate_audiobook(article)
        warnings: list[str] = []
        with tempfile.TemporaryDirectory(prefix="bob-audiobook-") as root:
            assets = os.path.join(root, "assets")
            render_assets = os.path.join(root, "render", "assets")
            os.makedirs(render_assets)
            if cover_size is not None:
                _write_test_cover(os.path.join(assets, "cover.jpg"),
                                  cover_size)
            prepared, images = render.prepare_audiobook(
                article, sanitize_html, assets, render_assets, warnings)
        return (render.assemble_audiobook(prepared),
                render.assemble_audiobook_source(prepared), images, warnings)

    def body_of(page: str) -> str:
        return page.split("<body", 1)[1]

    page, source, images, warnings = build()
    body = body_of(page)
    check("title and subtitle appear in the book plate and source view",
          body.count(title) == 1 and source.count(title) == 2
          and '<h1>Four Thousand Weeks</h1>' in source
          and "<em>Time Management for Mortals</em>" in source)
    check("kicker names the audiobook publisher",
          '<p class="book-kicker">AUDIOBOOK · Macmillan Audio</p>' in body)
    check("author-narrator byline collapses the duplicate name",
          "By Oliver Burkeman · Read by the author" in body)
    check("facts omit absent fields and format known metadata",
          "Unabridged · 6 h 13 min · August 10, 2021 · ★ 4.7 (6,589)"
          in body)
    check("cover is the dossier's only image",
          body.count("<img") == 1 and 'src="assets/cover.jpg"' in body
          and 'alt="Audiobook cover"' in body
          and images == {"total": 1, "kept": 1, "skipped_small": 0,
                         "failed": 0} and warnings == [])
    check("access pill and canonical URL point to the Audible product page",
          ">Listen on Audible</span>" in body
          and 'href="https://www.audible.com/pd/1250834384"' in body
          and body.count(
              'href="https://www.audible.com/pd/1250834384"') >= 2)
    check("only three genre chips are shown",
          body.count('<li>') == 3
          and '<ul class="book-genres">' in body
          and "Audiobooks" not in body)
    check("chapter rows show starts and lengths",
          '<span class="book-chapter-time">18:20</span>' in body
          and '<span class="book-chapter-duration">22 min</span>' in body)
    check("part dividers and credits have distinct styles",
          'class="book-chapter book-chapter-part"' in body
          and 'class="book-chapter book-chapter-credit"' in body)
    check("short chapter lists stay in one column",
          "book-chapters-columns" not in body)
    check("overview is sanitized, linked, and heading-shifted",
          '<section class="book-overview">' in body
          and '<h3>Publisher note</h3>' in body
          and 'href="https://www.audible.com/pd/1250834384"'
          in body
          and "<script" not in body and "alert(" not in body
          and "extra image" not in body)
    check("provenance footer names both sources, ASIN, and capture date",
          "Metadata: Audible catalog API" in body
          and "Chapters: Audible content metadata" in body
          and "ASIN: 1250834384 (us)" in body
          and "Captured December 8, 2026" in body)
    check("source view has plain chapters and publisher overview",
          "<h2>Chapters</h2>" in source
          and "<li>18:20 · The Efficiency Trap · 22 min</li>" in source
          and "<h2>Publisher overview</h2>" in source
          and "<script" not in source and "alert(" not in source)

    unchanged = copy.deepcopy(payload)
    snapshot = copy.deepcopy(unchanged)
    render.validate_audiobook(unchanged)
    check("validate_audiobook leaves its input unchanged",
          unchanged == snapshot)

    different_narrator = body_of(build(lambda a: a["audiobook"].update(
        narrators=["Michael Kramer"]))[0])
    check("different narrator is named",
          "By Oliver Burkeman · Read by Michael Kramer" in different_narrator)

    series = body_of(build(lambda a: a["audiobook"].update(
        series={"name": "The Oxford History of the United States",
                "sequence": "12"}))[0])
    check("series and sequence replace the generic kicker",
          '<p class="book-kicker">The Oxford History of the United States · '
          "BOOK 12</p>" in series)
    unnamed_sequence = body_of(build(lambda a: a["audiobook"].update(
        series={"name": "The Oxford History of the United States",
                "sequence": None}))[0])
    check("a series without a sequence omits BOOK n",
          '<p class="book-kicker">The Oxford History of the United States</p>'
          in unnamed_sequence)

    none_rating = body_of(build(lambda a: a["audiobook"].update(
        rating=None))[0])
    check("a missing rating is omitted from the facts row",
          "★" not in none_rating)

    def chapter_rows(count: int) -> list[dict]:
        return [{"title": f"Chapter {i}", "start_ms": i * 60_000,
                 "length_ms": 60_000, "role": "chapter"}
                for i in range(count)]

    twenty_four = body_of(build(lambda a: a["audiobook"].update(
        chapters=chapter_rows(24)))[0])
    check("24 chapter rows stay in one column",
          "book-chapters-columns" not in twenty_four
          and twenty_four.count('class="book-chapter-time"') == 24)
    many = body_of(build(lambda a: a["audiobook"].update(
        chapters=chapter_rows(25)))[0])
    check("more than 24 chapters flow into two columns",
          "book-chapters-columns" in many
          and many.count('class="book-chapter-time"') == 25)
    bare_body = body_of(build(cover_size=None)[0])
    check("a missing cover prints a bare book plate",
          "<img" not in bare_body and "book-card-bare" in bare_body)
    _page, _source, tiny_images, tiny_warnings = build(cover_size=32)
    check("a tiny book cover is skipped with a warning",
          tiny_images["skipped_small"] == 1 and len(tiny_warnings) == 1)

    def rejects(label: str, mutate) -> None:
        article = copy.deepcopy(payload)
        mutate(article)
        try:
            render.validate_audiobook(article)
            check(f"payload rejects {label}", False)
        except render.PayloadError:
            pass

    rejects("a missing title", lambda a: a.update(title="  "))
    rejects("a non-http source URL",
            lambda a: a.update(source_url="audible:1250834384"))
    rejects("a missing audiobook object", lambda a: a.pop("audiobook"))
    rejects("an invalid ASIN",
            lambda a: a["audiobook"].update(asin="not-an-asin"))
    rejects("authors that are not a list",
            lambda a: a["audiobook"].update(authors="Oliver Burkeman"))
    rejects("a boolean runtime",
            lambda a: a["audiobook"].update(duration_minutes=True))
    rejects("an out-of-range rating",
            lambda a: a["audiobook"].update(
                rating={"average": 5.1, "count": 1}))
    rejects("a cover outside assets/",
            lambda a: a["audiobook"].update(cover="../cover.jpg"))
    rejects("a non-string genre",
            lambda a: a["audiobook"].update(genres=["Memoir", 5]))
    rejects("an unknown chapter role",
            lambda a: a["audiobook"]["chapters"].append(
                {"start_ms": 0, "length_ms": 1000, "title": "Credits",
                 "role": "credit"}))
    rejects("a negative chapter start",
            lambda a: a["audiobook"]["chapters"][2].update(
                start_ms=-1))
    rejects("a chapter without a duration",
            lambda a: a["audiobook"]["chapters"][2].pop("length_ms"))

    with tempfile.TemporaryDirectory(prefix="bob-audiobook-req-") as root:
        good = os.path.join(root, "article.json")
        with open(good, "w", encoding="utf-8") as handle:
            json.dump(payload, handle)
        bad_payload = copy.deepcopy(payload)
        bad_payload["audiobook"]["chapters"] = "chapters"
        bad = os.path.join(root, "bad.json")
        with open(bad, "w", encoding="utf-8") as handle:
            json.dump(bad_payload, handle)
        base = {"protocol": 1, "op": "render", "workdir": root,
                "out_pdf": os.path.join(root, "out.pdf")}
        try:
            _render_request(dict(base, article_json=bad))
            check("render request rejects a malformed audiobook payload",
                  False)
        except AdapterFail as exc:
            check("render request rejects malformed audiobook as invalid_request",
                  exc.kind == "invalid_request")
        try:
            accepted = _render_request(dict(base, article_json=good))
            check("render request accepts the audiobook fixture",
                  accepted[0] == good and accepted[3] == base["out_pdf"])
        except AdapterFail as exc:
            check(f"render request accepts the audiobook fixture ({exc})",
                  False)
        try:
            render.render(good, os.path.join(root, "out.pdf"), None)
            check("audiobook render without a sanitizer fails", False)
        except render.PayloadError:
            check("audiobook render without a sanitizer is not a payload "
                  "error", False)
        except render.RenderError:
            pass
    return failures


def _youtube_render_failures(fixtures_dir: str) -> list[str]:
    """Pure YouTube dossier checks: no browser, no network."""
    import copy
    import tempfile

    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import web_clip_render as render

    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(f"youtube: {label}")

    def build(payload: dict, cover_size: int | None = 300
              ) -> tuple[str, str, dict, list[str]]:
        article = copy.deepcopy(payload)
        render.validate_youtube_video(article)
        warnings: list[str] = []
        with tempfile.TemporaryDirectory(prefix="bob-youtube-") as root:
            assets = os.path.join(root, "assets")
            render_assets = os.path.join(root, "render", "assets")
            os.makedirs(render_assets)
            if cover_size is not None:
                _write_test_cover(os.path.join(assets, "thumb.jpg"),
                                  cover_size)
            prepared, images = render.prepare_youtube_video(
                article, sanitize_html, assets, render_assets, warnings)
        return (render.assemble_youtube_video(prepared),
                render.assemble_youtube_video_source(prepared),
                images, warnings)

    def body_of(page: str) -> str:
        return page.split("<body", 1)[1]

    short = _youtube_short_fixture(fixtures_dir)
    longform = _youtube_longform_fixture(fixtures_dir)

    short_page, short_source, short_images, short_warnings = build(short)
    short_body = body_of(short_page)
    check("short kicker names the channel",
          "YOUTUBE SHORT · DB Clips" in short_body
          and 'class="youtube-kicker"' in short_body)
    check("short facts show duration and date",
          "45 sec · December 17, 2026" in short_body)
    check("short has a watch pill and canonical URL",
          ">Watch on YouTube</span>" in short_body
          and 'href="https://www.youtube.com/watch?v=CikQoscoTsQ"'
          in short_body)
    check("short poster is the only image",
          short_body.count("<img") == 1
          and 'src="assets/thumb.jpg"' in short_body)
    check("short body has no chapters or description",
          "Chapters" not in short_body
          and "youtube-description" not in short_body)
    check("short source carries the watch link",
          "https://www.youtube.com/watch?v=CikQoscoTsQ" in short_source)

    long_page, long_source, long_images, long_warnings = build(longform)
    long_body = body_of(long_page)
    check("longform kicker links the channel",
          'href="https://www.youtube.com/@engtalks"' in long_body
          and "YOUTUBE · Engineering Talks" in long_body)
    check("longform facts name duration, date, and chapters",
          "2 h 27 min" in long_body and "July 1, 2026" in long_body
          and "4 chapters" in long_body)
    check("longform has watch and shared-at pills",
          ">Watch on YouTube</span>" in long_body
          and "Shared at 1:23" in long_body
          and ("watch?v=zASe_52Wtfw&amp;t=83s" in long_body
               or "watch?v=zASe_52Wtfw&t=83s" in long_page))
    check("longform chapter times deep-link",
          long_body.count('class="youtube-chapter-time"') == 4
          and "watch?v=zASe_52Wtfw" in long_body
          and ">Chapters</h2>" in long_body)
    check("longform chapter segments render real lengths",
          long_body.count('class="youtube-chapter-duration"') == 4
          and "1 min" in long_body
          and "7 min" in long_body
          and "12 min" in long_body
          and "126 min" in long_body)
    check("longform source indexes every timestamp link",
          long_source.count("watch?v=zASe_52Wtfw") >= 6
          and "<h2>Chapters</h2>" in long_source
          and "<h2>Description</h2>" in long_source)
    check("longform hero keeps 16:9 cover behavior",
          "aspect-ratio: 16 / 9" in long_page
          and "object-fit: cover" in long_page)
    check("short poster shows canonical URL once",
          "youtube-canonical-wrap" not in short_body
          and "https://www.youtube.com/watch?v=CikQoscoTsQ" in short_body)
    check("posters normalize through the episode cover path",
          short_images["kept"] == 1 and long_images["kept"] == 1
          and short_warnings == [] and long_warnings == [])

    unchanged = copy.deepcopy(longform)
    snapshot = copy.deepcopy(unchanged)
    render.validate_youtube_video(unchanged)
    check("validate_youtube_video leaves its input unchanged",
          unchanged == snapshot)

    def rejects(label: str, mutate) -> None:
        article = copy.deepcopy(longform)
        mutate(article)
        try:
            render.validate_youtube_video(article)
            check(f"payload rejects {label}", False)
        except render.PayloadError:
            pass

    rejects("a missing title", lambda a: a.update(title="  "))
    rejects("a non-http source URL",
            lambda a: a.update(source_url="youtube:zASe_52Wtfw"))
    rejects("a missing youtube_video object",
            lambda a: a.pop("youtube_video"))
    rejects("an invalid video id",
            lambda a: a["youtube_video"].update(video_id="short"))
    rejects("an unknown format",
            lambda a: a["youtube_video"].update(video_format="live"))
    rejects("a boolean duration",
            lambda a: a["youtube_video"].update(duration_seconds=True))
    rejects("a poster outside assets/",
            lambda a: a["youtube_video"].update(poster="../thumb.jpg"))
    rejects("a chapter without a title",
            lambda a: a["youtube_video"]["chapters"][0].update(title=" "))
    rejects("a negative chapter start",
            lambda a: a["youtube_video"]["chapters"][0].update(
                start_secs=-1))

    with tempfile.TemporaryDirectory(prefix="bob-youtube-req-") as root:
        good = os.path.join(root, "article.json")
        with open(good, "w", encoding="utf-8") as handle:
            json.dump(longform, handle)
        bad_payload = copy.deepcopy(longform)
        bad_payload["youtube_video"]["chapters"] = "chapters"
        bad = os.path.join(root, "bad.json")
        with open(bad, "w", encoding="utf-8") as handle:
            json.dump(bad_payload, handle)
        base = {"protocol": 1, "op": "render", "workdir": root,
                "out_pdf": os.path.join(root, "out.pdf")}
        try:
            _render_request(dict(base, article_json=bad))
            check("render request rejects a malformed video payload",
                  False)
        except AdapterFail as exc:
            check("render request rejects malformed video as invalid_request",
                  exc.kind == "invalid_request")
        try:
            accepted = _render_request(dict(base, article_json=good))
            check("render request accepts the longform fixture",
                  accepted[0] == good and accepted[3] == base["out_pdf"])
        except AdapterFail as exc:
            check(f"render request accepts the longform fixture ({exc})",
                  False)
        try:
            render.render(good, os.path.join(root, "out.pdf"), None)
            check("video render without a sanitizer fails", False)
        except render.PayloadError:
            check("video render without a sanitizer is not a payload "
                  "error", False)
        except render.RenderError:
            pass
    return failures


def _episode_browser_failures(fixtures_dir: str) -> list[str]:
    """Print the fixture dossier through the real ``render`` op."""
    import tempfile

    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(f"episode render op: {label}")

    with tempfile.TemporaryDirectory(prefix="bob-episode-op-") as root:
        article_dir = os.path.join(root, "article")
        workdir = os.path.join(root, "work")
        os.makedirs(article_dir)
        article_json = os.path.join(article_dir, "article.json")
        with open(article_json, "w", encoding="utf-8") as handle:
            json.dump(_episode_fixture(fixtures_dir), handle)
        _write_test_cover(os.path.join(article_dir, "assets", "cover.jpg"))
        out_pdf = os.path.join(root, "episode.pdf")
        try:
            response = op_render({
                "protocol": 1, "op": "render", "article_json": article_json,
                "workdir": workdir, "out_pdf": out_pdf,
                "tables": {"layout": "auto", "prose_words": 12}})
        except AdapterFail as exc:
            check(f"render succeeds ({exc.kind}: {exc.message})", False)
            return failures
        check("ok response", response.get("ok") is True
              and response.get("op") == "render")
        check("pdf written with the reported size",
              os.path.isfile(out_pdf)
              and os.path.getsize(out_pdf) == response.get("pdf_bytes"))
        with open(out_pdf, "rb") as handle:
            pdf = handle.read()
        check("pdf is a PDF with bookmarks",
              pdf.startswith(b"%PDF") and b"/Outlines" in pdf)
        check("cover is the only image",
              response.get("images") == {"total": 1, "kept": 1,
                                         "skipped_small": 0, "failed": 0})
        source_html = response.get("source_html") or ""
        check("render dir goes under workdir",
              source_html.startswith(workdir + os.sep)
              and os.path.isfile(response.get("code_anchors") or ""))
        try:
            with open(source_html, encoding="utf-8") as handle:
                source = handle.read()
        except OSError:
            source = ""
        check("source view written",
              "<h2>Sponsors</h2>" in source and "<li>0:00 Intro</li>" in source)
        check("table report present",
              (response.get("tables") or {}).get("version") == 1)
        check("no warnings", response.get("warnings") == [])
    return failures


def _youtube_browser_failures(fixtures_dir: str) -> list[str]:
    """Print both video fixtures through the real ``render`` op.

    Where ``mutool`` is installed, also assert the Short Poster is one
    page and the Long-Form Dossier embeds clickable ``?t=`` URI
    annotations; otherwise those two checks skip.
    """
    import shutil
    import subprocess
    import tempfile

    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(f"youtube render op: {label}")

    def render_fixture(name: str, portrait: bool = False) -> tuple[str, dict]:
        with open(os.path.join(fixtures_dir, name),
                  encoding="utf-8") as handle:
            payload = json.load(handle)
        root = tempfile.mkdtemp(prefix="bob-youtube-op-")
        article_dir = os.path.join(root, "article")
        workdir = os.path.join(root, "work")
        os.makedirs(article_dir)
        article_json = os.path.join(article_dir, "article.json")
        with open(article_json, "w", encoding="utf-8") as handle:
            json.dump(payload, handle)
        thumb = os.path.join(article_dir, "assets", "thumb.jpg")
        if portrait or name == "youtube_short.json":
            _write_portrait_cover(thumb, 720, 1280)
        else:
            _write_test_cover(thumb)
        out_pdf = os.path.join(root, "video.pdf")
        response = op_render({
            "protocol": 1, "op": "render", "article_json": article_json,
            "workdir": workdir, "out_pdf": out_pdf,
            "tables": {"layout": "auto", "prose_words": 12}})
        return out_pdf, response

    def pdf_page_count(pdf: str) -> int | None:
        if shutil.which("mutool") is None:
            return None
        try:
            out = subprocess.run(["mutool", "show", pdf, "grep", "/Type"],
                                 capture_output=True, text=True,
                                 timeout=60).stdout
        except (OSError, subprocess.SubprocessError):
            return None
        import re
        return len(re.findall(r"/Type\s*/Page[^s]", out))

    def pdf_uris(pdf: str) -> list[str] | None:
        if shutil.which("mutool") is None:
            return None
        try:
            out = subprocess.run(["mutool", "show", pdf, "grep", "URI"],
                                 capture_output=True, text=True,
                                 timeout=60).stdout
        except (OSError, subprocess.SubprocessError):
            return None
        import re
        return sorted(set(re.findall(r"URI\s*\(([^)]+)\)", out)))

    try:
        short_pdf, short_response = render_fixture("youtube_short.json")
    except AdapterFail as exc:
        check(f"short renders ({exc.kind}: {exc.message})", False)
        return failures
    check("short ok response", short_response.get("ok") is True)
    with open(short_pdf, "rb") as handle:
        short_bytes = handle.read()
    check("short pdf is a PDF with bookmarks",
          short_bytes.startswith(b"%PDF") and b"/Outlines" in short_bytes)
    check("short poster is the only image",
          short_response.get("images") == {"total": 1, "kept": 1,
                                           "skipped_small": 0,
                                           "failed": 0})
    check("short has no warnings", short_response.get("warnings") == [])
    short_pages = pdf_page_count(short_pdf)
    if short_pages is not None:
        check("short poster is one page", short_pages == 1)

    try:
        long_pdf, long_response = render_fixture("youtube_longform.json")
    except AdapterFail as exc:
        check(f"longform renders ({exc.kind}: {exc.message})", False)
        return failures
    check("longform ok response", long_response.get("ok") is True)
    with open(long_pdf, "rb") as handle:
        long_bytes = handle.read()
    check("longform pdf is a PDF with bookmarks",
          long_bytes.startswith(b"%PDF") and b"/Outlines" in long_bytes)
    long_source = ""
    try:
        with open(long_response.get("source_html") or "",
                  encoding="utf-8") as handle:
            long_source = handle.read()
    except OSError:
        pass
    check("longform source view carries chapters and description",
          "<h2>Chapters</h2>" in long_source
          and "<h2>Description</h2>" in long_source)
    check("longform has no warnings", long_response.get("warnings") == [])
    long_uris = pdf_uris(long_pdf)
    if long_uris is not None:
        moments = [uri for uri in long_uris
                   if "youtube.com/watch" in uri and "t=" in uri]
        check("longform embeds clickable ?t= annotations",
              len(moments) >= 4)
    return failures


def self_test() -> int:
    """Exercise the offline paths, plus fixtures when a browser exists."""
    # The browser fixtures exercise Chrome launch itself, including its
    # profile socket. Keep their workdirs short even inside SASE's deep
    # per-agent TMPDIR; production callers pass ScratchDir-owned paths.
    import tempfile
    if os.path.isdir("/tmp"):
        tempfile.tempdir = "/tmp"

    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(label)

    # -- Bundled browser discovery without a browser or driver --------------
    import glob
    global BROWSER_CANDIDATE_PATHS
    original_candidates = BROWSER_CANDIDATE_PATHS
    original_env = {name: os.environ.get(name) for name in
                    ("BOB_CHROME", "PLAYWRIGHT_BROWSERS_PATH")}
    try:
        with tempfile.TemporaryDirectory(prefix="bob-browser-discovery-") as root:
            BROWSER_CANDIDATE_PATHS = ()
            os.environ.pop("BOB_CHROME", None)
            os.environ["PLAYWRIGHT_BROWSERS_PATH"] = root
            for revision in ("999", "1248", "unknown"):
                # Use the host's layout for the end-to-end discovery check.
                layout = ("chrome-mac-arm64/Google Chrome for Testing.app/"
                          "Contents/MacOS/Google Chrome for Testing"
                          if sys.platform == "darwin" else "chrome-linux64/chrome")
                stub = os.path.join(root, f"chromium-{revision}", layout)
                os.makedirs(os.path.dirname(stub), exist_ok=True)
                with open(stub, "w", encoding="utf-8") as handle:
                    handle.write("#!/bin/sh\necho 'Chromium 156.0.8078.4'\n")
                os.chmod(stub, 0o755)
            expected = os.path.join(root, "chromium-1248", layout)
            browser = discover_browser()
            check("bundled discovery chooses newest numeric revision",
                  browser is not None and browser["path"] == expected)
            check("bundled discovery launches the discovered executable",
                  browser is not None and browser["kind"] == "chromium"
                  and browser["launch"] == {"executable_path": expected})
            check("unnumbered bundled revisions sort last",
                  "chromium-unknown" in _bundled_chromium_candidates()[-1])
            for layout in (
                "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/"
                "Google Chrome for Testing",
                "chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/"
                "Google Chrome for Testing",
                "chrome-mac/Chromium.app/Contents/MacOS/Chromium",
            ):
                binary = os.path.join(root, "chromium-1248", layout)
                os.makedirs(os.path.dirname(binary), exist_ok=True)
                with open(binary, "w", encoding="utf-8") as handle:
                    handle.write("#!/bin/sh\necho 'Chromium 156.0.8078.4'\n")
                os.chmod(binary, 0o755)
                matches = [path for pattern in
                           _bundled_chromium_patterns(root, "darwin")
                           for path in glob.glob(pattern)]
                check(f"bundled macOS layout {layout}", binary in matches)
    finally:
        BROWSER_CANDIDATE_PATHS = original_candidates
        for name, value in original_env.items():
            if value is None:
                os.environ.pop(name, None)
            else:
                os.environ[name] = value

    # -- Date parsing -----------------------------------------------------
    check("date april-long",
          parse_published("April 27, 2026") == "2026-04-27")
    check("date april-short",
          parse_published("Apr 5, 2026") == "2026-04-05")
    check("date day-first",
          parse_published("27 April 2026") == "2026-04-27")
    check("date iso", parse_published("2026-04-27") == "2026-04-27")
    check("date iso-datetime",
          parse_published("2026-03-08T03:45:54Z") == "2026-03-08")
    check("date sept", parse_published("Sept. 1, 2026") == "2026-09-01")
    check("date garbage", parse_published("sometime last spring") is None)
    check("date empty", parse_published("") is None)
    check("date non-string", parse_published(None) is None)

    # -- Probe classification on recorded probe dicts ----------------------
    challenged = {"title": "Just a moment...",
                  "challengeDom": True, "loginPhrases": [],
                  "articleCandidate": False, "visibleWords": 12}
    check("probe challenge",
          classify_probe(challenged, False)[0] == "challenged")
    plain = {"title": "Real article", "challengeDom": False,
             "loginPhrases": [], "articleCandidate": True,
             "visibleWords": 9000}
    check("probe cf-header",
          classify_probe(plain, True)[0] == "challenged")
    check("probe empty-title",
          classify_probe({**plain, "title": "  "}, False)[0] == "loading")
    login = {"title": "Inside the launch", "challengeDom": False,
             "loginPhrases": ["subscribe to continue reading"],
             "articleCandidate": True, "visibleWords": 120}
    check("probe login", classify_probe(login, False)[0] == "login")
    check("probe login-needs-few-words",
          classify_probe({**login, "visibleWords": 900}, False)[0] == "ready")
    check("probe ready", classify_probe(plain, False)[0] == "ready")

    # -- Metadata layering, including the OpenAI embed-date trap -----------
    title, source = layer_title(
        "An open-source spec for orchestration: Symphony",
        "An open-source spec for orchestration: Symphony | Example",
        "An open-source spec for orchestration: Symphony",
        "article")
    check("title h1 wins", title.startswith("An open-source spec")
          and source == "h1")
    check("title suffix stripped",
          layer_title(None, "Some Post | Example", None, "x")[0]
          == "Some Post")
    check("title url-slug fallback",
          layer_title(None, None, None, "hello_world")[1] == "url-slug")
    check("gist owner comes from owner/id URL",
          gist_owner("https://gist.github.com/karpathy/442a6bf")
          == "karpathy")
    check("gist owner is host-specific",
          gist_owner("https://example.com/karpathy/442a6bf") is None)
    check("gist content heading wins across files",
          layer_gist_title([
              {"name": "first.md", "headings": []},
              {"name": "second.md", "headings": ["Content title"]},
          ]) == ("Content title", "gist-heading"))
    check("gist missing-H1 fallback uses first readable filename",
          layer_gist_title([
              {"name": "research-notes.md", "headings": []},
              {"name": "supporting_data.txt", "headings": []},
          ]) == ("research notes", "gist-filename"))
    author, asource = layer_author(
        None, None, "Alex Kotliarskyi, Victor Zhu, and Zach Brock",
        "Someone Else", ["@symphonydev"])
    check("author byline", author.startswith("Alex") and asource == "byline")
    check("author embed-handle discarded",
          layer_author(None, "@symphonydev", None, "Fallback Name",
                       ["@symphonydev"]) == ("Fallback Name", "defuddle"))
    check("author by-prefix stripped",
          layer_author(None, None, "By Jane Reporter", None, [])[0]
          == "Jane Reporter")
    check("generic numeric author remains eligible",
          layer_author("262588213843476", None, None, None, [])
          == ("262588213843476", "json-ld"))
    published, psource = layer_published(
        None, None, ["April 27, 2026"], "2026-03-08T03:45:54Z",
        ["2026-03-08T03:45:54Z"])
    check("published visible beats embed tweet date",
          published == "2026-04-27" and psource == "visible-date")
    check("published defuddle lonely embed date refused",
          layer_published(None, None, [], "2026-03-08T03:45:54Z",
                          ["2026-03-08T03:45:54Z"]) == (None, None))
    check("published json-ld first",
          layer_published("2026-01-02", "2026-05-05", ["April 27, 2026"],
                          None, []) == ("2026-01-02", "json-ld"))
    check("site og", layer_site("Example", "Other", "example.com")
          == ("Example", "og:site_name"))
    check("site host fallback",
          layer_site(None, None, "example.com")
          == ("example.com", "host"))
    check("table settings default to auto and twelve words",
          _table_settings({}) == {"layout": "auto", "prose_words": 12})
    check("table settings accept explicit config",
          _table_settings({"tables": {"layout": " RECORDS ",
                                       "prose_words": 20}})
          == {"layout": "records", "prose_words": 20})

    def _invalid_table_settings(value) -> bool:
        try:
            _table_settings({"tables": value})
        except AdapterFail as exc:
            return exc.kind == "invalid_request"
        return False

    check("malformed table settings are invalid requests",
          all(_invalid_table_settings(value) for value in (
              None, [], {"layout": "rows"},
              {"prose_words": True}, {"prose_words": 201})))

    # -- Text cleanup -------------------------------------------------------
    cleaned, dropped = clean_text_html(
        "<h1>Symphony</h1><p>soft\xadhy\u00adphen and\u2060word joiner\u200bhere"
        " <a>link (opens in a new window)</a></p>", "Symphony!")
    check("cleanup drops repeating lead heading", dropped
          and "<h1>" not in cleaned)
    check("cleanup strips invisible chars",
          "\xad" not in cleaned and "\ufeff" not in cleaned
          and "\u2060" not in cleaned and "\u200b" not in cleaned)
    check("cleanup strips open suffix",
          "(opens in a new window)" not in cleaned and "link</a>" in cleaned)
    check("cleanup keeps foreign heading",
          clean_text_html("<h1>Other</h1><p>x</p>", "Symphony")[1] is False)

    restored_languages = restore_code_languages(
        '<pre><code class="language-shell">echo hi</code></pre>'
        '<pre><code class="language-mermaid">graph TD\n  A --&gt; B</code></pre>',
        "<pre><code>echo hi</code></pre>"
        "<pre><code>graph TD\n  A --&gt; B</code></pre>",
    )
    check("restore re-applies mermaid and shell language classes",
          'class="language-shell"' in restored_languages
          and 'class="language-mermaid"' in restored_languages)
    check("restore is a no-op when the language class survived",
          restore_code_languages(
              '<pre><code class="language-mermaid">graph TD</code></pre>',
              '<pre><code class="language-mermaid">graph TD</code></pre>',
          ) == '<pre><code class="language-mermaid">graph TD</code></pre>')

    # -- nh3 allowlist on the hostile fixture --------------------------------
    fixtures_dir = os.path.join(WEB_CLIP_DIR, "fixtures")
    with open(os.path.join(fixtures_dir, "hostile.html"),
              encoding="utf-8") as handle:
        hostile = handle.read()
    safe = sanitize_html(hostile)
    check("sanitize kills scripts", "<script" not in safe)
    check("sanitize kills handlers", "onerror" not in safe)
    check("sanitize kills javascript urls", "javascript:" not in safe)
    check("sanitize kills iframes", "<iframe" not in safe)
    check("sanitize kills forms", "<form" not in safe and "<input" not in safe)
    check("sanitize keeps footnote anchors",
          'id="fnref-1"' in safe and 'href="#fn-1"' in safe)
    check("sanitize keeps svg shell",
          "<svg" in safe and "<circle" in safe)
    check("sanitize keeps the live-svg marker",
          'data-bob-svg="1"' in sanitize_html(
              '<svg data-bob-svg="1"><circle r="3"/></svg>'))
    check("sanitize keeps math",
          "<math>" in safe and "<mi>x</mi>" in safe)
    check("sanitize keeps code and details",
          "<pre>" in safe and "<details>" in safe)
    check("sanitize keeps prose",
          "genuine text" in safe and "footnote anchor" in safe)

    # -- Fidelity verdicts ---------------------------------------------------
    status, warnings, thin = fidelity_verdict(
        {"large_media": 2, "code_blocks": 1, "words": 10858},
        {"large_media": 2, "code_blocks": 1, "words": 8921})
    check("fidelity ok", status == "ok" and warnings == [] and thin is None)
    status, warnings, thin = fidelity_verdict(
        {"large_media": 2, "code_blocks": 1, "words": 10858},
        {"large_media": 1, "code_blocks": 0, "words": 3000})
    check("fidelity warn",
          status == "warn" and len(warnings) == 3 and thin is None)
    _status, _warnings, thin = fidelity_verdict(
        {"large_media": 0, "code_blocks": 0, "words": 900},
        {"large_media": 0, "code_blocks": 0, "words": 120})
    check("fidelity thin", thin is not None and thin.kind == "thin")
    check("fidelity thin needs long page",
          fidelity_verdict({"words": 300}, {"words": 120})[2] is None)

    # -- Envelope validation --------------------------------------------------
    for bad in ({"protocol": 999, "op": "ping"},
                {"protocol": 1, "op": "bogus"},
                {"protocol": 1, "op": ["ping"]},
                ["ping"]):
        try:
            validate_request(bad)
            check(f"envelope rejects {bad!r}", False)
        except AdapterFail as exc:
            check(f"envelope rejects {bad!r}",
                  exc.kind == "invalid_request")
    check("defuddle pinned",
          DEFUDDLE_VERSION == "0.19.4"
          and os.path.isfile(DEFUDDLE_JS_PATH))
    check("mermaid pinned",
          MERMAID_VERSION == "12.2.0"
          and os.path.isfile(MERMAID_JS_PATH))
    try:
        with open(MERMAID_JS_PATH, "rb") as handle:
            mermaid_bytes = handle.read()
        check("Mermaid bundle sha256",
              hashlib.sha256(mermaid_bytes).hexdigest() == MERMAID_SHA256)
        check("Mermaid bundle has no dynamic imports",
              b"import(" not in mermaid_bytes)
    except OSError:
        check("Mermaid bundle is readable", False)
    check("snapshot.js present",
          os.path.isfile(SNAPSHOT_JS_PATH))
    check("vendor readme present",
          os.path.isfile(vendor_path("README.md")))

    # -- Mermaid request validation, entirely offline ---------------------
    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import diagram_render as _diagram_render

    diagram_item = {"id": "a" * 40, "source": "flowchart LR\nA-->B"}
    diagram_request = {
        "protocol": 1,
        "op": "diagrams",
        "workdir": os.path.abspath(os.path.join(os.sep, "tmp", "bob-diagrams")),
        "items": [diagram_item],
        "item_timeout_s": 10,
    }
    try:
        _diagram_render.validate_request(diagram_request)
        check("diagrams valid request", True)
    except _diagram_render.DiagramRequestError:
        check("diagrams valid request", False)
    try:
        _diagram_render.validate_request({
            **diagram_request,
            "items": [{**diagram_item, "kind": "mermaid"}],
        })
        check("diagrams kind mermaid", True)
    except _diagram_render.DiagramRequestError:
        check("diagrams kind mermaid", False)
    try:
        _diagram_render.validate_request({
            **diagram_request,
            "items": [{
                "id": "b" * 40,
                "source": "<svg xmlns='http://www.w3.org/2000/svg'/>",
                "kind": "svg",
            }],
        })
        check("diagrams kind svg", True)
    except _diagram_render.DiagramRequestError:
        check("diagrams kind svg", False)

    invalid_diagram_requests = [
        ("bad id", {**diagram_request,
                     "items": [{"id": "not-a-sha1", "source": "x"}]}),
        ("relative workdir", {**diagram_request, "workdir": "relative"}),
        ("item cap", {**diagram_request,
                       "items": [diagram_item] * 201}),
        ("unknown request field", {**diagram_request, "unexpected": True}),
        ("unknown item field", {**diagram_request,
                                "items": [{**diagram_item, "unexpected": True}]}),
        ("bad kind", {**diagram_request,
                      "items": [{**diagram_item, "kind": "dot"}]}),
        ("non-positive timeout", {**diagram_request, "item_timeout_s": 0}),
    ]
    for label, invalid in invalid_diagram_requests:
        try:
            _diagram_render.validate_request(invalid)
            check(f"diagrams reject {label}", False)
        except _diagram_render.DiagramRequestError:
            check(f"diagrams reject {label}", True)
    check("diagram font present",
          os.path.isfile(reader_font_source_path("DejaVuSans.ttf")))
    check("diagram font license present",
          os.path.isfile(reader_font_source_path("DEJAVU_LICENSE.txt")))
    check("Mermaid license present",
          os.path.isfile(vendor_path("MERMAID_LICENSE")))

    # -- Reader renderer: fonts, template, and pure assembly ----------------
    if WEB_CLIP_DIR not in sys.path:
        sys.path.insert(0, WEB_CLIP_DIR)
    import web_clip_render as _render

    expected_fonts = (
        "SourceSerif4SmText-Regular.otf",
        "SourceSerif4SmText-It.otf",
        "SourceSerif4SmText-Semibold.otf",
        "SourceSerif4SmText-SemiboldIt.otf",
        "Inter-Regular.otf",
        "Inter-Italic.otf",
        "Inter-Medium.otf",
        "Inter-SemiBold.otf",
        "Inter-SemiBoldItalic.otf",
        "JetBrainsMono-Regular.ttf",
        "JetBrainsMono-Bold.ttf",
    )
    for name in expected_fonts:
        check(f"reader font present {name}",
              _render.resolve_font_path(name) is not None)
    inter = _render.resolve_font_path("Inter-Regular.otf")
    jetbrains = _render.resolve_font_path("JetBrainsMono-Regular.ttf")
    if inter:
        converted = _render.ensure_truetype(inter)
        check("cff print face converts to truetype",
              converted.endswith(".ttf") and converted != inter)
    else:
        check("cff print face converts to truetype", False)
    if jetbrains:
        check("truetype print face is served as-is",
              _render.ensure_truetype(jetbrains) == jetbrains)
    else:
        check("truetype print face is served as-is", False)
    leftover_woff2 = []
    for directory in _reader_font_dirs():
        try:
            leftover_woff2.extend(
                name for name in os.listdir(directory)
                if name.endswith(".woff2")
            )
        except OSError:
            pass
    check("reader fonts have no variable woff2", leftover_woff2 == [])
    check("reader OFL present",
          os.path.isfile(reader_font_source_path("OFL.txt")))
    check("reader fonts readme present",
          os.path.isfile(reader_font_source_path("README.md")))
    check("ping reports bundled fonts",
          available_fonts() == ["Source Serif 4", "Inter", "JetBrains Mono"])
    css_path = os.path.join(WEB_CLIP_DIR, "template", "reader.css")
    check("reader css present", os.path.isfile(css_path))
    try:
        with open(css_path, encoding="utf-8") as handle:
            css = handle.read()
    except OSError:
        css = ""
    for needle in ("@page", "size: Letter", "counter(page)",
                   "counter(pages)", "hyphens: manual",
                   "font-variant-ligatures: none", "@font-face",
                   "Source Serif 4", "Inter", "JetBrains Mono",
                   "/fonts/", "#2b4c7e", "format(\"opentype\")",
                   "SourceSerif4SmText-Regular.otf"):
        check(f"reader css has {needle!r}", needle in css)
    check("reader css has no variable woff2 faces",
          "woff2-variations" not in css and ".woff2" not in css)

    check("long date formats",
          _render.format_long_date("2026-04-27") == "April 27, 2026")
    check("long date empty",
          _render.format_long_date(None) is None
          and _render.format_long_date("not a date") is None)
    check("footer title short unchanged",
          _render.short_footer_title("A short title") == "A short title")
    long_title = ("An open-source spec for Codex orchestration: "
                    "Symphony and its fleet of agents today")
    check("footer title truncated",
          len(_render.short_footer_title(long_title)) <= 61
          and _render.short_footer_title(long_title).endswith("…"))
    check("css string escaped",
          _render.css_escape_string('a"b\\c') == 'a\\"b\\\\c')
    check("css string escapes angle brackets",
          _render.css_escape_string("</style><img>")
          == "\\3c /style\\3e \\3c img\\3e ")
    check("headings shift to h2",
          "<h2>" in _render.shift_headings("<h1>T</h1><h2>U</h2>")
          and "<h1>" not in _render.shift_headings("<h1>T</h1>"))
    check("headings cap at h6",
          "<h7" not in _render.shift_headings("<h6>Deep</h6><h5>D</h5>"))
    check("headings untouched without shift",
          _render.shift_headings("<h2>T</h2>") == "<h2>T</h2>")
    check("dek dropped when repeating lead",
          _render.show_dek("Hello world", "<p>Hello world, today.</p>") is None)
    check("dek kept when distinct",
          _render.show_dek("A standalone dek", "<p>Other text.</p>")
          == "A standalone dek")

    assembled = _render.assemble({
        "title": 'Symphony <b>& "friends"',
        "author": "Alex <i>X</i>",
        "published": "2026-04-27",
        "captured": "2026-10-01",
        "site": "Example",
        "description": "A standalone dek.",
        "html": "<h1>Head</h1><p>Body.</p>",
        "source_url": "https://example.com/x?a=1&b=2",
        "word_count": 42,
    })
    check("assemble escapes title",
          '<h1 class="masthead-title">Symphony &lt;b&gt;&amp; '
          '&quot;friends&quot;</h1>' in assembled)
    check("assemble shifts body heading",
          "<h1>Head</h1>" not in assembled and "<h2>Head</h2>" in assembled)
    check("assemble masthead",
          'class="masthead-title"' in assembled
          and "April 27, 2026" in assembled
          and "October 1, 2026" in assembled
          and "42 words" in assembled
          and "A standalone dek." in assembled)
    check("assemble csp and title",
          "Content-Security-Policy" in assembled
          and "bob-clip.invalid" in assembled
          and "<title>Symphony" in assembled
          and "/template/reader.css" in assembled)
    check("assemble footer string",
          "@bottom-left" in assembled and "content:" in assembled)
    check("assemble drops first-page footer title",
          "@page :first" in assembled and "content: none" in assembled)
    breakout_title = "</style><img src=x onerror=alert(1)>"
    assembled_breakout = _render.assemble({
        "title": breakout_title,
        "author": None,
        "published": None,
        "captured": "2026-10-01",
        "site": "Example",
        "description": None,
        "html": "<p>Body.</p>",
        "source_url": "https://example.com/x",
        "word_count": 1,
    })
    check("assemble css title cannot break out of style",
          "</style><img" not in assembled_breakout
          and "\\3c /style\\3e " in assembled_breakout)

    import tempfile as _offline_tf

    offline_dir = _offline_tf.mkdtemp(prefix="bob-clip-render-test-")
    offline_assets = os.path.join(offline_dir, "assets")
    os.makedirs(offline_assets, exist_ok=True)
    try:
        from PIL import Image as _Image

        big = _Image.new("RGB", (2000, 100), (200, 30, 30))
        big.save(os.path.join(offline_assets, "big.png"))
        small = _Image.new("RGB", (10, 10), (30, 200, 30))
        small.save(os.path.join(offline_assets, "small.png"))
    except Exception as exc:  # noqa: BLE001 - pillow is a hard dep here
        check(f"render test images written ({exc})", False)
    with open(os.path.join(offline_assets, "pic.svg"), "w",
              encoding="utf-8") as handle:
        handle.write('<svg data-bob-svg="1" onload="evil()">'
                     "<script>alert(1)</script><circle r=\"3\"/></svg>")
    markup = ('<p><img src="assets/big.png" alt="big">'
              '<img src="assets/small.png" alt="tiny">'
              '<img src="assets/pic.svg" alt="vec">'
              '<img src="assets/missing.png" alt="gone"></p>')
    render_assets = os.path.join(offline_dir, "render", "assets")
    normalized, manifest = _render.normalize_images(
        markup, offline_assets, render_assets, [])
    check("normalize keeps big raster as jpeg",
          manifest["kept"] == 2 and 'src="assets/big.jpg"' in normalized)
    check("normalize skips small and missing",
          manifest["skipped_small"] == 1 and manifest["failed"] == 1
          and "small.png" not in normalized
          and "missing.png" not in normalized)
    try:
        from PIL import Image as _Image2

        with _Image2.open(os.path.join(render_assets, "big.jpg")) as view:
            check("normalize downscales to 1600",
                  max(view.width, view.height) <= 1600)
    except Exception:  # noqa: BLE001 - absence is already a failure above
        check("normalize downscales to 1600", False)
    with open(os.path.join(render_assets, "pic.svg"),
              encoding="utf-8") as handle:
        cleaned_svg = handle.read()
    check("normalize cleans svg",
          "<script" not in cleaned_svg and "onload" not in cleaned_svg)

    class _ImageResponse:
        status = 200
        headers = {"content-type": "image/png"}

        @staticmethod
        def body() -> bytes:
            return b"test image bytes"

    class _ImageApi:
        @staticmethod
        def get(_url: str, **_kwargs):
            return _ImageResponse()

    class _RedirectResponse:
        def __init__(self, status: int, headers: dict,
                     body: bytes = b"") -> None:
            self.status = status
            self.headers = headers
            self._body = body

        def body(self) -> bytes:
            return self._body

    class _RecordingApi:
        def __init__(self, responses: dict[str, object]) -> None:
            self.calls: list[tuple[str, str, object]] = []
            self.responses = responses

        def get(self, url: str, **kwargs):
            self.calls.append(("get", url, kwargs.get("max_redirects")))
            return self.responses[url]

        def head(self, url: str, **kwargs):
            self.calls.append(("head", url, kwargs.get("max_redirects")))
            return self.responses[url]

    class _NoFetchApi:
        @staticmethod
        def get(url: str, **_kwargs):
            raise AssertionError(f"must not fetch {url}")

        @staticmethod
        def head(url: str, **_kwargs):
            raise AssertionError(f"must not fetch {url}")

    _begin_capture_host_cache()
    check("loopback is not global", not host_is_global("127.0.0.1"))
    check("rfc1918 is not global", not host_is_global("192.168.1.1"))
    check("host verdict is cached", "127.0.0.1" in _host_global_cache)
    _begin_capture_host_cache()
    check("host cache is per capture", "127.0.0.1" not in _host_global_cache)

    public_pdf = "http://8.8.8.8/doc.pdf"
    private_pdf = "http://127.0.0.1:9000/x.pdf"
    redirect_api = _RecordingApi({
        public_pdf: _RedirectResponse(302, {"Location": private_pdf}),
        private_pdf: _RedirectResponse(
            200, {"content-type": "application/pdf"}, b"%PDF"),
    })
    redirect_refused = False
    try:
        guarded_fetch(redirect_api, public_pdf)
    except GuardedFetchError as exc:
        redirect_refused = "127.0.0.1" in str(exc)
    check("redirect to private is refused before the private hop",
          redirect_refused
          and redirect_api.calls == [("get", public_pdf, 0)])

    relative_api = _RecordingApi({
        "http://8.8.8.8/a": _RedirectResponse(302, {"location": "/b"}),
        "http://8.8.8.8/b": _RedirectResponse(
            200, {"content-type": "application/pdf"}, b"%PDF-1"),
    })
    relative_response = guarded_fetch(relative_api, "http://8.8.8.8/a")
    check("relative redirect stays on the public hop",
          relative_response.body() == b"%PDF-1"
          and relative_api.calls == [
              ("get", "http://8.8.8.8/a", 0),
              ("get", "http://8.8.8.8/b", 0),
          ])

    loop_api = _RecordingApi({})

    def _loop_get(url: str, **kwargs):
        loop_api.calls.append(("get", url, kwargs.get("max_redirects")))
        return _RedirectResponse(302, {"Location": url})

    loop_api.get = _loop_get  # type: ignore[method-assign]
    loop_refused = False
    try:
        guarded_fetch(loop_api, public_pdf)
    except GuardedFetchError as exc:
        loop_refused = "too many redirects" in str(exc)
    check("redirect hop cap is enforced",
          loop_refused
          and len(loop_api.calls) == MAX_FETCH_REDIRECTS + 1)

    probe_api = _RecordingApi({
        public_pdf: _RedirectResponse(302, {"Location": private_pdf}),
        private_pdf: _RedirectResponse(
            200, {"content-type": "application/pdf"}, b"%PDF"),
    })
    check("pdf probe treats a private redirect as not a pdf",
          _probe_pdf(probe_api, public_pdf) is False
          and all(url != private_pdf for _, url, _ in probe_api.calls))
    download_refused = False
    try:
        _download_remote_pdf(
            redirect_api, public_pdf,
            os.path.join(offline_dir, "refused.pdf"))
    except AdapterFail as exc:
        download_refused = (exc.kind == "network"
                            and "127.0.0.1" in exc.message)
    check("pdf download refuses a redirect to a private host",
          download_refused
          and not os.path.isfile(os.path.join(offline_dir, "refused.pdf")))

    _set_resolve_override({"example.com": ["8.8.8.8"]})
    try:
        localized_dir = os.path.join(offline_dir, "localized-assets")
        os.makedirs(localized_dir, exist_ok=True)
        localized_markup, _localized_images = _localize_images(
            _ImageApi(),
            '<img src="https://example.com/pic.png?a=1&amp;b=2" '
            'alt="remote" title="original title">'
            '<img src="data:image/png;base64,bm90LWltYWdl" alt="inline">'
            '<svg data-bob-svg="1"><circle r="3"/></svg>',
            localized_dir, "https://example.com/article",
            time.monotonic() + 30, [])
    finally:
        _set_resolve_override(None)
    check("image localization keeps remote origin",
          'data-bob-origin="https://example.com/pic.png?a=1&amp;b=2"'
          in localized_markup)
    check("localized data and inline SVG images have no remote origin",
          localized_markup.count("data-bob-origin=") == 1)
    source_image_markup = _render.source_images(localized_markup)
    check("source images restore only original remote attributes",
          source_image_markup ==
          '<img src="https://example.com/pic.png?a=1&amp;b=2" '
          'alt="remote" title="original title">'
          and "assets/" not in source_image_markup
          and "data-bob-origin" not in source_image_markup)

    private_warnings: list[str] = []
    private_dir = os.path.join(offline_dir, "private-assets")
    os.makedirs(private_dir, exist_ok=True)
    private_markup, private_images = _localize_images(
        _NoFetchApi(),
        '<img src="http://192.168.1.1/cgi/reboot" alt="lan">'
        '<img src="http://127.0.0.1/secret.png" alt="loop">',
        private_dir, "https://example.com/article", time.monotonic() + 30,
        private_warnings)
    check("private image src is dropped without a fetch",
          private_images["failed"] == 2 and private_images["kept"] == 0
          and "<img" not in private_markup
          and any("dropped image" in warning for warning in private_warnings)
          and os.listdir(private_dir) == [])

    # -- Podcast episode dossier: payload, assembly, and source view ---------
    for failure in _episode_render_failures(fixtures_dir):
        check(failure, False)

    # -- Audiobook Book Dossier: payload, assembly, and source view ----------
    for failure in _audiobook_render_failures(fixtures_dir):
        check(failure, False)

    # -- YouTube Video Dossier: payload, assembly, and source view ----------
    for failure in _youtube_render_failures(fixtures_dir):
        check(failure, False)

    # -- Redirect/websocket guards and positional img parsing ---------------
    _set_resolve_override({"public.example": ["8.8.8.8"],
                           "private.example": ["10.0.0.5"]})
    try:
        class _FakeNavRequest:
            def __init__(self, url, redirected_from=None):
                self.url = url
                self.redirected_from = redirected_from

        class _FakeNav:
            def __init__(self, request):
                self.request = request

        class _FakePage:
            def __init__(self, url):
                self.url = url

        public_page = _FakePage("https://public.example/article")
        public_nav = _FakeNav(
            _FakeNavRequest("https://public.example/article"))
        check("clean navigation has no private hop",
              _private_landing_url(public_page, public_nav,
                                   "https://public.example/article") is None)
        check("private final navigation URL is refused",
              _private_landing_url(
                  _FakePage("http://192.168.1.1/admin"),
                  _FakeNav(_FakeNavRequest("http://192.168.1.1/admin")),
                  "https://public.example/article")
              == "http://192.168.1.1/admin")
        redirect_chain = _FakeNavRequest(
            "https://public.example/article",
            _FakeNavRequest("https://private.example/login",
                            _FakeNavRequest("https://public.example/start")))
        check("redirect chain through a private host is refused",
              _private_landing_url(
                  public_page, _FakeNav(redirect_chain),
                  "https://public.example/start")
              == "https://private.example/login")
        check("non-http landing is refused fail-closed",
              _private_landing_url(
                  _FakePage("about:blank"), None,
                  "https://public.example/article") == "about:blank")

        class _FakeWsRoute:
            def __init__(self, url):
                self.url = url
                self.connected = False
                self.closed = False

            def connect_to_server(self):
                self.connected = True

            def close(self):
                self.closed = True

        class _FakeWsContext:
            def __init__(self):
                self.pattern = None
                self.handler = None

            def route_web_socket(self, pattern, handler):
                self.pattern = pattern
                self.handler = handler

        ws_context = _FakeWsContext()
        ws_blocked: list[str] = []
        _install_ws_guard(ws_context, ws_blocked=ws_blocked)
        check("websocket guard installs a catch-all route",
              ws_context.pattern == "**/*"
              and ws_context.handler is not None)
        if ws_context.handler is not None:
            public_ws = _FakeWsRoute("wss://public.example/socket")
            ws_context.handler(public_ws)
            private_ws = _FakeWsRoute("ws://private.example:8080/")
            ws_context.handler(private_ws)
            malformed_ws = _FakeWsRoute("ws://[::1")
            ws_context.handler(malformed_ws)
            check("public websocket is proxied to the server",
                  public_ws.connected and not public_ws.closed)
            check("private and malformed websockets are closed",
                  private_ws.closed and not private_ws.connected
                  and malformed_ws.closed and not malformed_ws.connected
                  and ws_blocked == ["ws://private.example:8080/",
                                     "ws://[::1"])
        _install_ws_guard(object(), ws_blocked=ws_blocked)
        check("websocket guard tolerates no route_web_socket", True)
    finally:
        _set_resolve_override(None)

    src_query_dir = os.path.join(offline_dir, "origin-assets")
    src_query_out = os.path.join(offline_dir, "origin-render")
    os.makedirs(src_query_dir, exist_ok=True)
    try:
        from PIL import Image as _OriginImage
        _OriginImage.new("RGB", (80, 80), (10, 120, 200)).save(
            os.path.join(src_query_dir, "img-001.png"))
        origin_png_ok = True
    except Exception:  # noqa: BLE001 - pillow is a hard dep here
        origin_png_ok = False
    check("origin-query fixture image written", origin_png_ok)
    if origin_png_ok:
        origin_markup = (
            '<img data-bob-origin="https://cdn.example/p?src='
            'https%3A%2F%2Fother&amp;x=1" src="assets/img-001.png" '
            'alt="figure">')
        normalized, normalized_images = _render.normalize_images(
            origin_markup, src_query_dir, src_query_out, [])
        check("data-bob-origin query containing src= survives render",
              normalized_images["kept"] == 1
              and normalized_images["failed"] == 0
              and 'src="assets/img-001.jpg"' in normalized
              and 'data-bob-origin="https://cdn.example/p?src='
              'https%3A%2F%2Fother&amp;x=1"' in normalized)
        prefixed_dir = os.path.join(offline_dir, "origin-prefixed")
        os.makedirs(prefixed_dir, exist_ok=True)
        prefixed = _render.prefix_part_assets(
            normalized, src_query_out, "p1-", prefixed_dir)
        check("prefixed part keeps the origin and rewrites src",
              'src="assets/p1-img-001.jpg"' in prefixed
              and 'data-bob-origin="https://cdn.example/p?src='
              'https%3A%2F%2Fother&amp;x=1"' in prefixed
              and os.path.isfile(
                  os.path.join(prefixed_dir, "p1-img-001.jpg")))

    alt_src_markup, alt_src_images = _localize_images(
        _ImageApi(),
        '<img alt="see src=evil" '
        'src="data:image/png;base64,bm90LWltYWdl" title="t">',
        localized_dir, "https://example.com/article",
        time.monotonic() + 30, [])
    check("alt text containing src= does not shadow the src attribute",
          alt_src_images["kept"] == 1 and "<img" in alt_src_markup)

    backslash_markup, backslash_images = _localize_images(
        _ImageApi(),
        '<img src="https://example.com/i.png?q=\\1" alt="x">',
        localized_dir, "https://example.com/article",
        time.monotonic() + 30, [])
    check("backslash in image URL completes localization",
          backslash_images["kept"] == 1
          and 'data-bob-origin="https://example.com/i.png?q=\\1"'
          in backslash_markup)

    svg_pipeline_src = '<p>keep</p><svg data-bob-svg="1"><circle r="3"/></svg>'
    sanitized_svg = sanitize_html(svg_pipeline_src)
    svg_dir = os.path.join(offline_dir, "svg-pipeline")
    os.makedirs(svg_dir, exist_ok=True)
    pipeline_markup, pipeline_images = _localize_images(
        _NoFetchApi(), sanitized_svg, svg_dir,
        "https://example.com/article", time.monotonic() + 30, [])
    saved_svg = os.path.join(svg_dir, "svg-001.svg")
    saved_svg_text = ""
    if os.path.isfile(saved_svg):
        with open(saved_svg, encoding="utf-8") as handle:
            saved_svg_text = handle.read()
    check("sanitize-then-localize externalizes inline svg",
          pipeline_images["kept"] == 1
          and 'src="assets/svg-001.svg"' in pipeline_markup
          and "<svg" not in pipeline_markup
          and "data-bob-svg" not in pipeline_markup
          and "data-bob-svg" not in saved_svg_text
          and "<circle" in saved_svg_text)

    source_view = _render.assemble_source({
        "title": "Source title",
        "author": "Ada Example",
        "published": "2026-04-27",
        "captured": "2026-10-01",
        "description": "A source dek.",
        "source_url": "https://example.com/path/article",
        "word_count": 22,
        "html": ('<h1>Duplicate title</h1><p>Body.</p>'
                 '<pre><code class="language-python">print(1)</code></pre>'
                 '<pre><code class="language-mermaid">graph TD</code></pre>'
                 '<p><a href="../next">Next</a></p>'
                 '<img src="assets/a.jpg" data-bob-origin="https://example.com/a.png" '
                 'alt="figure" title="caption" width="200">'
                 '<img src="assets/b.jpg" alt="local">'),
    })
    check("source view has semantic masthead and body headings",
          "<h1>Source title</h1>" in source_view
          and "<h2>Duplicate title</h2>" in source_view
          and 'class="language-python"' in source_view
          and 'class="language-mermaid"' in source_view
          and "<p>A source dek.</p>" in source_view
          and "Ada Example · April 27, 2026" in source_view
          and "https://example.com/path/article" in source_view)
    redirected_article = {
        "title": "Moved title",
        "captured": "2026-10-01",
        "source_url": "https://example.com/post/moved",
        "base_url": "https://www.example.com/landed/post?nd=1&dlsi=abc",
        "word_count": 3,
        "html": '<p>Read <a href="next">the next part</a>.</p>',
    }
    redirected_source = _render.assemble_source(redirected_article)
    redirected_page = _render.assemble(redirected_article)
    check("source view prints the recorded URL, not the landed URL",
          '<a href="https://example.com/post/moved">'
          "https://example.com/post/moved</a>" in redirected_source
          and "dlsi" not in redirected_source)
    check("source view resolves relative links against the landed URL",
          'href="https://www.example.com/landed/next"' in redirected_source)
    check("printed masthead prints the recorded URL, not the landed URL",
          '<a href="https://example.com/post/moved">'
          "https://example.com/post/moved</a>" in redirected_page
          and "dlsi" not in redirected_page)
    check("link base falls back to source_url for older article.json",
          _render.link_base_url({"source_url": "https://example.com/a"})
          == "https://example.com/a"
          and _render.link_base_url(redirected_article)
          == "https://www.example.com/landed/post?nd=1&dlsi=abc"
          and _render.link_base_url({}) == "")
    redirected_part, _part_images = _render.prepare_part(
        redirected_article, os.path.join(offline_dir, "no-assets"), 1,
        os.path.join(offline_dir, "part-assets"),
        os.path.join(offline_dir, "part-render-assets"), [])
    redirected_collection = _render.assemble_collection(
        [redirected_part], {"title": "Packet", "captured": "2026-10-01"})
    redirected_collection_source = _render.assemble_collection_source(
        [redirected_article], {"title": "Packet", "captured": "2026-10-01"})
    check("collection parts print the recorded URL and resolve links "
          "against the landed URL",
          'href="https://www.example.com/landed/next"'
          in redirected_collection
          and 'href="https://www.example.com/landed/next"'
          in redirected_collection_source
          and '<a href="https://example.com/post/moved">'
          in redirected_collection
          and '<a href="https://example.com/post/moved">'
          in redirected_collection_source
          and "dlsi" not in redirected_collection
          and "dlsi" not in redirected_collection_source)
    check("source view resolves links and restores clean image origin",
          'href="https://example.com/next"' in source_view
          and '<img src="https://example.com/a.png" alt="figure" '
          'title="caption">' in source_view
          and "assets/" not in source_view
          and "data-bob-origin" not in source_view
          and "width=\"200\"" not in source_view)

    check("reading minutes ceil",
          _render.reading_minutes(230) == 1
          and _render.reading_minutes(231) == 2
          and _render.reading_minutes(0) == 1)
    namespaced = _render.namespace_ids(
        '<h2 id="introduction">I</h2><p><a href="#fn1">n</a>'
        '<a xlink:href="#introduction">t</a></p>'
        '<svg><radialGradient id="fn1"/>'
        '<circle fill="url(#fn1)"/></svg>',
        "p1-")
    check("namespace prefixes ids",
          'id="p1-introduction"' in namespaced
          and 'id="p1-fn1"' in namespaced
          and 'id="introduction"' not in namespaced)
    check("namespace prefixes fragments",
          'href="#p1-fn1"' in namespaced
          and 'xlink:href="#p1-introduction"' in namespaced
          and 'url(#p1-fn1)' in namespaced)
    protected_text = 'id="x" href="/y" url(#z)'
    markup_with_attribute_like_text = (
        f"<pre><code>{protected_text} &lt;div id=\"root\"&gt;"
        f"</code></pre><p>{protected_text}</p>"
        '<a id="x" href="/y" '
        'style="clip-path:url(#z); content: \'a > b\'">link</a>'
        '<!-- <a href="/comment"> -->'
    )
    rewritten_text = _render.resolve_relative_hrefs(
        _render.namespace_ids(markup_with_attribute_like_text, "p1-"),
        "https://example.com/base")
    check("attribute rewrites preserve code and prose byte-for-byte",
          rewritten_text.count(protected_text) == 2
          and '&lt;div id="root"&gt;' in rewritten_text)
    check("attribute rewrites handle quoted greater-than and comments",
          '<a id="p1-x" href="https://example.com/y" '
          'style="clip-path:url(#p1-z); content: \'a > b\'">' in rewritten_text
          and '<!-- <a href="/comment"> -->' in rewritten_text)
    resolved = _render.resolve_relative_hrefs(
        '<a href="/other">o</a><a href="#fn1">n</a>'
        '<a href="https://keep.example/x">k</a>',
        "https://example.com/one")
    check("relative hrefs resolve against the part URL",
          'href="https://example.com/other"' in resolved
          and 'href="#fn1"' in resolved
          and 'href="https://keep.example/x"' in resolved)
    check("qpdf outline rejects an extra top-level entry",
          _qpdf_top_level_count({"outlines": [{}, {}, {}]}) != 2)
    check("mutool outline counts only zero-tab-depth rows",
          _mutool_top_level_count(
              '- "One"\n\t+ "Child"\n| "Two"\n') == 2
          and _mutool_top_level_count(
              '- "One"\n\t+ "Child"\n| "Two"\n- "Extra"\n') != 2)
    check("mutool outline counts real printed nesting",
          _mutool_top_level_count(
              '-\t"One"\n|\t\t"Child"\n-\t"Two"\n') == 2
          and _mutool_top_level_count(
              '-\t"One"\n|\t\t"Child"\n-\t"Two"\n'
              '+\t"Extra"\n') != 2)
    check("blank-page check ignores only the footer",
          not _page_has_content("5 / 5\nTokio Internals", 5, 5,
                                "Tokio Internals")
          and _page_has_content("Real page text\n5 / 5", 5, 5,
                                "Tokio Internals"))

    collection_root = _offline_tf.mkdtemp(prefix="bob-clip-collection-")
    collection_parts = []
    try:
        from PIL import Image as _CollImage
    except Exception as exc:  # noqa: BLE001 - pillow is a hard dep here
        check(f"collection fixture images written ({exc})", False)
        _CollImage = None
    for index, slug in enumerate(("one", "two"), 1):
        part_dir = os.path.join(collection_root, f"part-{index}")
        assets = os.path.join(part_dir, "assets")
        os.makedirs(assets, exist_ok=True)
        if _CollImage is not None:
            _CollImage.new("RGB", (80, 80), (20 * index, 80, 160)).save(
                os.path.join(assets, "img-001.png"))
        code_html = (
            f'<pre><code class="language-rust">fn part_{index}() {{}}\n'
            f'</code></pre>' if index == 1 else
            '<pre><code class="language-mermaid">graph TD\n'
            '  A --> B\n</code></pre>'
        )
        html_body = (
            f'<h2 id="introduction">Introduction {index}</h2>'
            f'<p>See the <a href="#fn1">note</a> and the '
            f'<a href="#introduction">start</a> of part {index}. '
            f'<a href="/other-{index}">relative</a>.</p>'
            f'{code_html}'
            f'<p><img src="assets/img-001.png" '
            f'data-bob-origin="https://example.com/img-{index}.png" '
            f'alt="fig-{index}" title="figure {index}"></p>'
            f'<p id="fn1">Footnote {index}.</p>'
        )
        article = {
            "title": f"Tokio Internals, Part {index}: The Piece",
            "author": "Jane Doe",
            "published": "2026-01-08" if index == 1 else "2026-02-09",
            "captured": "2026-10-15",
            "site": "example.com",
            "description": f"A distinct dek for part {index}.",
            "html": html_body,
            "source_url": f"https://example.com/{slug}",
            "word_count": 400 if index == 1 else 200,
        }
        article_json = os.path.join(part_dir, "article.json")
        with open(article_json, "w", encoding="utf-8") as handle:
            json.dump(article, handle)
        collection_parts.append(article_json)
    compose_dir = os.path.join(collection_root, "compose")
    os.makedirs(compose_dir, exist_ok=True)
    collection_html, collection_images, _coll_warn = (
        _render.build_collection_html(
            collection_parts,
            {"title": "Tokio Internals", "author": "Jane Doe",
             "published": "2026-01-08", "captured": "2026-10-15"},
            compose_dir,
        )
    )
    opening, _sep, rest = collection_html.partition('<section class="part"')
    check("collection prefixes colliding ids",
          'id="p1-introduction"' in collection_html
          and 'id="p2-introduction"' in collection_html
          and 'id="p1-fn1"' in collection_html
          and 'id="p2-fn1"' in collection_html)
    check("collection prefixes colliding fragments",
          'href="#p1-fn1"' in collection_html
          and 'href="#p2-introduction"' in collection_html)
    check("collection contents links resolve to part sections",
          'href="#part-1"' in collection_html
          and 'href="#part-2"' in collection_html
          and 'id="part-1"' in collection_html
          and 'id="part-2"' in collection_html)
    check("collection opening has no headings",
          not re.search(r"<h[1-6]\b", opening, flags=re.IGNORECASE))
    check("collection has one h1 per part",
          len(re.findall(r"<h1\b", rest, flags=re.IGNORECASE)) == 2
          and collection_html.count('<section class="part"') == 2)
    check("collection asset names are unique",
          'src="assets/p1-img-001.jpg"' in collection_html
          and 'src="assets/p2-img-001.jpg"' in collection_html
          and collection_images.get("kept") == 2)
    check("collection resolves relative links per part",
          'href="https://example.com/other-1"' in collection_html
          and 'href="https://example.com/other-2"' in collection_html)
    with open(os.path.join(compose_dir, "render", "source.html"),
              encoding="utf-8") as handle:
        collection_source = handle.read()
    check("collection source uses title and omits contents list",
          collection_source.count("<h1>Tokio Internals</h1>") == 1
          and "<h2>Tokio Internals, Part 1: The Piece</h2>"
          in collection_source
          and "<ol" not in collection_source
          and "Contents" not in collection_source)
    check("collection source shifts body headings and restores image origins",
          '<h3 id="p1-introduction">Introduction 1</h3>'
          in collection_source
          and '<img src="https://example.com/img-1.png" '
          'alt="fig-1" title="figure 1">' in collection_source
          and "assets/" not in collection_source
          and "data-bob-origin" not in collection_source)
    check("collection source retains code languages and Mermaid blocks",
          'class="language-rust"' in collection_source
          and 'class="language-mermaid"' in collection_source)
    check("collection css has part page break",
          "break-before: page" in css)
    invalid_request_ok, browser_kind_ok = _compose_error_kind_checks(
        collection_root, collection_parts[0])
    check("malformed compose article.json is invalid_request",
          invalid_request_ok)
    check("compose browser launch failure has browser kind",
          browser_kind_ok)

    # -- Browser-backed fixture checks (offline via routing) -----------------
    try:
        browser = discover_browser()
    except Exception as exc:  # noqa: BLE001 - discovery must not fail tests
        log(f"browser discovery raised: {exc}")
        browser = None
    if browser is None:
        print("skipped: no browser")
        print("self-test: skipped browser checks (no browser)")
    else:
        import tempfile

        for diagram_failure in _diagram_browser_test_failures(browser):
            check(diagram_failure, False)
        for episode_failure in _episode_browser_failures(fixtures_dir):
            check(episode_failure, False)
        for youtube_failure in _youtube_browser_failures(fixtures_dir):
            check(youtube_failure, False)

        hook = _fixture_hook_factory(fixtures_dir)

        def _capture(name: str, **kw) -> tuple[dict, dict, str]:
            url = kw.pop("url", f"https://{FIXTURE_HOST}/{name}")
            workdir = tempfile.mkdtemp(prefix="bob-clip-test-")
            req = {"protocol": 1, "op": "capture",
                   "url": url,
                   "html_path": None, "workdir": workdir,
                   "out_pdf": os.path.join(workdir, "render.pdf"),
                   "dry_run": False, "captured": "2026-10-01",
                   "overrides": {"title": None, "author": None,
                                 "published": None}}
            req.update(kw)
            response, debug = run_capture(req, route_hook=hook)
            return response, debug, workdir

        # Full article pipeline, including the reader render.
        response, debug, workdir = _capture("article_basic.html")
        check("article ok", response.get("ok") is True)
        check("article kind", response.get("kind") == "article")
        check("single capture omits article_json by default",
              "article_json" not in response)
        check("article title", response.get("title")
              == "An open-source spec for orchestration: Symphony")
        check("article author", response.get("author")
              == "Alex Kotliarskyi, Victor Zhu, and Zach Brock")
        check("article published", response.get("published") == "2026-04-27")
        check("article published source",
              response.get("metadata_sources", {}).get("published")
              == "visible-date")
        check("script data-island dates ignored",
              "2020-01-01" not in (debug.get("facts", {})
                                   .get("visibleDates", [])))
        check("article author source",
              response.get("metadata_sources", {}).get("author") == "byline")
        check("article headless mode",
              response.get("capture", {}).get("mode") == "headless")
        check("article words kept",
              response.get("word_count", 0) >= 300)
        check("article fidelity",
              response.get("fidelity", {}).get("status") in ("ok", "warn"))
        source_html_path = response.get("source_html")
        code_anchors_path = response.get("code_anchors")
        check("capture reports absolute source and anchor paths",
              isinstance(source_html_path, str)
              and os.path.isabs(source_html_path)
              and os.path.isfile(source_html_path)
              and isinstance(code_anchors_path, str)
              and os.path.isabs(code_anchors_path)
              and os.path.isfile(code_anchors_path))
        code_anchor_payload: dict = {}
        try:
            with open(code_anchors_path, encoding="utf-8") as handle:
                code_anchor_payload = json.load(handle)
            if not isinstance(code_anchor_payload, dict):
                code_anchor_payload = {}
            anchor_blocks = code_anchor_payload.get("blocks", [])
        except (OSError, ValueError, TypeError):
            code_anchor_payload = {}
            anchor_blocks = []
        check("render-time code anchors equal printed DOM text",
              code_anchor_payload.get("version") == 1
              and anchor_blocks == debug.get("dom_code_blocks")
              and [block.get("text") for block in anchor_blocks] == [
                  'symphony run --fleet small --task "migrate the parser"\n'
                  '    symphony status --watch  \n'
                  'symphony land --task parser-migration',
                  "graph TD\n  A --> B",
              ])
        try:
            with open(source_html_path, encoding="utf-8") as handle:
                rendered_source = handle.read()
        except (OSError, TypeError):
            rendered_source = ""
        check("source view keeps code language classes",
              'class="language-shell"' in rendered_source)
        check("source view keeps Mermaid language class",
              'language-mermaid' in rendered_source)
        check("source view drops data URI images",
              "inline image" not in rendered_source
              and "data:image/" not in rendered_source)
        tables_response, _tables_debug, tables_workdir = _capture("tables.html")
        tables_report = tables_response.get("tables") or {}
        check("tables fixture is an article",
              tables_response.get("ok") is True
              and tables_response.get("kind") == "article")
        check("web table report counts records, grids, and kept grids",
              tables_report.get("version") == 1
              and tables_report.get("tables") == 3
              and tables_report.get("records") == 1
              and tables_report.get("grids") == 2
              and len(tables_report.get("kept_grid", [])) == 1
              and tables_report["kept_grid"][0].get("reason")
              == "row or column spans")
        tables_source_path = tables_response.get("source_html")
        try:
            with open(tables_source_path, encoding="utf-8") as handle:
                tables_source = handle.read()
        except (OSError, TypeError):
            tables_source = ""
        check("tables source view preserves all three authored tables",
              len(re.findall(r"<table\b", tables_source,
                             flags=re.IGNORECASE)) == 3)
        check("printed PDF has named code destinations",
              _pdf_has_named_destinations(
                  os.path.join(workdir, "render.pdf"),
                  ["bob-code-1", "bob-code-1-end", "bob-code-2",
                   "bob-code-2-end"]))
        snapshot_html = debug.get("snapshot_html", "")
        check("picture resolves to the light variant",
              "Desktop-Light" in snapshot_html
              and "Desktop-Dark" not in snapshot_html)
        sanitized_out = debug.get("sanitized_html", "")
        check("soft hyphens stripped", "\u00ad" not in sanitized_out)
        check("sanitizer keeps language and Mermaid classes",
              'class="language-shell"' in sanitized_out
              and 'class="language-mermaid"' in sanitize_html(
                  '<pre><code class="language-mermaid">graph TD</code>'
                  '</pre>'))
        check("Defuddle capture keeps Mermaid language class",
              'language-mermaid' in sanitized_out
              and "graph TD" in sanitized_out)
        check("sanitizer removes data URI image sources",
              "data:image/" not in sanitized_out)
        check("word joiners stripped", "\u2060" not in sanitized_out)
        check("zero-width spaces stripped", "\u200b" not in sanitized_out)
        check("extraction dropped nav junk",
              "Cookie preferences" not in sanitized_out)

        gist_id = "442a6bf555914893e9891c11519de94f"
        gist_fixture = os.path.join(fixtures_dir, "gist_karpathy.html")
        gist_url = f"https://gist.github.com/karpathy/{gist_id}"
        gist_response, _gist_debug, _gist_workdir = _capture(
            "gist_karpathy.html", url=gist_url, html_path=gist_fixture)
        check("gist owner replaces numeric author",
              gist_response.get("author") == "karpathy")
        check("gist owner provenance",
              gist_response.get("metadata_sources", {}).get("author")
              == "gist-owner")
        check("gist Markdown H1 replaces owner filename title",
              gist_response.get("title") == "LLM Wiki")
        check("gist heading provenance",
              gist_response.get("metadata_sources", {}).get("title")
              == "gist-heading")

        gist_multi_url = "https://gist.github.com/sample/abc123"
        gist_multi_fixture = os.path.join(
            fixtures_dir, "gist_multiple_no_h1.html")
        gist_multi, _gist_multi_debug, _gist_multi_workdir = _capture(
            "gist_multiple_no_h1.html", url=gist_multi_url,
            html_path=gist_multi_fixture)
        check("multi-file gist without H1 uses first filename",
              gist_multi.get("title") == "research notes"
              and gist_multi.get("metadata_sources", {}).get("title")
              == "gist-filename")

        gist_override, _gist_override_debug, _gist_override_workdir = (
            _capture(
                "gist_karpathy.html", url=gist_url, html_path=gist_fixture,
                overrides={"title": "Chosen title", "author": "Chosen author",
                           "published": None},
            )
        )
        check("gist explicit metadata overrides",
              gist_override.get("title") == "Chosen title"
              and gist_override.get("author") == "Chosen author"
              and gist_override.get("metadata_sources", {}).get("title")
              == "override"
              and gist_override.get("metadata_sources", {}).get("author")
              == "override")

        pdf_bytes = response.get("pdf_bytes") or 0
        check("reader pdf written", pdf_bytes > 1000)
        reader_pdf = os.path.join(workdir, "render.pdf")
        with open(reader_pdf, "rb") as handle:
            pdf_head = handle.read()
        check("reader pdf header", pdf_head.startswith(b"%PDF-"))
        check("reader pdf bytes have no Type 3 fonts",
              b"/Type3" not in pdf_head)
        if shutil.which("pdffonts"):
            try:
                proc = subprocess.run(
                    ["pdffonts", reader_pdf], capture_output=True,
                    text=True, timeout=10,
                )
                check("reader pdffonts succeeds", proc.returncode == 0)
                check("reader pdf has no Type 3 body fonts",
                      proc.returncode == 0 and "Type 3" not in proc.stdout)
            except (OSError, subprocess.SubprocessError):
                check("reader pdffonts succeeds", False)
                check("reader pdf has no Type 3 body fonts", False)

        skip_workdir = tempfile.mkdtemp(prefix="bob-clip-norender-")
        skip_req = {"protocol": 1, "op": "capture",
                    "url": f"https://{FIXTURE_HOST}/article_basic.html",
                    "html_path": None, "workdir": skip_workdir,
                    "dry_run": False, "captured": "2026-10-01",
                    "render": False,
                    "overrides": {"title": None, "author": None,
                                  "published": None}}
        skip_resp, _skip_debug = run_capture(skip_req, route_hook=hook)
        check("render false skips pdf", skip_resp.get("pdf_bytes") is None)
        check("render false writes article.json",
              isinstance(skip_resp.get("article_json"), str)
              and os.path.isfile(skip_resp["article_json"]))
        check("render false omits out_pdf",
              not os.path.isfile(os.path.join(skip_workdir, "render.pdf")))

        landed_path = "/landed/article_basic.html?nd=1&dlsi=tracking"
        landed_url = f"https://{FIXTURE_HOST}{landed_path}"
        moved_url = f"https://{FIXTURE_HOST}/moved_article.html"
        landing_hook = _fixture_hook_factory(
            fixtures_dir,
            landings={"moved_article.html": ("article_basic.html",
                                             landed_path)})
        moved_workdir = tempfile.mkdtemp(prefix="bob-clip-moved-")
        moved_resp, _moved_debug = run_capture(
            {"protocol": 1, "op": "capture", "url": moved_url,
             "html_path": None, "workdir": moved_workdir,
             "out_pdf": os.path.join(moved_workdir, "render.pdf"),
             "dry_run": False, "captured": "2026-10-01",
             "overrides": {"title": None, "author": None,
                           "published": None}},
            route_hook=landing_hook)
        moved_article: dict = {}
        moved_texts: list[str] = []
        try:
            with open(os.path.join(moved_workdir, "article.json"),
                      encoding="utf-8") as handle:
                moved_article = json.load(handle)
            for path in (os.path.join(moved_workdir, "render",
                                      "article.html"),
                         moved_resp.get("source_html") or ""):
                with open(path, encoding="utf-8") as handle:
                    moved_texts.append(handle.read())
        except (OSError, ValueError, TypeError):
            pass
        check("redirected capture keeps the landed final_url",
              moved_resp.get("ok") is True
              and moved_resp.get("final_url") == landed_url)
        check("redirected article.json records the request URL",
              moved_article.get("source_url") == moved_url
              and moved_article.get("base_url") == landed_url)
        check("redirected masthead and source view print the request URL",
              len(moved_texts) == 2
              and all(f'<a href="{moved_url}">{moved_url}</a>' in text
                      and "dlsi" not in text
                      for text in moved_texts))
        check("redirected relative links resolve against the landed page",
              len(moved_texts) == 2
              and f'href="https://{FIXTURE_HOST}/landed/next-part"'
              in moved_texts[1])

        compose_print_dir = os.path.join(collection_root, "print")
        os.makedirs(compose_print_dir, exist_ok=True)
        compose_pdf = os.path.join(compose_print_dir, "collection.pdf")
        try:
            compose_resp = op_compose({
                "protocol": 1,
                "op": "compose",
                "parts": [{"article_json": path}
                          for path in collection_parts],
                "collection": {
                    "title": "Tokio Internals",
                    "author": "Jane Doe",
                    "published": "2026-01-08",
                    "captured": "2026-10-15",
                },
                "workdir": compose_print_dir,
                "out_pdf": compose_pdf,
            })
            check("compose op ok", compose_resp.get("ok") is True)
            check("compose pdf written",
                  (compose_resp.get("pdf_bytes") or 0) > 1000
                  and os.path.isfile(compose_pdf))
            compose_source_path = compose_resp.get("source_html")
            compose_anchors_path = compose_resp.get("code_anchors")
            check("compose reports absolute source and anchor paths",
                  isinstance(compose_source_path, str)
                  and os.path.isabs(compose_source_path)
                  and os.path.isfile(compose_source_path)
                  and isinstance(compose_anchors_path, str)
                  and os.path.isabs(compose_anchors_path)
                  and os.path.isfile(compose_anchors_path))
            try:
                with open(compose_anchors_path, encoding="utf-8") as handle:
                    compose_anchor_payload = json.load(handle)
                compose_blocks = compose_anchor_payload.get("blocks", [])
            except (OSError, ValueError, TypeError):
                compose_blocks = []
            check("compose anchors cover each printed part code block",
                  len(compose_blocks) == 2
                  and [block.get("k") for block in compose_blocks] == [1, 2]
                  and [block.get("text") for block in compose_blocks] == [
                      "fn part_1() {}\n", "graph TD\n  A --> B\n"])
            check("compose PDF has named code destinations",
                  _pdf_has_named_destinations(
                      compose_pdf,
                      ["bob-code-1", "bob-code-1-end", "bob-code-2",
                       "bob-code-2-end"]))
            outline_ok, blank_ok, counters_ok, compose_note = (
                _inspect_collection_pdf(compose_pdf, "Tokio Internals"))
            check(f"compose outline two top-level ({compose_note})",
                  outline_ok)
            check(f"compose has no blank pages ({compose_note})",
                  blank_ok)
            check(f"compose page counters continuous ({compose_note})",
                  counters_ok)
        except AdapterFail as exc:
            log(f"compose print failed: {exc.kind}: {exc.message}")
            check("compose op ok", False)
            check("compose pdf written", False)
            check("compose outline two top-level", False)
            check("compose has no blank pages", False)
            check("compose page counters continuous", False)

        # Reader typography: the title lands on page 1, and the text
        # layer carries no soft hyphens, joiners, ligatures, or
        # auto-hyphenation.
        if shutil.which("mutool") is None:
            print("self-test: skipped reader text checks (no mutool)")
        else:
            import tempfile as _txt_tf

            txt_dir = _txt_tf.mkdtemp(prefix="bob-clip-txt-test-")
            page1_txt = os.path.join(txt_dir, "page1.txt")
            full_txt = os.path.join(txt_dir, "full.txt")
            try:
                subprocess.run(
                    ["mutool", "draw", "-F", "txt", "-o", page1_txt,
                     reader_pdf, "1"],
                    check=True, capture_output=True, timeout=120)
                subprocess.run(
                    ["mutool", "draw", "-F", "txt", "-o", full_txt,
                     reader_pdf],
                    check=True, capture_output=True, timeout=120)
                with open(page1_txt, encoding="utf-8",
                          errors="replace") as handle:
                    page1 = handle.read()
                with open(full_txt, encoding="utf-8",
                          errors="replace") as handle:
                    full = handle.read()
                mutool_ok = True
            except (subprocess.SubprocessError, OSError) as exc:
                log(f"mutool text extraction failed: {exc}")
                mutool_ok = False
            check("mutool extraction ran", mutool_ok)
            if mutool_ok:
                page1_flat = re.sub(r"\s+", " ", page1)
                check("reader title on page 1",
                      "orchestration: Symphony" in page1_flat)
                check("reader text has no soft hyphens", "\u00ad" not in full)
                check("reader text has no word joiners", "\u2060" not in full)
                check("reader text has no zero-width spaces",
                      "\u200b" not in full)
                check("reader text has no ligatures",
                      not re.search("[\ufb00-\ufb06]", full))
                source_words = {
                    word.lower()
                    for word in strip_tags(
                        debug.get("sanitized_html", "")).split()
                }
                hyphenated = False
                for line in full.splitlines():
                    stripped = line.rstrip()
                    if not stripped.endswith("-"):
                        continue
                    prefix = stripped[:-1].rsplit(None, 1)
                    if not prefix:
                        continue
                    head_word = prefix[-1].lower()
                    idx = full.find(stripped)
                    tail = full[idx + len(stripped):].lstrip().split(None, 1)
                    tail_word = tail[0].lower() if tail else ""
                    joined = (head_word + tail_word).strip("-")
                    kept = head_word + "-" + tail_word
                    if joined not in source_words and kept not in source_words:
                        hyphenated = True
                        break
                check("reader text has no auto-hyphenation",
                      hyphenated is False)
                tables_pdf = os.path.join(tables_workdir, "render.pdf")
                tables_text_path = os.path.join(txt_dir, "tables.txt")
                try:
                    subprocess.run(
                        ["mutool", "draw", "-F", "txt", "-o",
                         tables_text_path, tables_pdf],
                        check=True, capture_output=True, timeout=120)
                    with open(tables_text_path, encoding="utf-8",
                              errors="replace") as handle:
                        tables_text = re.sub(r"\s+", " ", handle.read())
                    text_checks = [
                        "Harbor crew marks the western beacon before morning fog crosses the inlet",
                        "Engineers replace the signal lens after storms scatter salt across its polished brass housing",
                        "Pilots compare the seasonal current against the harbor depth before choosing a safe route",
                        "Crews record every sounding in a field notebook beside the pier at the north entrance",
                        "Surveyors compare the submerged marker against the old chart before the ferry enters the eastern channel",
                        "Inspectors photograph the bronze plate after the afternoon inspection concludes beside the lighthouse steps",
                    ]
                    check("web record labels print",
                          "Summary:" in tables_text and "Notes:" in tables_text)
                    check("web table body cell text prints exactly once",
                          all(tables_text.count(text) == 1
                              for text in text_checks))
                    check("web record caption prints",
                          tables_text.count("Unique caption for prose data") == 1)
                except (subprocess.SubprocessError, OSError) as exc:
                    log(f"mutool table extraction failed: {exc}")
                    check("web table text extraction ran", False)

        # Challenge and login fixtures fail closed with headed disabled.
        import tempfile as _tf

        def _capture_fails(name: str, kind: str) -> bool:
            workdir = _tf.mkdtemp(prefix="bob-clip-test-")
            req = {"protocol": 1, "op": "capture",
                   "url": f"https://{FIXTURE_HOST}/{name}",
                   "html_path": None, "workdir": workdir,
                   "out_pdf": os.path.join(workdir, "render.pdf"),
                   "dry_run": False, "captured": "2026-10-01",
                   "overrides": {"title": None, "author": None,
                                 "published": None}}
            try:
                run_capture(req, allow_headed=False, route_hook=hook)
            except AdapterFail as exc:
                return exc.kind == kind
            return False

        check("challenge blocked headless",
              _capture_fails("challenge_cloudflare.html", "blocked"))
        check("login wall blocked", _capture_fails("login_wall.html", "blocked"))

        # A challenge page served as HTTP 403 must reach the challenge
        # fallback (blocked), not fail fast as a network error.
        hook_403 = _fixture_hook_factory(
            fixtures_dir, {"challenge_403.html": 403})
        workdir_403 = tempfile.mkdtemp(prefix="bob-clip-test-")
        req_403 = {"protocol": 1, "op": "capture",
                   "url": f"https://{FIXTURE_HOST}/challenge_403.html",
                   "html_path": None, "workdir": workdir_403,
                   "out_pdf": os.path.join(workdir_403, "render.pdf"),
                   "dry_run": False, "captured": "2026-10-01",
                   "overrides": {"title": None, "author": None,
                                 "published": None}}
        try:
            run_capture(req_403, allow_headed=False, route_hook=hook_403)
            check("challenge 403 reaches fallback", False)
        except AdapterFail as exc:
            check("challenge 403 reaches fallback", exc.kind == "blocked")

        # Hostile fixture: hostile markup never survives.
        hostile_resp, hostile_debug, _hostile_workdir = _capture("hostile.html")
        hostile_out = hostile_debug.get("sanitized_html", "")
        check("hostile scripts gone (browser)", "<script" not in hostile_out)
        check("hostile handlers gone (browser)", "onerror" not in hostile_out)
        check("hostile iframes gone (browser)", "<iframe" not in hostile_out)
        check("hostile js urls gone (browser)", "javascript:" not in hostile_out)
        _ = hostile_resp

        # Headed launch smoke check where Xvfb exists: the private DISPLAY
        # must reach the browser even though the driver started earlier.
        if headed_capability() == "xvfb":
            from playwright.sync_api import sync_playwright as _sync_pw

            with _sync_pw() as _pw:
                _headed = None
                _proc = None
                try:
                    _headed, _mode, _proc = _launch_headed(_pw, browser, [])
                    _page = _headed.new_page()
                    _page.goto("about:blank")
                    _page.close()
                    check("headed xvfb launch", _mode == "headed-xvfb")
                except Exception as exc:  # noqa: BLE001 - recorded below
                    log(f"headed smoke check failed: {exc}")
                    check("headed xvfb launch", False)
                finally:
                    if _headed is not None:
                        try:
                            _headed.close()
                        except Exception:  # noqa: BLE001 - best effort
                            pass
                    if _proc is not None:
                        _stop_xvfb(_proc)
        else:
            print("self-test: skipped headed check (no Xvfb)")

    if failures:
        for failure in failures:
            print(f"self-test failure: {failure}", file=sys.stderr)
        return 1
    print("ok")
    return 0


def main(argv: list[str]) -> int:
    """Read one request from stdin, write one response to stdout."""
    if "--self-test" in argv[1:]:
        return self_test()
    _maybe_start_parent_watchdog()
    try:
        raw = sys.stdin.read()
    except Exception as exc:  # noqa: BLE001 - stdin is best effort
        print(json.dumps(error_response(
            "capture", "internal", f"could not read stdin: {exc}")))
        return 0
    try:
        data = json.loads(raw)
    except ValueError as exc:
        print(json.dumps(error_response(
            "capture", "internal",
            f"adapter request was not valid JSON: {exc}")))
        return 0
    try:
        response = dispatch(validate_request(data))
        print(json.dumps(response))
        return 0
    except AdapterFail as fail:
        op = data.get("op") if isinstance(data, dict) else "capture"
        if not isinstance(op, str) or op not in OPS:
            op = "capture"
        print(json.dumps(error_response(op, fail.kind, fail.message,
                                        fail.hint)))
        return 0
    except Exception as exc:  # noqa: BLE001 - unexpected: traceback + ok:false
        sys.stderr.write(traceback.format_exc())
        sys.stderr.write("\n")
        op = data.get("op") if isinstance(data, dict) else "capture"
        if not isinstance(op, str) or op not in OPS:
            op = "capture"
        print(json.dumps(error_response(op, "internal", f"{type(exc).__name__}: {exc}")))
        return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
