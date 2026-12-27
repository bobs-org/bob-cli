#!/usr/bin/env python3
"""Pinned Google Keep adapter for `bob gkeep` (adapter protocol v1).

The Rust side writes one compact JSON request to this script's stdin and
closes it. This script writes exactly one JSON response to stdout and logs
to stderr. Every request carries ``"protocol": 1``.

Ops:

- ``ping``: no auth, no network. Reports the interpreter and pinned
  dependency versions.
- ``snapshot``: list Home notes (plus Archive when ``include_archived``),
  authenticated with ``email`` / ``master_token`` / ``device_id``.
- ``media``: download note pictures into a directory Rust owns, one result
  per attachment; one failure never fails the batch.
- ``archive``: archive notes whose current content still matches the
  ``expect`` object Rust sent back, in one guarded transaction.
- ``retitle``: change the title of notes whose title is still
  ``expect_title``, in one guarded transaction. It never touches a shared
  note, or one in the trash.
- ``exchange``: trade a Google sign-in cookie for a Keep master token.

An op that signs in to Keep may carry ``budget_secs``: how long it may wait
for another run's download, or for Google's rate limit to pass.

Run ``python3 -m py_compile`` plus ``--self-test`` via ``just check-adapter``.
"""

# /// script
# requires-python = ">=3.10"
# dependencies = ["gkeepapi==0.17.1", "gpsoauth==2.0.0"]
# [tool.uv]
# exclude-newer = "2026-09-01T00:00:00Z"
# ///

from __future__ import annotations

import contextlib
import datetime
import hashlib
import io
import json
import os
import sys
import tempfile
import threading
import time
import traceback
import urllib.parse

PROTOCOL_VERSION = 1

STATE_DIR_MODE = 0o700
STATE_FILE_MODE = 0o600

#: The answers from Google's sign-in service that gpsoauth and gkeepapi know
#: to mean "not with these credentials". Asking again cannot help, so they are
#: ``auth``. Any other answer is ``signin``: it may pass by itself.
_REFUSED_SIGN_INS = frozenset({"BadAuthentication", "NeedsBrowser"})
_PROTOCOL_ERROR_NAMES = frozenset(
    {
        "APIException",
        "SyncException",
        "ResyncRequiredException",
        "UpgradeRecommendedException",
        "LabelException",
        "MergeException",
        "InvalidException",
        "ParseException",
        "KeepException",
    }
)
_NETWORK_ERROR_NAMES = frozenset(
    {
        "ConnectionError",
        "ConnectTimeout",
        "ReadTimeout",
        "Timeout",
        "HTTPError",
        "SSLError",
        "ProxyError",
        "TooManyRedirects",
        "RequestException",
    }
)


class AdapterFail(Exception):
    """A controlled adapter failure: print an ``ok:false`` response."""

    def __init__(self, kind: str, message: str) -> None:
        super().__init__(message)
        self.kind = kind
        self.message = message


def fail_response(kind: str, message: str) -> dict:
    """Shape an ``ok:false`` protocol response."""
    return {"ok": False, "error": {"kind": kind, "message": message}}


def scrub(message: str, secrets: list[str]) -> str:
    """Remove secret values from a message; tokens never leak."""
    for secret in secrets:
        if secret:
            message = message.replace(secret, "<redacted>")
    return message


GKEEPAPI_PINNED_VERSION = "0.17.1"

#: At most this many total attempts on HTTP 429 (plan: keep-adapter-hardening).
_GKEEPAPI_429_MAX_ATTEMPTS = 3

#: Sleeps between the 429 attempts: 2 s after the first, 4 s after the second.
_GKEEPAPI_429_SLEEP_SECS = (2.0, 4.0)

#: Google allows each user so many Keep sync requests a minute (150 in 2026),
#: on all machines together. A download that hits the limit waits this long.
_QUOTA_WINDOW_SECS = 60.0

#: How often a long download saves its pages, in case the run is killed.
_SAVE_PAGES_SECS = 10.0

#: How often a run looks whether another one has finished with the cache.
_CACHE_LOCK_POLL_SECS = 0.25

#: Why the 429 patch was skipped, or ``None`` when it is active. Checked by
#: ``--self-test``, which fails loudly on a version drift.
gkeepapi_patch_error: str | None = "patch not applied yet"


def _is_rate_limited(exc: BaseException) -> bool:
    """Whether a 401/403-shaped error is really a rate-limit signal.

    Google sometimes answers throttling with 403 plus a
    ``rateLimitExceeded`` (or ``userRateLimitExceeded``) reason instead of
    429. Those must map to ``rate_limit``, not ``auth``.
    """
    if getattr(exc, "code", None) not in (401, 403):
        return False
    parts: list[str] = []
    for arg in getattr(exc, "args", ()):
        if isinstance(arg, dict):
            parts.append(json.dumps(arg, default=str))
        else:
            parts.append(str(arg))
    if not parts:
        parts.append(str(exc))
    flat = "".join(parts).lower()
    for sep in (" ", "_", "-"):
        flat = flat.replace(sep, "")
    return "ratelimit" in flat


def _sign_in_answer(exc: BaseException) -> str:
    """What Google answered to a failed sign-in, or ``""`` for no answer.

    gkeepapi passes on ``None`` when Google's reply had no error code.
    """
    args = getattr(exc, "args", ())
    return str(args[0]).strip() if args and args[0] else ""


def _sign_in_kind(exc: BaseException) -> str | None:
    """The kind of an error about signing in, or ``None`` for any other.

    ``auth`` means that Google refused the credentials, and ``signin`` that it
    gave no access token for a reason that says nothing about them.
    """
    name = type(exc).__name__
    code = getattr(exc, "code", None)
    if code == 429 or _is_rate_limited(exc):
        return "rate_limit"
    if code in (401, 403) or name == "BrowserLoginRequiredException":
        return "auth"
    if name != "LoginException":
        return None
    return "auth" if _sign_in_answer(exc) in _REFUSED_SIGN_INS else "signin"


def _patch_gkeepapi_429_retries() -> None:
    """Bound gkeepapi's endless HTTP 429 retry at import.

    gkeepapi 0.17.1 ``API.send`` sleeps 2 s → 60 s and retries 429 forever,
    so throttling hangs until the 300 s adapter timeout. This installs a
    bounded copy of the 0.17.1 loop: at most 3 attempts on 429 (sleeps 2 s,
    then 4 s), then ``APIException(429, error)``. The 401 → ``refresh()``
    retry is kept byte-for-byte. Only applied when the installed gkeepapi is
    exactly the pinned version.
    """
    global gkeepapi_patch_error
    try:
        import gkeepapi
        from gkeepapi import exception as gkeep_exception
    except ImportError as exc:
        gkeepapi_patch_error = f"gkeepapi is not installed: {exc}"
        return
    installed = _package_version("gkeepapi")
    if installed != GKEEPAPI_PINNED_VERSION:
        gkeepapi_patch_error = (
            f"gkeepapi {installed} is not the pinned "
            f"{GKEEPAPI_PINNED_VERSION}: 429 retry is unbounded"
        )
        return
    import http
    import logging

    logger = logging.getLogger("gkeepapi")

    def bounded_send(self, **req_kwargs):  # type: ignore[no-untyped-def]
        # Bounded copy of gkeepapi 0.17.1 API.send: the 429 branch caps
        # attempts; everything below it is unchanged.
        i = 0
        attempts_429 = 0
        while True:
            response = self._send(**req_kwargs).json()
            if "error" not in response:
                break
            error = response["error"]
            if error["code"] == http.HTTPStatus.TOO_MANY_REQUESTS:
                attempts_429 += 1
                if attempts_429 >= _GKEEPAPI_429_MAX_ATTEMPTS:
                    raise gkeep_exception.APIException(
                        error["code"], error
                    )
                logger.debug("Rate limited...")
                time.sleep(_GKEEPAPI_429_SLEEP_SECS[attempts_429 - 1])
                continue
            if error["code"] != http.HTTPStatus.UNAUTHORIZED:
                raise gkeep_exception.APIException(error["code"], error)
            if i >= self.RETRY_CNT:
                raise gkeep_exception.APIException(error["code"], error)
            logger.info("Refreshing access token")
            self._auth.refresh()
            i += 1
        return response

    gkeepapi.API.send = bounded_send  # type: ignore[method-assign]
    gkeepapi_patch_error = None


#: Blob node ids the server explicitly called not uploaded yet.
_PENDING_UPLOADS: set[str] = set()

#: Where ``_PENDING_UPLOADS`` rides in the cached state. gkeepapi ignores
#: keys it does not know.
_PENDING_UPLOADS_KEY = "bob_pending_uploads"


def _note_upload_state(raw: object) -> None:
    """Record an explicit ``is_uploaded`` from one raw blob node.

    gkeepapi 0.17.1 loads ``is_uploaded`` but never dumps it, so after a
    restore from the cached state every picture reads as not uploaded.
    Only a value the server really sent counts; an absent one changes
    nothing.
    """
    if not isinstance(raw, dict) or not raw.get("id"):
        return
    inner = raw.get("blob")
    if not isinstance(inner, dict):
        return
    uploaded = inner.get("is_uploaded")
    if uploaded is None:
        drawing = inner.get("drawingInfo")
        snapshot = (
            drawing.get("snapshotData") if isinstance(drawing, dict) else None
        )
        if isinstance(snapshot, dict):
            uploaded = snapshot.get("is_uploaded")
    if uploaded is None:
        return
    if uploaded:
        _PENDING_UPLOADS.discard(raw["id"])
    else:
        _PENDING_UPLOADS.add(raw["id"])


def _patch_gkeepapi_upload_state() -> None:
    """Watch blob loads so a half-uploaded picture is recognisable.

    Skipped, like the 429 patch, when gkeepapi is missing or not the pinned
    version; a refused download then keeps its plain HTTP meaning.
    """
    if gkeepapi_patch_error is not None:
        return
    from gkeepapi import node as gkeep_node

    original = gkeep_node.Blob._load

    def watched_load(self, raw):  # type: ignore[no-untyped-def]
        original(self, raw)
        _note_upload_state(raw)

    gkeep_node.Blob._load = watched_load  # type: ignore[method-assign]


#: The cache layout this adapter writes. An older or unstamped cache may
#: already have lost who shares a note, so ``load_state`` drops it and the
#: next sync downloads everything once.
_STATE_GENERATION = 2

_STATE_GENERATION_KEY = "bob_state_generation"

#: What the server last said about sharing, by note id: its raw ``roleInfo``
#: and ``shareRequests``. ``None`` marks a cached note whose copy is gone.
#: These hold other people's addresses: never log them.
_SHARING: dict[str, dict | None] = {}

#: Where ``_SHARING`` rides in the cached state.
_SHARING_KEY = "bob_sharing"

#: Set by ``load_state`` on a cached note that has no usable evidence.
_SHARING_LOST_KEY = "bob_sharing_lost"

_SHARING_FIELDS = ("roleInfo", "shareRequests")


def _patch_gkeepapi_sharing() -> None:
    """Watch note loads so the cache keeps who a note is shared with.

    gkeepapi 0.17.1 reads collaborators from ``roleInfo`` but saves them as
    ``collaborators``, so a restored note has none. Only loading is watched:
    what gkeepapi sends to the server is untouched. When this is skipped, no
    note has evidence, so every note counts as shared.
    """
    if gkeepapi_patch_error is not None:
        return
    from gkeepapi import node as gkeep_node

    original = gkeep_node.TopLevelNode._load

    def watched_load(self, raw):  # type: ignore[no-untyped-def]
        # Copied first: gkeepapi pops from the ``shareRequests`` it is given.
        evidence = (
            None
            if raw.get(_SHARING_LOST_KEY)
            else {key: list(raw.get(key, [])) for key in _SHARING_FIELDS}
        )
        original(self, raw)
        _SHARING[self.id] = evidence

    gkeep_node.TopLevelNode._load = watched_load  # type: ignore[method-assign]


#: How Keep writes a time that never was.
_NEVER = "1970-01-01T00:00:00.000000Z"


def _is_removed_label(row: object) -> bool:
    """Whether a raw ``labelIds`` row is about a label that was taken off.

    A label that is on the note has a ``deleted`` time of zero, or none.
    """
    deleted = row.get("deleted") if isinstance(row, dict) else None
    return isinstance(deleted, str) and deleted >= "1971"


def _patch_gkeepapi_labels() -> None:
    """Drop the labels that the server says were taken off a note.

    gkeepapi 0.17.1 reads only the id of a label, so a removed one would still
    be on the note. Only loading changes: what gkeepapi sends for a note
    without removed labels stays as it was.
    """
    if gkeepapi_patch_error is not None:
        return
    from gkeepapi import node as gkeep_node

    original = gkeep_node.NodeLabels._load

    def live_load(self, raw):  # type: ignore[no-untyped-def]
        # A dumped list ends with gkeepapi's dirty flag, which stays.
        original(self, [row for row in raw if not _is_removed_label(row)])

    gkeep_node.NodeLabels._load = live_load  # type: ignore[method-assign]


def _keep_unknown_labels(state: dict) -> None:
    """Take gkeepapi's own ``deleted`` times off the labels in a dump.

    gkeepapi stamps every label that it has no name for yet. Bob never takes a
    label off a note, so in the cache that is all the stamp can mean, and the
    label has to be there when its name arrives.
    """
    for node in state.get("nodes", []):
        for row in node.get("labelIds", []):
            if isinstance(row, dict):
                row["deleted"] = _NEVER


def _attach_sharing(state: dict) -> None:
    """Give each cached note its sharing evidence back, or mark it lost."""
    kept = state.get(_SHARING_KEY)
    if not isinstance(kept, dict):
        kept = {}
    nodes = state.get("nodes")
    for node in nodes if isinstance(nodes, list) else []:
        if not isinstance(node, dict):
            continue
        evidence = kept.get(node.get("id"))
        if isinstance(evidence, dict) and all(
            isinstance(evidence.get(key), list)
            and all(isinstance(entry, dict) for entry in evidence[key])
            for key in _SHARING_FIELDS
        ):
            node.update({key: evidence[key] for key in _SHARING_FIELDS})
        else:
            node[_SHARING_LOST_KEY] = True


def is_shared(note: object) -> bool:
    """Whether a note is shared. Unknown counts as shared.

    A note is private only when the server's own answer is at hand and
    empty. gkeepapi drops an entry that has no address, so its collaborator
    count alone cannot prove a note private.
    """
    try:
        if len(note.collaborators) > 0:  # type: ignore[attr-defined]
            return True
    except (AttributeError, TypeError):
        return True
    evidence = _SHARING.get(getattr(note, "id", ""))
    return evidence is None or any(evidence[key] for key in _SHARING_FIELDS)


def classify_error(exc: BaseException) -> tuple[str, str]:
    """Map an exception to an ``(error kind, message)`` pair."""
    if isinstance(exc, ImportError):
        return ("dependency", f"missing Python dependency: {exc}")
    name = type(exc).__name__
    module = type(exc).__module__ or ""
    message = str(exc) or name
    sign_in = _sign_in_kind(exc)
    if sign_in == "signin":
        answer = _sign_in_answer(exc) or "no reason given"
        message = f"Google did not finish the sign-in: {answer}"
    if sign_in is not None:
        return (sign_in, message)
    if module.startswith("requests") or name in _NETWORK_ERROR_NAMES:
        return ("network", message)
    if name in _PROTOCOL_ERROR_NAMES:
        return ("protocol", message)
    return ("internal", f"{name}: {message}")


def _is_list(note: object) -> bool:
    """Whether a note holds a checklist (gkeepapi ``List`` or a stub)."""
    cls = type(note).__name__
    if cls == "List":
        return True
    if cls == "Note":
        return False
    return hasattr(note, "items")


def _live_items(note: object) -> list:
    """Display-order items, excluding deleted or trashed ones."""
    try:
        raw = list(note.items)  # type: ignore[union-attr]
    except (AttributeError, TypeError):
        return []
    return [
        item
        for item in raw
        if not getattr(item, "deleted", False)
        and not getattr(item, "trashed", False)
    ]


def content_of(note: object) -> dict:
    """Build the exact ``KeepContent`` dict for a note.

    There is no normalization here; Rust owns rendering and hashing.
    """
    title = getattr(note, "title", "") or ""
    if _is_list(note):
        items = [
            {
                "text": getattr(item, "text", "") or "",
                "checked": bool(getattr(item, "checked", False)),
                "indented": bool(getattr(item, "indented", False)),
            }
            for item in _live_items(note)
        ]
        return {"title": title, "text": "", "items": items}
    return {"title": title, "text": getattr(note, "text", "") or "", "items": []}


def live_blobs(note: object) -> list:
    """A note's attachments in the order Keep returns them, minus deleted."""
    return [
        blob
        for blob in getattr(note, "blobs", []) or []
        if not getattr(blob, "deleted", False)
    ]


def decide_archive(
    note: object | None,
    expect: dict,
    expect_attachments: int | None = None,
    expect_attachment_ids: list[str] | None = None,
) -> tuple[str, bool]:
    """Decide one note's archive outcome before syncing.

    Returns ``(status, should_archive)`` where ``status`` is ``"proceed"``
    when the note is ready to archive, else a final per-note status.
    When ``expect_attachments`` is not ``None``, a live blob count that
    differs also refuses the archive with ``"changed"``. So does a different
    set of attachment ids when ``expect_attachment_ids`` is given: a picture
    swapped for another mid-pull leaves the count alone.
    """
    if note is None:
        return ("missing", False)
    if getattr(note, "trashed", False) or getattr(note, "deleted", False):
        return ("missing", False)
    if getattr(note, "archived", False):
        return ("already_archived", False)
    if content_of(note) != expect:
        return ("changed", False)
    if expect_attachments is not None:
        if len(live_blobs(note)) != expect_attachments:
            return ("changed", False)
    if expect_attachment_ids is not None:
        live_ids = sorted(
            str(getattr(blob, "id", "")) for blob in live_blobs(note)
        )
        if live_ids != sorted(expect_attachment_ids):
            return ("changed", False)
    return ("proceed", True)


def decide_retitle(
    note: object | None, expect_title: str, title: str
) -> tuple[str, bool]:
    """Decide one note's title edit before syncing.

    Returns ``(status, should_edit)`` where ``status`` is ``"proceed"`` when
    the title can be changed, else a final per-note status. Only the title is
    compared: an edit of the body is no reason to leave the title alone.
    """
    if note is None:
        return ("missing", False)
    if getattr(note, "trashed", False) or getattr(note, "deleted", False):
        return ("missing", False)
    if is_shared(note):
        return ("shared", False)
    live = getattr(note, "title", None) or ""
    if live == title:
        return ("retitled", False)
    if live != expect_title:
        return ("changed", False)
    return ("proceed", True)


def shared_links(note: object) -> list[dict]:
    """Shared-link previews from ``note.annotations.links`` (WebLink).

    Tolerates missing annotations: anything without a ``url`` is
    skipped, and a missing ``annotations`` attribute gives ``[]``.
    """
    annotations = getattr(note, "annotations", None)
    raw = getattr(annotations, "links", None) if annotations is not None else None
    if raw is None:
        return []
    try:
        entries = list(raw)
    except TypeError:
        return []
    links = []
    for entry in entries:
        url = getattr(entry, "url", None) or ""
        if not url:
            continue
        links.append(
            {"url": url, "title": getattr(entry, "title", None) or ""}
        )
    return links


def _iso(moment: object) -> str | None:
    """Format a timestamp as ``YYYY-MM-DDTHH:MM:SSZ`` (UTC)."""
    if moment is None or not hasattr(moment, "astimezone"):
        return None
    if getattr(moment, "tzinfo", None) is None:
        moment = moment.replace(tzinfo=datetime.timezone.utc)  # type: ignore[union-attr]
    return moment.astimezone(datetime.timezone.utc).strftime(  # type: ignore[union-attr]
        "%Y-%m-%dT%H:%M:%SZ"
    )


def _attachment_kind(blob: object) -> str:
    cls = type(blob).__name__
    if cls == "NodeImage":
        return "image"
    if cls == "NodeDrawing":
        return "drawing"
    if cls == "NodeAudio":
        return "audio"
    return "other"


def _whole_number(value: object) -> int | None:
    """A positive whole number, or ``None`` when Keep did not say."""
    if isinstance(value, bool):
        return None
    try:
        number = int(value)  # type: ignore[call-overload]
    except (TypeError, ValueError):
        return None
    return number if number > 0 else None


def serialize_attachment(blob: object) -> dict:
    """Serialize one blob node to the ``Attachment`` protocol shape.

    A drawing keeps its size on its rendered snapshot. A created time of
    zero is Keep's way of saying it has none.
    """
    inner = getattr(blob, "blob", None)
    drawing = getattr(inner, "_drawing_info", None)
    sized = getattr(drawing, "snapshot", None) or inner
    created = getattr(getattr(blob, "timestamps", None), "created", None)
    if getattr(created, "year", 0) <= 1970:
        created = None
    return {
        "kind": _attachment_kind(inner),
        "extracted_text": getattr(inner, "extracted_text", None) or None,
        "id": getattr(blob, "id", None) or None,
        "mimetype": getattr(inner, "_mimetype", None)
        or getattr(sized, "_mimetype", None)
        or None,
        "width": _whole_number(getattr(sized, "width", None)),
        "height": _whole_number(getattr(sized, "height", None)),
        "byte_size": _whole_number(getattr(sized, "byte_size", None)),
        "created": _iso(created),
    }


def serialize_note(note: object) -> dict:
    """Serialize a gkeepapi note to the ``KeepNote`` protocol shape."""
    stamps = getattr(note, "timestamps", None)
    edited = _iso(getattr(stamps, "edited", None)) or _iso(
        getattr(stamps, "updated", None)
    )
    labels = []
    for label in getattr(getattr(note, "labels", None), "all", lambda: [])():
        name = getattr(label, "name", "")
        if name:
            labels.append(name)
    attachments = [serialize_attachment(blob) for blob in live_blobs(note)]
    return {
        "id": getattr(note, "id", ""),
        "server_id": getattr(note, "server_id", None),
        "kind": "list" if _is_list(note) else "note",
        "content": content_of(note),
        "pinned": bool(getattr(note, "pinned", False)),
        "archived": bool(getattr(note, "archived", False)),
        "shared": is_shared(note),
        "labels": labels,
        "attachments": attachments,
        "links": shared_links(note),
        "created": _iso(getattr(stamps, "created", None)),
        "edited": edited,
        "updated": _iso(getattr(stamps, "updated", None)),
        "url": getattr(note, "url", None),
    }


def load_state(path: str) -> dict | None:
    """Load the cached Keep state, sharing evidence attached.

    ``None`` when the cache is absent, corrupt, or from another generation.
    """
    try:
        with open(path, encoding="utf-8") as handle:
            data = json.load(handle)
    except (FileNotFoundError, NotADirectoryError, OSError, ValueError):
        return None
    if not isinstance(data, dict):
        return None
    if data.get(_STATE_GENERATION_KEY) != _STATE_GENERATION:
        return None
    _attach_sharing(data)
    return data


def save_state(keep: object, path: str) -> None:
    """Write ``keep.dump()`` atomically: temp file, 0600, same-dir rename.

    Beside the dump go the facts gkeepapi loses: pending uploads and sharing.
    The dump itself keeps the labels that have no name yet.
    """
    parent = os.path.dirname(path)
    if parent:
        os.makedirs(parent, mode=STATE_DIR_MODE, exist_ok=True)
        try:
            os.chmod(parent, STATE_DIR_MODE)
        except OSError:
            pass
    dump = keep.dump()  # type: ignore[union-attr]
    _keep_unknown_labels(dump)
    known = {node.get("id") for node in dump.get("nodes", [])}
    pending = sorted(_PENDING_UPLOADS & known)
    if pending:
        dump[_PENDING_UPLOADS_KEY] = pending
    dump[_SHARING_KEY] = {
        note_id: evidence
        for note_id, evidence in _SHARING.items()
        if note_id in known and evidence is not None
    }
    dump[_STATE_GENERATION_KEY] = _STATE_GENERATION
    target_dir = parent or "."
    fd, tmp = tempfile.mkstemp(
        dir=target_dir, prefix=".state-", suffix=".tmp"
    )
    try:
        os.fchmod(fd, STATE_FILE_MODE)
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            json.dump(dump, handle)
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


@contextlib.contextmanager
def _cache_turn(path: str, deadline: float):  # type: ignore[no-untyped-def]
    """Let one run at a time bring the cache at ``path`` up to date.

    The next one starts from what this one saved, so two runs never download
    the same notes side by side. The lock goes away with its process.
    """
    import fcntl

    try:
        os.makedirs(os.path.dirname(path) or ".", STATE_DIR_MODE, exist_ok=True)
        lock = os.open(
            f"{path}.lock", os.O_RDWR | os.O_CREAT, STATE_FILE_MODE
        )
    except OSError as exc:
        raise AdapterFail(
            "internal", f"could not lock the Keep state cache: {exc}"
        ) from exc
    try:
        while True:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if time.monotonic() >= deadline:
                    raise AdapterFail(
                        "lock", "another bob command is still reading Google Keep"
                    ) from None
                time.sleep(_CACHE_LOCK_POLL_SECS)
        yield
    finally:
        os.close(lock)


@contextlib.contextmanager
def _keeping_pages(keep, path: str, deadline: float):  # type: ignore[no-untyped-def]
    """Save the pages of a download as they come in, and outlast a rate limit.

    Each page moves gkeepapi's version forward, so a saved half of a download
    is a cache like any other: the next sync asks for the rest.

    Only for the sync that opens a run. A later one may carry edits, which
    gkeepapi marks as sent before Google has them.
    """
    api = keep._keep_api
    fetch = api.changes
    pages = 0
    unsaved = 0
    saved_at = time.monotonic()

    def save_pages() -> None:
        nonlocal unsaved, saved_at
        try:
            save_state(keep, path)
        except OSError as exc:
            # The save at the end of ``connect`` reports it.
            sys.stderr.write(f"could not save the Keep pages so far: {exc}\n")
        unsaved = 0
        saved_at = time.monotonic()

    def changes(*args, **kwargs):  # type: ignore[no-untyped-def]
        # gkeepapi asks for a page when the last one is all in its tree, so
        # this is the moment when the tree can be saved.
        nonlocal pages, unsaved
        if unsaved and time.monotonic() - saved_at >= _SAVE_PAGES_SECS:
            save_pages()
        while True:
            try:
                page = fetch(*args, **kwargs)
            except Exception as exc:  # noqa: BLE001 - raised again below
                if unsaved:
                    save_pages()
                if not pages or classify_error(exc)[0] != "rate_limit":
                    raise
                if time.monotonic() + _QUOTA_WINDOW_SECS > deadline:
                    raise AdapterFail(
                        "rate_limit",
                        "Google's limit on requests per minute stopped the "
                        f"Keep download after {pages} page(s) · the next run "
                        "goes on from there",
                    ) from exc
                time.sleep(_QUOTA_WINDOW_SECS)
                continue
            pages += 1
            unsaved += 1
            return page

    api.changes = changes
    try:
        yield
    finally:
        api.changes = fetch


def connect(auth: dict) -> tuple[object, list[str]]:
    """Authenticate to Keep, retrying once without cached state.

    Sign-in, network, and rate-limit errors raise at once. Any other, such as
    a corrupt cache or a resync demand, drops the state and retries once with
    ``state=None``. Returns ``(keep, secrets)``; saves state after connecting,
    and on the way when there is a lot to download.
    """
    with _cache_turn(auth["state_path"], auth["deadline"]):
        return _connect(auth)


def _connect(auth: dict) -> tuple[object, list[str]]:
    import gkeepapi

    email = auth["email"]
    token = auth["master_token"]
    device_id = auth["device_id"]
    state_path = auth["state_path"]
    deadline = auth["deadline"]
    secrets = [token]

    state = load_state(state_path)
    _PENDING_UPLOADS.clear()
    _PENDING_UPLOADS.update((state or {}).get(_PENDING_UPLOADS_KEY) or [])
    _SHARING.clear()
    keep = gkeepapi.Keep()
    try:
        with _keeping_pages(keep, state_path, deadline):
            keep.authenticate(
                email, token, state=state, sync=True, device_id=device_id
            )
    except AdapterFail:
        raise
    except Exception as first:  # noqa: BLE001 - classified below
        # Only a corrupt cache, a resync demand, or a structurally bad state
        # earns a full-download retry. Sign-in, network, and rate-limit
        # failures raise at once: a network blip must not turn into a full
        # download, nor one failed sign-in into two.
        kind, _message = classify_error(first)
        if (
            kind in ("auth", "network", "rate_limit", "signin")
            or state is None
        ):
            raise
        _PENDING_UPLOADS.clear()
        _SHARING.clear()
        keep = gkeepapi.Keep()
        with _keeping_pages(keep, state_path, deadline):
            keep.authenticate(
                email, token, state=None, sync=True, device_id=device_id
            )
    try:
        save_state(keep, state_path)
    except OSError as exc:
        raise AdapterFail(
            "internal", f"could not write the Keep state cache: {exc}"
        ) from exc
    return keep, secrets


def require_auth(request: dict) -> dict:
    """Pull and validate the auth fields every authed op carries.

    ``deadline`` is when its ``budget_secs`` are up. Without a budget that is
    now, and the op waits for nothing.
    """
    missing = [
        key
        for key in ("email", "master_token", "device_id", "state_path")
        if not request.get(key)
    ]
    if missing:
        raise AdapterFail(
            "protocol",
            f"request is missing required field(s): {', '.join(missing)}",
        )
    return {
        "email": request["email"],
        "master_token": request["master_token"],
        "device_id": request["device_id"],
        "state_path": request["state_path"],
        "deadline": time.monotonic()
        + (_whole_number(request.get("budget_secs")) or 0),
    }


def _package_version(name: str) -> str:
    """Best-effort version lookup: ``"unknown"`` when it fails."""
    try:
        from importlib import metadata

        return metadata.version(name)
    except Exception:  # noqa: BLE001 - version lookup is best effort
        return "unknown"


_patch_gkeepapi_429_retries()
_patch_gkeepapi_upload_state()
_patch_gkeepapi_sharing()
_patch_gkeepapi_labels()


def op_ping(request: dict) -> dict:
    """No auth, no network: report interpreter and dependency versions."""
    gkeepapi_version = _package_version("gkeepapi")
    gpsoauth_version = _package_version("gpsoauth")
    return {
        "ok": True,
        "protocol": PROTOCOL_VERSION,
        "python": ".".join(str(part) for part in sys.version_info[:3]),
        "gkeepapi": gkeepapi_version,
        "gpsoauth": gpsoauth_version,
    }


def op_snapshot(request: dict) -> dict:
    """List Home notes, plus Archive when ``include_archived`` is set."""
    auth = require_auth(request)
    include_archived = bool(request.get("include_archived", False))
    try:
        keep, secrets = connect(auth)
        try:
            found = list(
                keep.find(  # type: ignore[union-attr]
                    archived=None if include_archived else False,
                    trashed=False,
                )
            )
            notes = [
                serialize_note(note)
                for note in found
                if not getattr(note, "deleted", False)
                and not getattr(note, "trashed", False)
            ]
            # No save here: connect() already saved this state, and nothing
            # synced since. (op_archive still saves after its sync.)
        except AdapterFail:
            raise
        except Exception as exc:  # noqa: BLE001 - classified below
            raise _report_internal(exc, secrets) from exc
    except AdapterFail:
        raise
    except Exception as exc:  # noqa: BLE001 - classified below
        raise _report_internal(exc, [auth["master_token"]]) from exc
    return {"ok": True, "account": auth["email"], "notes": notes}


#: Connect and read timeouts, in seconds, for one media request.
_MEDIA_TIMEOUT_SECS = (10.0, 60.0)

#: Redirects followed from the media endpoint before giving up.
_MEDIA_MAX_HOPS = 5

_MEDIA_CHUNK_BYTES = 64 * 1024

_MEDIA_REDIRECTS = frozenset({301, 302, 303, 307, 308})


class MediaFail(Exception):
    """One picture's failure. ``message`` must never hold a signed link."""

    def __init__(self, kind: str, message: str, retryable: bool) -> None:
        super().__init__(message)
        self.kind = kind
        self.message = message
        self.retryable = retryable


def _is_id_list(value: object) -> bool:
    return isinstance(value, list) and all(
        isinstance(entry, str) and entry for entry in value
    )


def _media_failure(exc: BaseException) -> MediaFail:
    """Map any exception to a ``MediaFail``, worded from its type alone.

    ``requests`` puts the full URL, signature included, into its messages,
    so ``str(exc)`` is never used here.
    """
    if isinstance(exc, MediaFail):
        return exc
    name = type(exc).__name__
    module = type(exc).__module__ or ""
    if name in ("ConnectTimeout", "ReadTimeout", "Timeout"):
        return MediaFail("timeout", "Google did not answer in time", True)
    if name in ("ChunkedEncodingError", "ContentDecodingError"):
        return MediaFail("incomplete", "the download stopped early", True)
    sign_in = _sign_in_kind(exc)
    if sign_in == "auth":
        return MediaFail("auth", "Google rejected the sign-in", True)
    if sign_in == "signin":
        return MediaFail("signin", "Google did not finish the sign-in", True)
    # ``requests`` errors are ``OSError`` too: test for them first.
    if (
        module.startswith(("requests", "urllib3"))
        or name in _NETWORK_ERROR_NAMES
    ):
        return MediaFail("network", "could not reach Google", True)
    if isinstance(exc, OSError):
        return MediaFail("io", "could not write the download", True)
    return MediaFail("internal", f"unexpected {name}", True)


def _media_status_failure(response: object) -> MediaFail:
    """The failure behind a final response that is not a 200."""
    code = response.status_code  # type: ignore[attr-defined]
    if code == 401:
        return MediaFail(
            "auth", "Google rejected the sign-in (HTTP 401)", True
        )
    limited = code == 429
    if code == 403:
        # Google also throttles with a 403 that names its reason.
        body = next(iter(response.iter_content(4096)), b"")  # type: ignore[attr-defined]
        flat = body.decode("utf-8", "replace").lower()
        for sep in (" ", "_", "-"):
            flat = flat.replace(sep, "")
        limited = "ratelimit" in flat
    if limited:
        return MediaFail(
            "rate_limit", f"Google asked bob to slow down (HTTP {code})", True
        )
    return MediaFail(
        "http_status",
        f"Google answered HTTP {code}",
        code == 408 or code >= 500,
    )


def _media_url(api: object, blob: object) -> str:
    """The media endpoint URL, built as gkeepapi's ``MediaAPI.get`` does."""
    parent_id = getattr(getattr(blob, "parent", None), "server_id", None)
    server_id = getattr(blob, "server_id", None)
    if not parent_id or not server_id:
        raise MediaFail(
            "not_uploaded", "Google Keep has not finished uploading it", True
        )
    url = f"{api._base_url}{parent_id}/{server_id}"  # type: ignore[attr-defined]
    inner = getattr(blob, "blob", None)
    if _attachment_kind(inner) == "drawing":
        drawing = getattr(inner, "_drawing_info", None)
        drawing_id = getattr(drawing, "drawing_id", None)
        if not drawing_id:
            raise MediaFail(
                "unsupported", "the drawing carries no picture", False
            )
        url += f"/{drawing_id}"
    return url


def _media_retry_429(send: object) -> object:
    """Call ``send`` under the adapter's bounded 429 rule."""
    attempts = 0
    while True:
        response = send()  # type: ignore[operator]
        attempts += 1
        if (
            response.status_code != 429
            or attempts >= _GKEEPAPI_429_MAX_ATTEMPTS
        ):
            return response
        response.close()
        time.sleep(_GKEEPAPI_429_SLEEP_SECS[attempts - 1])


class MediaFetcher:
    """Downloads pictures one at a time for a single ``media`` request.

    ``plain`` is a separate session for the signed links Google redirects
    to. It never carries the Keep token. The one token refresh is shared by
    the whole request, and a rate limit or a failed sign-in stops the rest
    of the batch instead of repeating the same refusal for every picture.
    """

    def __init__(
        self,
        keep: object,
        plain: object,
        max_bytes: int,
        deadline: float | None = None,
    ) -> None:
        self._api = keep._media_api  # type: ignore[attr-defined]
        self._plain = plain
        self._max_bytes = max_bytes
        self._deadline = deadline
        self._refreshed = False
        self._halt: MediaFail | None = None

    def fetch(self, blob: object, path: str) -> tuple[int, str]:
        """Save ``blob`` to ``path``; return its byte count and SHA-256."""
        if self._halt is not None:
            raise self._halt
        try:
            self._check_deadline()
            response = self._open(blob)
            try:
                return self._save(response, path)
            finally:
                response.close()
        except Exception as exc:  # noqa: BLE001 - classified below
            failure = _media_failure(exc)
            if failure.kind in ("auth", "rate_limit", "signin"):
                self._halt = failure
            elif (
                failure.kind == "http_status"
                and not failure.retryable
                and getattr(blob, "id", None) in _PENDING_UPLOADS
            ):
                failure = MediaFail(
                    "not_uploaded",
                    "Google Keep has not finished uploading it",
                    True,
                )
            raise failure from None

    def _check_deadline(self) -> None:
        if self._deadline is not None and time.monotonic() > self._deadline:
            raise MediaFail(
                "timeout", "this pull ran out of time for downloads", True
            )

    def _ask_keep(self, url: str) -> object:
        # ``_send`` adds the Keep token. Redirects stay unfollowed here, so
        # the token never reaches another host.
        return self._api._send(
            url=url,
            method="GET",
            allow_redirects=False,
            stream=True,
            timeout=_MEDIA_TIMEOUT_SECS,
        )

    def _open(self, blob: object) -> object:
        """The 200 response that holds the picture's bytes."""
        url = _media_url(self._api, blob)
        response = _media_retry_429(lambda: self._ask_keep(url))
        if response.status_code == 401 and not self._refreshed:
            response.close()
            self._refreshed = True
            self._api.getAuth().refresh()
            response = _media_retry_429(lambda: self._ask_keep(url))
        hops = 0
        while response.status_code in _MEDIA_REDIRECTS:
            location = response.headers.get("location")
            response.close()
            hops += 1
            if not location or hops > _MEDIA_MAX_HOPS:
                raise MediaFail(
                    "protocol", "Google sent a redirect bob can't follow", True
                )
            url = urllib.parse.urljoin(url, location)
            target = urllib.parse.urlsplit(url)
            if target.scheme != "https":
                raise MediaFail(
                    "protocol", "Google sent a link that is not https", True
                )
            if target.hostname == "accounts.google.com":
                # A sign-in page is not the picture.
                raise MediaFail("auth", "Google asked to sign in again", True)
            response = _media_retry_429(
                lambda target_url=url: self._plain.get(  # type: ignore[misc]
                    target_url,
                    allow_redirects=False,
                    stream=True,
                    timeout=_MEDIA_TIMEOUT_SECS,
                )
            )
        if response.status_code != 200:
            try:
                raise _media_status_failure(response)
            finally:
                response.close()
        return response

    def _too_large(self) -> MediaFail:
        limit = self._max_bytes // (1024 * 1024)
        return MediaFail(
            "too_large",
            f"it is {limit} MiB or more, which vault sync refuses",
            False,
        )

    def _save(self, response: object, path: str) -> tuple[int, str]:
        headers = response.headers  # type: ignore[attr-defined]
        expected = None
        # An encoded body's length counts encoded bytes, not these.
        if headers.get("content-encoding", "identity") == "identity":
            expected = _whole_number(headers.get("content-length"))
        if expected is not None and expected >= self._max_bytes:
            raise self._too_large()
        digest = hashlib.sha256()
        size = 0
        fd = os.open(
            path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, STATE_FILE_MODE
        )
        try:
            with os.fdopen(fd, "wb") as handle:
                for chunk in response.iter_content(_MEDIA_CHUNK_BYTES):  # type: ignore[attr-defined]
                    size += len(chunk)
                    if size >= self._max_bytes:
                        raise self._too_large()
                    self._check_deadline()
                    handle.write(chunk)
                    digest.update(chunk)
            if size == 0 or (expected is not None and size != expected):
                raise MediaFail("incomplete", "the download came up short", True)
        except BaseException:
            with contextlib.suppress(OSError):
                os.unlink(path)
            raise
        return (size, digest.hexdigest())


def _media_rows(
    keep: object, rows: list[dict], fetcher: MediaFetcher, out_dir: str
) -> list[dict]:
    """One result per requested attachment, in request order."""
    results = []
    for row in rows:
        note = keep.get(row["note_id"])  # type: ignore[attr-defined]
        blobs = {
            getattr(blob, "id", None): blob
            for blob in (live_blobs(note) if note is not None else [])
        }
        for attachment_id in row["attachment_ids"]:
            result = {"note_id": row["note_id"], "attachment_id": attachment_id}
            # Ids never become path components.
            name = f"{len(results)}.part"
            try:
                blob = blobs.get(attachment_id)
                if blob is None:
                    raise MediaFail(
                        "gone", "it left the note during the pull", True
                    )
                size, digest = fetcher.fetch(blob, os.path.join(out_dir, name))
                result.update(file=name, bytes=size, sha256=digest)
            except MediaFail as fail:
                result["error"] = {
                    "kind": fail.kind,
                    "message": fail.message,
                    "retryable": fail.retryable,
                }
            results.append(result)
    return results


def op_media(request: dict) -> dict:
    """Download the named pictures into ``out_dir``, one result each."""
    started = time.monotonic()
    auth = require_auth(request)
    rows = request.get("notes")
    if not isinstance(rows, list) or not all(
        isinstance(row, dict)
        and isinstance(row.get("note_id"), str)
        and row["note_id"]
        and _is_id_list(row.get("attachment_ids"))
        for row in rows
    ):
        raise AdapterFail(
            "protocol", "each media row needs a note_id and attachment_ids"
        )
    out_dir = request.get("out_dir")
    if not isinstance(out_dir, str) or not os.path.isdir(out_dir):
        raise AdapterFail("protocol", "media request needs an existing out_dir")
    max_bytes = _whole_number(request.get("max_bytes"))
    if max_bytes is None:
        raise AdapterFail("protocol", "media request needs a max_bytes limit")
    budget = _whole_number(request.get("budget_secs"))
    try:
        keep, secrets = connect(auth)
        try:
            import requests

            with requests.Session() as plain:
                plain.headers["Accept-Encoding"] = "identity"
                fetcher = MediaFetcher(
                    keep,
                    plain,
                    max_bytes,
                    None if budget is None else started + budget,
                )
                results = _media_rows(keep, rows, fetcher, out_dir)
        except Exception as exc:  # noqa: BLE001 - classified below
            raise _report_internal(exc, secrets) from exc
    except AdapterFail:
        raise
    except Exception as exc:  # noqa: BLE001 - classified below
        raise _report_internal(exc, [auth["master_token"]]) from exc
    return {"ok": True, "results": results}



def op_archive(request: dict) -> dict:
    """Archive notes whose content still matches, guarded per note."""
    auth = require_auth(request)
    targets = request.get("notes")
    if not isinstance(targets, list):
        raise AdapterFail("protocol", "archive request needs a notes list")
    for target in targets:
        if (
            not isinstance(target, dict)
            or not target.get("id")
            or not isinstance(target.get("expect"), dict)
        ):
            raise AdapterFail(
                "protocol",
                "each archive target needs an id and an expect object",
            )
        expect_attachments = target.get("expect_attachments")
        if expect_attachments is not None and (
            isinstance(expect_attachments, bool)
            or not isinstance(expect_attachments, int)
            or expect_attachments < 0
        ):
            raise AdapterFail(
                "protocol",
                "expect_attachments must be a non-negative integer",
            )
        expect_ids = target.get("expect_attachment_ids")
        if expect_ids is not None and not _is_id_list(expect_ids):
            raise AdapterFail(
                "protocol",
                "expect_attachment_ids must be a list of attachment ids",
            )
    try:
        keep, secrets = connect(auth)
        try:
            pending: list[tuple[str, object]] = []
            results: list[dict] = []
            for target in targets:
                note = keep.get(target["id"])  # type: ignore[union-attr]
                status, proceed = decide_archive(
                    note,
                    target["expect"],
                    target.get("expect_attachments"),
                    target.get("expect_attachment_ids"),
                )
                if proceed:
                    note.archived = True  # type: ignore[union-attr]
                    pending.append((target["id"], note))
                else:
                    results.append({"id": target["id"], "status": status})
            keep.sync()  # type: ignore[union-attr]
            keep.sync()  # type: ignore[union-attr]
            for note_id, _note in pending:
                fresh = keep.get(note_id)  # type: ignore[union-attr]
                if fresh is not None and (
                    getattr(fresh, "archived", False) is True
                ):
                    results.append({"id": note_id, "status": "archived"})
                else:
                    results.append(
                        {
                            "id": note_id,
                            "status": "error",
                            "detail": "archive did not persist after sync",
                        }
                    )
            save_state(keep, auth["state_path"])
        except AdapterFail:
            raise
        except Exception as exc:  # noqa: BLE001 - classified below
            raise _report_internal(exc, secrets) from exc
    except AdapterFail:
        raise
    except Exception as exc:  # noqa: BLE001 - classified below
        raise _report_internal(exc, [auth["master_token"]]) from exc
    return {"ok": True, "results": results}


def op_retitle(request: dict) -> dict:
    """Change titles that are still as expected, guarded per note."""
    auth = require_auth(request)
    targets = request.get("notes")
    if not isinstance(targets, list):
        raise AdapterFail("protocol", "retitle request needs a notes list")
    for target in targets:
        if (
            not isinstance(target, dict)
            or not target.get("id")
            or not isinstance(target.get("expect_title"), str)
            or not isinstance(target.get("title"), str)
        ):
            raise AdapterFail(
                "protocol",
                "each retitle target needs an id, an expect_title, and a title",
            )
    try:
        keep, secrets = connect(auth)
        try:
            pending: list[tuple[str, str]] = []
            results: list[dict] = []
            for target in targets:
                note = keep.get(target["id"])  # type: ignore[union-attr]
                status, proceed = decide_retitle(
                    note, target["expect_title"], target["title"]
                )
                if proceed:
                    note.title = target["title"]  # type: ignore[union-attr]
                    pending.append((target["id"], target["title"]))
                else:
                    results.append({"id": target["id"], "status": status})
            if pending:
                keep.sync()  # type: ignore[union-attr]
                keep.sync()  # type: ignore[union-attr]
            for note_id, title in pending:
                fresh = keep.get(note_id)  # type: ignore[union-attr]
                if fresh is not None and getattr(fresh, "title", None) == title:
                    results.append({"id": note_id, "status": "retitled"})
                else:
                    results.append(
                        {
                            "id": note_id,
                            "status": "error",
                            "detail": "title did not persist after sync",
                        }
                    )
            save_state(keep, auth["state_path"])
        except AdapterFail:
            raise
        except Exception as exc:  # noqa: BLE001 - classified below
            raise _report_internal(exc, secrets) from exc
    except AdapterFail:
        raise
    except Exception as exc:  # noqa: BLE001 - classified below
        raise _report_internal(exc, [auth["master_token"]]) from exc
    return {"ok": True, "results": results}


def op_exchange(request: dict) -> dict:
    """Trade a Google sign-in cookie for a Keep master token."""
    for key in ("email", "oauth_token", "device_id"):
        if not request.get(key):
            raise AdapterFail(
                "protocol", f"exchange request needs {key!r}"
            )
    cookie = request["oauth_token"]
    try:
        import gpsoauth

        response = gpsoauth.exchange_token(
            request["email"], cookie, request["device_id"]
        )
    except Exception as exc:  # noqa: BLE001 - classified below
        raise _report_internal(exc, [cookie]) from exc
    if isinstance(response, dict) and response.get("Error"):
        raise AdapterFail(
            "auth", scrub(str(response["Error"]), [cookie])
        )
    token = response.get("Token") if isinstance(response, dict) else None
    if not token:
        raise AdapterFail(
            "internal", "the sign-in exchange returned no master token"
        )
    return {"ok": True, "master_token": token}


OPS = {
    "ping": op_ping,
    "snapshot": op_snapshot,
    "media": op_media,
    "archive": op_archive,
    "retitle": op_retitle,
    "exchange": op_exchange,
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

    `spawn_adapter` sets `BOB_GKEEP_PARENT_PID`; a daemon thread checks
    every 0.5s and exits when the parent disappears. Unset or invalid
    values start no watchdog.
    """
    raw = os.environ.get("BOB_GKEEP_PARENT_PID")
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


def _report_internal(exc: BaseException, secrets: list[str]) -> AdapterFail:
    """Shape a classified error, printing a traceback for internal errors."""
    kind, message = classify_error(exc)
    if kind == "internal" and sys.exc_info()[0] is not None:
        sys.stderr.write(scrub(traceback.format_exc(), secrets))
        sys.stderr.write("\n")
    return AdapterFail(kind, scrub(message, secrets))


def validate_request(data: object) -> dict:
    """Check the request envelope and return it, or raise ``AdapterFail``."""
    if not isinstance(data, dict):
        raise AdapterFail("protocol", "adapter request must be a JSON object")
    protocol = data.get("protocol")
    if protocol != PROTOCOL_VERSION:
        raise AdapterFail(
            "protocol",
            f"unsupported protocol {protocol!r}: this adapter speaks "
            f"protocol {PROTOCOL_VERSION}",
        )
    op = data.get("op")
    if not isinstance(op, str) or op not in OPS:
        raise AdapterFail(
            "protocol",
            f"unknown op {op!r}: expected one of "
            f"{', '.join(sorted(OPS))}",
        )
    return data


def dispatch(data: dict) -> dict:
    """Run one validated request and return its response object."""
    return OPS[data["op"]](data)


def _self_test_media(check) -> None:  # type: ignore[no-untyped-def]
    """Every ``media`` branch, with stubs: no network and no account."""
    token = "keep-token-secret"
    signed = "https://lh3.example.test/pic?sig=signed-secret"
    body = b"picture bytes"

    class Response:
        def __init__(self, status=200, headers=None, chunks=(body,)):
            self.status_code = status
            self.headers = headers or {}
            self.chunks = chunks

        def iter_content(self, _size):
            for chunk in self.chunks:
                if isinstance(chunk, Exception):
                    raise chunk
                yield chunk

        def close(self):
            pass

    def redirect(location=signed, status=302):
        headers = {} if location is None else {"location": location}
        return Response(status, headers)

    class Auth:
        def __init__(self, fails=None):
            self.refreshes = 0
            self.fails = fails

        def refresh(self):
            self.refreshes += 1
            if self.fails:
                raise type("LoginException", (Exception,), {})(self.fails)

    class Script:
        """Answers requests in order; an exception entry is raised."""

        def __init__(self, entries):
            self.entries = list(entries)
            self.calls = []

        def take(self, url, kwargs):
            self.calls.append((url, kwargs))
            entry = self.entries.pop(0)
            if isinstance(entry, Exception):
                raise entry
            return entry

    class Api:
        _base_url = "https://keep.example.test/media/v2/"

        def __init__(self, entries, auth_fails=None):
            self.script = Script(entries)
            self.auth = Auth(auth_fails)

        def getAuth(self):
            return self.auth

        def _send(self, **kwargs):
            return self.script.take(kwargs.pop("url"), kwargs)

    class Plain:
        def __init__(self, entries):
            self.script = Script(entries)

        def get(self, url, **kwargs):
            return self.script.take(url, kwargs)

    class Thing:
        def __init__(self, **fields):
            self.__dict__.update(fields)

    NodeImage = type("NodeImage", (Thing,), {})
    NodeDrawing = type("NodeDrawing", (Thing,), {})

    def blob(blob_id="b1", inner=None, **fields):
        fields.setdefault("server_id", f"s-{blob_id}")
        fields.setdefault("parent", Thing(server_id="s-note"))
        return Thing(id=blob_id, blob=inner or NodeImage(), **fields)

    def run(keep_script, plain_script=(), blobs=None, limit=1000, **options):
        """Run one batch; returns ``(results, api, plain, out_dir)``."""
        blobs = [blob()] if blobs is None else blobs
        api = Api(keep_script, options.pop("auth_fails", None))
        plain = Plain(plain_script)
        note = Thing(blobs=options.pop("live", blobs))
        keep = Thing(_media_api=api, get=lambda _id: note)
        out_dir = tempfile.mkdtemp()
        fetcher = MediaFetcher(keep, plain, limit, options.pop("deadline", None))
        rows = [{"note_id": "n1", "attachment_ids": [b.id for b in blobs]}]
        return (_media_rows(keep, rows, fetcher, out_dir), api, plain, out_dir)

    def outcome(results, index=0):
        error = results[index].get("error")
        return ("ok",) if error is None else (error["kind"], error["retryable"])

    slept: list[float] = []
    real_sleep = time.sleep
    time.sleep = slept.append  # type: ignore[assignment]
    try:
        length = {"content-length": str(len(body))}
        results, api, plain, out_dir = run(
            [redirect()], [Response(headers=length)]
        )
        digest = hashlib.sha256(body).hexdigest()
        check(
            "media saves a redirected picture",
            results
            == [
                {
                    "note_id": "n1",
                    "attachment_id": "b1",
                    "file": "0.part",
                    "bytes": len(body),
                    "sha256": digest,
                }
            ],
        )
        with open(os.path.join(out_dir, "0.part"), "rb") as handle:
            check("media writes the bytes", handle.read() == body)
        sent_url, sent = api.script.calls[0]
        check(
            "media asks without following redirects",
            sent_url == "https://keep.example.test/media/v2/s-note/s-b1"
            and sent["allow_redirects"] is False
            and sent["timeout"] == _MEDIA_TIMEOUT_SECS,
        )
        fetched_url, fetched = plain.script.calls[0]
        check(
            "media fetches the link with no Keep credentials",
            fetched_url == signed
            and "headers" not in fetched
            and fetched["allow_redirects"] is False,
        )

        check(
            "media accepts a direct body",
            outcome(run([Response()])[0]) == ("ok",),
        )
        drawing = NodeDrawing(_drawing_info=Thing(drawing_id="d1", snapshot=None))
        results, api, _plain, _out = run([Response()], blobs=[blob("b2", drawing)])
        check(
            "media names the drawing",
            outcome(results) == ("ok",)
            and api.script.calls[0][0].endswith("/s-note/s-b2/d1"),
        )
        check(
            "media refuses an empty drawing",
            outcome(run([], blobs=[blob("b2", NodeDrawing(_drawing_info=None))])[0])
            == ("unsupported", False),
        )

        results, api, _plain, _out = run([Response(401), Response()])
        check(
            "media refreshes the token once",
            outcome(results) == ("ok",) and api.auth.refreshes == 1,
        )
        pair = [blob("b1"), blob("b2")]
        results, api, _plain, _out = run(
            [Response(401), Response(401)], blobs=pair
        )
        check(
            "media stops the batch on a rejected sign-in",
            [outcome(results, i) for i in (0, 1)] == [("auth", True)] * 2
            and api.auth.refreshes == 1
            and len(api.script.calls) == 2,
        )
        for answer, kind in (
            ("BadAuthentication", "auth"),
            ("Unknown IssueToken error", "signin"),
        ):
            results, api, _plain, _out = run(
                [Response(401)], blobs=pair, auth_fails=answer
            )
            check(
                f"media maps a failed refresh to {kind} and stops the batch",
                [outcome(results, i) for i in (0, 1)] == [(kind, True)] * 2
                and api.auth.refreshes == 1,
            )

        slept.clear()
        check(
            "media retries 429",
            outcome(run([Response(429), Response()])[0]) == ("ok",)
            and slept == [2.0],
        )
        slept.clear()
        results, api, _plain, _out = run([Response(429)] * 3, blobs=pair)
        check(
            "media bounds 429 and stops the batch",
            [outcome(results, i) for i in (0, 1)] == [("rate_limit", True)] * 2
            and slept == [2.0, 4.0]
            and len(api.script.calls) == 3,
        )
        throttled = Response(403, chunks=(b'{"reason":"rateLimitExceeded"}',))
        check(
            "media reads a throttling 403",
            outcome(run([throttled])[0]) == ("rate_limit", True),
        )

        for status, retryable in (
            (400, False),
            (403, False),
            (404, False),
            (408, True),
            (410, False),
            (500, True),
            (503, True),
        ):
            check(
                f"media HTTP {status}",
                outcome(run([Response(status)])[0]) == ("http_status", retryable),
            )
        results, _api, _plain, _out = run(
            [Response(404), Response()], blobs=pair
        )
        check(
            "media isolates one failure",
            [outcome(results, i) for i in (0, 1)]
            == [("http_status", False), ("ok",)],
        )

        _PENDING_UPLOADS.add("b1")
        check(
            "media holds a half-uploaded picture",
            outcome(run([Response(404)])[0]) == ("not_uploaded", True),
        )
        check(
            "media still tries a half-uploaded picture",
            outcome(run([Response()])[0]) == ("ok",),
        )
        _PENDING_UPLOADS.clear()
        check(
            "media holds a blob with no server id",
            outcome(run([], blobs=[blob(server_id=None)])[0])
            == ("not_uploaded", True),
        )
        check(
            "media holds a picture that left the note",
            outcome(run([], live=[])[0]) == ("gone", True)
            and outcome(run([], live=[blob(deleted=True)])[0]) == ("gone", True),
        )

        for label, location in (
            ("plain http", "http://lh3.example.test/pic"),
            ("no location", None),
        ):
            check(
                f"media refuses a redirect with {label}",
                outcome(run([redirect(location)])[0]) == ("protocol", True),
            )
        check(
            "media refuses a downgrade on a later hop",
            outcome(
                run([redirect()], [redirect("http://lh3.example.test/x")])[0]
            )
            == ("protocol", True),
        )
        check(
            "media bounds redirects",
            outcome(run([redirect()], [redirect()] * _MEDIA_MAX_HOPS)[0])
            == ("protocol", True),
        )
        check(
            "media treats a sign-in page as auth",
            outcome(run([redirect("https://accounts.google.com/x")])[0])
            == ("auth", True),
        )

        wrong = {"content-length": str(len(body) + 1)}
        results, _api, _plain, out_dir = run([Response(headers=wrong)])
        check(
            "media refuses a short download",
            outcome(results) == ("incomplete", True)
            and os.listdir(out_dir) == [],
        )
        check(
            "media refuses an empty download",
            outcome(run([Response(chunks=())])[0]) == ("incomplete", True),
        )
        encoded = {"content-length": "3", "content-encoding": "gzip"}
        check(
            "media ignores an encoded length",
            outcome(run([Response(headers=encoded)])[0]) == ("ok",),
        )
        check(
            "media refuses a declared oversize",
            outcome(run([Response(headers=length)], limit=len(body))[0])
            == ("too_large", False),
        )
        results, _api, _plain, out_dir = run(
            [Response(chunks=(body, body))], limit=len(body) + 1
        )
        check(
            "media stops at the size limit",
            outcome(results) == ("too_large", False)
            and os.listdir(out_dir) == [],
        )
        check(
            "media stops at the time budget",
            outcome(run([], deadline=time.monotonic() - 1)[0])
            == ("timeout", True),
        )

        def raised(name, module="requests.exceptions"):
            kind = type(name, (OSError,), {"__module__": module})
            return kind(f"Max retries exceeded with url: {signed} {token}")

        for error, expected in (
            (raised("ConnectionError"), "network"),
            (raised("ReadTimeout"), "timeout"),
            (raised("ChunkedEncodingError"), "incomplete"),
            (raised("DiskFull", "builtins"), "io"),
            (ValueError(signed), "internal"),
        ):
            results = run([redirect()], [Response(chunks=(body, error))])[0]
            check(
                f"media maps {type(error).__name__}",
                outcome(results) == (expected, True),
            )
            check(
                f"media hides the link from {type(error).__name__}",
                "signed-secret" not in json.dumps(results)
                and token not in json.dumps(results),
            )
    finally:
        time.sleep = real_sleep
        _PENDING_UPLOADS.clear()

    swapped = Thing(title="t", text="", blobs=[blob("b1")])
    expect = content_of(swapped)
    check(
        "decide_archive attachment ids match",
        decide_archive(swapped, expect, 1, ["b1"]) == ("proceed", True),
    )
    check(
        "decide_archive refuses a swapped picture",
        decide_archive(swapped, expect, 1, ["b2"]) == ("changed", False),
    )

    request = {
        "protocol": 1,
        "op": "media",
        "email": "t@example.com",
        "master_token": token,
        "device_id": "d",
        "state_path": "/nonexistent/state.json",
        "out_dir": tempfile.gettempdir(),
        "max_bytes": 10,
        "notes": [{"note_id": "n1", "attachment_ids": ["b1"]}],
    }
    for label, change in (
        ("rows", {"notes": [{"note_id": "n1"}]}),
        ("out_dir", {"out_dir": "/nonexistent/dir"}),
        ("max_bytes", {"max_bytes": 0}),
    ):
        try:
            op_media({**request, **change})
            check(f"media rejects bad {label}", False)
        except AdapterFail as exc:
            check(f"media rejects bad {label}", exc.kind == "protocol")


def _self_test_gkeepapi_blobs(check) -> None:  # type: ignore[no-untyped-def]
    """Blob fields and upload state against the real gkeepapi nodes."""
    import gkeepapi

    stamps = {
        "kind": "notes#timestamps",
        "created": "2026-12-14T21:30:12.000000Z",
        "updated": "2026-12-14T21:30:12.000000Z",
    }

    def node(node_id, kind, parent, **fields):
        return {
            "id": node_id,
            "serverId": f"s-{node_id}",
            "kind": "notes#node",
            "type": kind,
            "parentId": parent,
            "timestamps": stamps,
            "nodeSettings": {
                "newListItemPlacement": "BOTTOM",
                "graveyardState": "EXPANDED",
                "checkedListItemsPolicy": "GRAVEYARD",
            },
            "annotationsGroup": {"kind": "notes#annotationsGroup"},
            **fields,
        }

    def picture(node_id, uploaded):
        raw = {
            "kind": "notes#blob",
            "type": "IMAGE",
            "mimetype": "image/jpeg",
            "width": 4032,
            "height": 3024,
            "byte_size": 2048,
            "extracted_text": "TOTAL",
        }
        if uploaded is not None:
            raw["is_uploaded"] = uploaded
        return node(node_id, "BLOB", "n1", blob=raw)

    drawing = node(
        "b3",
        "BLOB",
        "n1",
        blob={
            "kind": "notes#blob",
            "type": "DRAWING",
            "drawingInfo": {
                "drawingId": "d1",
                "snapshotData": {
                    "kind": "notes#blob",
                    "type": "IMAGE",
                    "mimetype": "image/png",
                    "width": 800,
                    "height": 600,
                    "is_uploaded": False,
                },
            },
        },
    )
    _PENDING_UPLOADS.clear()
    keep = gkeepapi.Keep()
    keep._parseNodes(
        [
            node("n1", "NOTE", "root", title="Receipt"),
            picture("b1", True),
            picture("b2", False),
            drawing,
        ]
    )
    check("upload state is recorded", _PENDING_UPLOADS == {"b2", "b3"})

    note = keep.get("n1")
    rows = serialize_note(note)["attachments"]
    row = serialize_note(note)
    check(
        "serialize_note reports both times",
        (row["edited"], row["updated"])
        == ("2026-12-14T21:30:12Z", "2026-12-14T21:30:12Z"),
    )
    keep._parseNodes(
        [
            node(
                "n1",
                "NOTE",
                "root",
                title="Receipt",
                timestamps={
                    **stamps,
                    "updated": "2026-12-24T09:00:00.000000Z",
                    "userEdited": "2026-12-14T21:30:12.000000Z",
                },
            )
        ]
    )
    row = serialize_note(note)
    check(
        "a change without an edit moves only updated",
        (row["edited"], row["updated"])
        == ("2026-12-14T21:30:12Z", "2026-12-24T09:00:00Z"),
    )
    check(
        "serialize_note image fields",
        rows[0]
        == {
            "kind": "image",
            "extracted_text": "TOTAL",
            "id": "b1",
            "mimetype": "image/jpeg",
            "width": 4032,
            "height": 3024,
            "byte_size": 2048,
            "created": "2026-12-14T21:30:12Z",
        },
    )
    check(
        "serialize_note drawing fields",
        (rows[2]["kind"], rows[2]["width"], rows[2]["mimetype"])
        == ("drawing", 800, "image/png"),
    )
    check(
        "media url matches gkeepapi",
        _media_url(keep._media_api, note.blobs[2])
        == "https://keep.google.com/media/v2/s-n1/s-b3/d1",
    )

    # The cached state must survive the round trip gkeepapi itself loses.
    path = os.path.join(tempfile.mkdtemp(), "state.json")
    save_state(keep, path)
    state = load_state(path) or {}
    check(
        "upload state is cached",
        state.get(_PENDING_UPLOADS_KEY) == ["b2", "b3"],
    )
    restored = gkeepapi.Keep()
    restored.restore(state)
    check(
        "restoring the cache keeps upload state",
        _PENDING_UPLOADS == {"b2", "b3"}
        and len(live_blobs(restored.get("n1"))) == 3,
    )
    restored._parseNodes([picture("b2", True), picture("b1", None)])
    check("a finished upload is cleared", _PENDING_UPLOADS == {"b3"})
    _PENDING_UPLOADS.clear()


def _self_test_gkeepapi_sharing(check) -> None:  # type: ignore[no-untyped-def]
    """``shared`` across real cache reloads: no network and no account."""
    import gkeepapi

    peer = "peer@example.invalid"

    def note(note_id, **fields):
        return {
            "id": note_id,
            "serverId": f"s-{note_id}",
            "kind": "notes#node",
            "type": "NOTE",
            "parentId": "root",
            "timestamps": {
                "kind": "notes#timestamps",
                "created": "2026-12-14T21:30:12.000000Z",
                "updated": "2026-12-14T21:30:12.000000Z",
            },
            "nodeSettings": {
                "newListItemPlacement": "BOTTOM",
                "graveyardState": "EXPANDED",
                "checkedListItemsPolicy": "GRAVEYARD",
            },
            "annotationsGroup": {"kind": "notes#annotationsGroup"},
            "title": note_id,
            "sortValue": "1",
            **fields,
        }

    def every_note():
        return [
            note("private"),
            note("emptied", roleInfo=[], shareRequests=[]),
            note("pending", shareRequests=[{"email": peer, "type": "WR"}]),
            note("peer", roleInfo=[{"email": peer, "role": "W"}]),
            # gkeepapi drops an entry with no address.
            note("nameless", roleInfo=[{"role": "W"}]),
        ]

    everything = {
        "private": False,
        "emptied": False,
        "pending": True,
        "peer": True,
        "nameless": True,
    }

    class Server:
        """Answers ``changes``: a full download, or only what is queued."""

        def __init__(self):
            self.asked = []
            self.queued = []
            self.full = every_note()

        def changes(self, target_version=None, nodes=None, labels=None):
            self.asked.append(target_version)
            queued, self.queued = self.queued, []
            return {
                "toVersion": "v1",
                "truncated": False,
                "nodes": self.full if target_version is None else queued,
            }

    server = Server()
    path = os.path.join(tempfile.mkdtemp(), "state.json")
    request = {
        "protocol": 1,
        "op": "snapshot",
        "email": "t@example.com",
        "master_token": "secret",
        "device_id": "d",
        "state_path": path,
    }

    def snapshot():
        """One adapter run: nothing survives it but the cache file."""
        _SHARING.clear()
        return {row["id"]: row["shared"] for row in op_snapshot(request)["notes"]}

    def edit_cache(change):
        with open(path, encoding="utf-8") as handle:
            state = json.load(handle)
        change(state)
        with open(path, "w", encoding="utf-8") as handle:
            json.dump(state, handle)

    def payloads(keep):
        return {node.id: node.save() for node in keep.all()}

    class OfflineKeep(gkeepapi.Keep):
        def authenticate(self, _email, _token, state=None, sync=True, device_id=None):
            self._keep_api = server
            if state is not None:
                self.restore(state)
            self._sync_notes()

    real_keep = gkeepapi.Keep
    gkeepapi.Keep = OfflineKeep
    try:
        check("sharing from a full download", snapshot() == everything)
        for reload in (1, 2, 3):
            check(f"sharing after reload {reload}", snapshot() == everything)
        check("sharing reloads stay incremental", server.asked == [None] + ["v1"] * 3)
        check("sharing cache is private", os.stat(path).st_mode & 0o777 == 0o600)

        # Restoring the roles must not change what an edit sends.
        fresh = real_keep()
        fresh._parseNodes(every_note())
        cached = real_keep()
        cached.restore(load_state(path))
        check("sharing keeps the wire format", payloads(cached) == payloads(fresh))
        check("sharing restores the peer", cached.get("peer").collaborators.all() == [peer])
        check("sharing leaves notes clean", not cached._findDirtyNodes())

        server.queued = [
            note("private", roleInfo=[{"email": peer, "role": "W"}]),
            note("peer"),
        ]
        changed = {**everything, "private": True, "peer": False}
        check("sharing follows the server", snapshot() == changed)
        check("sharing keeps the update", snapshot() == changed)

        def damage(state):
            kept = state[_SHARING_KEY]
            del kept["private"]
            kept["emptied"] = {"roleInfo": "?", "shareRequests": []}
            kept["peer"] = {"roleInfo": []}

        edit_cache(damage)
        unknown = dict.fromkeys(everything, True)
        check("damaged sharing counts as shared", snapshot() == unknown)
        check("damaged sharing stays unknown", snapshot() == unknown)
        edit_cache(lambda state: state.pop(_SHARING_KEY))
        check("missing sharing counts as shared", snapshot() == unknown)
        server.queued = [note("private")]
        check(
            "a fresh answer settles lost sharing",
            snapshot() == {**unknown, "private": False},
        )

        for label, change in (
            ("unstamped", lambda state: state.pop(_STATE_GENERATION_KEY)),
            ("older", lambda state: state.update({_STATE_GENERATION_KEY: 1})),
        ):
            edit_cache(change)
            server.asked.clear()
            check(f"an {label} cache reads as none", load_state(path) is None)
            check(
                f"an {label} cache is dropped once",
                snapshot() == everything
                and snapshot() == everything
                and server.asked == [None, "v1"],
            )

        # The library refuses a role it does not know: nothing is guessed,
        # and no address reaches the error or the log.
        server.full = [note("private", roleInfo=[{"email": peer, "role": "?"}])]
        server.queued = list(server.full)
        log = io.StringIO()
        try:
            with contextlib.redirect_stderr(log):
                snapshot()
            check("an unknown role fails the snapshot", False)
        except AdapterFail as exc:
            check("an unknown role fails the snapshot", exc.kind == "protocol")
            check(
                "sharing never names a person",
                peer not in exc.message and peer not in log.getvalue(),
            )
    finally:
        gkeepapi.Keep = real_keep
        _SHARING.clear()

    class Bare:
        id = "bare"
        collaborators: list = []

    check("a note with no evidence is shared", is_shared(Bare()) is True)
    check("a note with no collaborators field is shared", is_shared(object()) is True)


def _self_test_gkeepapi_labels(check) -> None:  # type: ignore[no-untyped-def]
    """Labels across real cache reloads: no network and no account."""
    import gkeepapi

    stamps = _raw_note("x")[0]["timestamps"]
    gone = "2026-12-24T09:00:00.000000Z"

    def on(label_id, deleted=None):
        """One ``labelIds`` row, the way the server sends it."""
        return {"labelId": label_id, **({"deleted": deleted} if deleted else {})}

    def names(*known):
        """The account's labels: each one's id is its name's first letter."""
        return {
            "labels": [
                {
                    "mainId": name[0],
                    "name": name,
                    "timestamps": stamps,
                    "lastMerged": stamps["created"],
                }
                for name in known
            ]
        }

    class Server:
        """Sends each queued page in turn, then an empty one."""

        def __init__(self):
            self.pages = []
            self.sent = []

        def changes(self, target_version=None, nodes=None, labels=None):
            self.sent.extend(nodes or [])
            page = self.pages.pop(0) if self.pages else {}
            return {"toVersion": "v1", "truncated": bool(self.pages), **page}

    server = Server()
    path = os.path.join(tempfile.mkdtemp(), "state.json")

    class OfflineKeep(gkeepapi.Keep):
        def authenticate(self, _email, _token, state=None, sync=True, device_id=None):
            self._keep_api = server
            if state is not None:
                self.restore(state)
            self._sync_notes()

    def snapshot(*pages):
        """One adapter run: the labels of each note, by its id."""
        _SHARING.clear()
        server.pages = list(pages)
        request = {
            "email": "t@example.com",
            "master_token": "secret",
            "device_id": "d",
            "state_path": path,
        }
        return {row["id"]: row["labels"] for row in op_snapshot(request)["notes"]}

    def uploads(rows):
        """What an edit sends about a note's labels."""
        keep = real_keep()
        keep._parseUserInfo(names("errand", "plan"))
        keep._parseNodes(_raw_note("n", labelIds=rows))
        return keep.get("n").save().get("labelIds")

    real_keep = gkeepapi.Keep
    gkeepapi.Keep = OfflineKeep
    try:
        everyone = names("errand", "plan")
        note = _raw_note(
            "n", labelIds=[on("e", _NEVER), on("p", gone)], title="n"
        )
        first = snapshot({"userInfo": everyone, "nodes": note})
        check("a removed label is gone", first == {"n": ["errand"]})
        check("a removed label stays gone", snapshot() == {"n": ["errand"]})
        fresh = _raw_note("n", labelIds=[on("e", gone), on("p")])
        check(
            "labels follow the server",
            snapshot({"nodes": fresh}) == {"n": ["plan"]}
            and snapshot() == {"n": ["plan"]},
        )
        bare = _raw_note("n", labelIds=[on("e", gone), on("p", gone)])
        check(
            "a note can lose its last label",
            snapshot({"nodes": bare}) == {"n": []} and snapshot() == {"n": []},
        )

        # The name of a label can be on a later page than its note, and a
        # killed run leaves only the first page in the cache.
        os.unlink(path)
        early = _raw_note("n", labelIds=[on("e"), on("p", _NEVER)])
        check("a label without a name", snapshot({"nodes": early}) == {"n": []})
        check("a nameless label is saved", snapshot() == {"n": []})
        check(
            "a label gets its name after a reload",
            snapshot({"userInfo": everyone}, {"nodes": []})
            == {"n": ["errand", "plan"]},
        )

        kept = [on("e", _NEVER), on("p", _NEVER)]
        check("labels keep the wire format", uploads(kept) == kept)
        check(
            "an upload never brings a removed label back",
            uploads([on("e", _NEVER), on("p", gone)]) == [on("e", _NEVER)],
        )
        cached = real_keep()
        cached.restore(load_state(path))
        note = cached.get("n")
        check("labels leave notes clean", not cached._findDirtyNodes())
        check("cached labels are sent as before", note.save()["labelIds"] == kept)
        # A dump ends each list with the dirty flag, which has to survive.
        note.labels._dirty = True
        restored = real_keep()
        restored.restore(cached.dump())
        check("the dirty flag survives", restored.get("n").labels.dirty is True)
        check("reading labels sends nothing", server.sent == [])
    finally:
        gkeepapi.Keep = real_keep
        _SHARING.clear()


def _raw_note(note_id: str, **fields: object) -> list[dict]:
    """A note and its text, the way the server sends them."""

    def node(node_id: str, kind: str, parent: str, **fields: object) -> dict:
        return {
            "id": node_id,
            "serverId": f"s-{node_id}",
            "kind": "notes#node",
            "type": kind,
            "parentId": parent,
            "timestamps": {
                "kind": "notes#timestamps",
                "created": "2026-12-14T21:30:12.000000Z",
                "updated": "2026-12-14T21:30:12.000000Z",
            },
            "nodeSettings": {
                "newListItemPlacement": "BOTTOM",
                "graveyardState": "EXPANDED",
                "checkedListItemsPolicy": "GRAVEYARD",
            },
            "annotationsGroup": {"kind": "notes#annotationsGroup"},
            "sortValue": "1",
            **fields,
        }

    return [
        node(note_id, "NOTE", "root", **{"title": note_id, **fields}),
        node(f"{note_id}-text", "LIST_ITEM", note_id, text="body", checked=False),
    ]


def _self_test_gkeepapi_download(check) -> None:  # type: ignore[no-untyped-def]
    """A long download with the real library, against Google's rate limit.

    The clock is a fake one, so minutes pass at once. How many pages a real
    account has is not known; the limit is the one Google names in its error.
    """
    import fcntl

    import gkeepapi
    from gkeepapi import exception as gkeep_exception

    limit = 150
    peer = {"email": "peer@example.invalid", "role": "W"}
    clock = [1000.0]
    naps: list[float] = []
    on_sleep: list = []

    def sleep(seconds):
        naps.append(seconds)
        clock[0] += seconds
        for action in on_sleep:
            action()

    class Server:
        """A Keep that sends one node a page, and counts requests like Google."""

        def __init__(self, notes):
            rows = []
            for number in range(notes):
                shared = {"roleInfo": [peer]} if number % 7 == 0 else {}
                labels = {"labelIds": [{"labelId": "l1"}]} if number % 5 == 0 else {}
                rows.extend(_raw_note(f"n{number}", **shared, **labels))
            self.rows = rows
            self.times = []
            self.sent = []
            self.edits = []
            self.break_at = {}

        def changes(self, target_version=None, nodes=None, labels=None):
            clock[0] += 0.3
            self.times = [at for at in self.times if clock[0] - at < 60]
            self.times.append(clock[0])
            page = int(target_version or 0)
            if page in self.break_at:
                raise self.break_at.pop(page)
            if len(self.times) > limit:
                raise gkeep_exception.APIException(429, {"code": 429})
            self.edits.extend(nodes or [])
            self.sent.append(page)
            response = {
                "toVersion": str(min(page + 1, len(self.rows))),
                "truncated": page + 1 < len(self.rows),
                "nodes": self.rows[page : page + 1],
            }
            if page == 0:
                response["userInfo"] = {
                    "labels": [
                        {
                            "mainId": "l1",
                            "name": "errand",
                            "timestamps": self.rows[0]["timestamps"],
                            "lastMerged": self.rows[0]["timestamps"]["created"],
                        }
                    ]
                }
            return response

    server = Server(0)

    class OfflineKeep(gkeepapi.Keep):
        def __init__(self):
            super().__init__()
            self._keep_api = server

        def authenticate(self, _email, _token, state=None, sync=True, device_id=None):
            if state is not None:
                self.restore(state)
            self._sync_notes()

    def start(notes):
        """A new account of that many notes, and no cache."""
        nonlocal server, path
        server = Server(notes)
        path = os.path.join(tempfile.mkdtemp(), "gkeep", "state.json")

    def run(op, budget, **fields):
        """One adapter run: its response, or how it failed."""
        _SHARING.clear()
        naps.clear()
        try:
            return op(
                {
                    "email": "t@example.com",
                    "master_token": "secret",
                    "device_id": "d",
                    "state_path": path,
                    "budget_secs": budget,
                    **fields,
                }
            )
        except AdapterFail as fail:
            return fail

    def snapshot(budget=225):
        result = run(op_snapshot, budget)
        return result if isinstance(result, AdapterFail) else result["notes"]

    def complete(result):
        """Whether every page came once and every note is whole."""
        return (
            isinstance(result, list)
            and server.sent[: len(server.rows)] == list(range(len(server.rows)))
            and len(result) * 2 == len(server.rows)
            and all(
                note["content"]["text"] == "body"
                and note["shared"] == (int(note["id"][1:]) % 7 == 0)
                and note["labels"]
                == (["errand"] if int(note["id"][1:]) % 5 == 0 else [])
                for note in result
            )
        )

    def kept_version():
        return int((load_state(path) or {}).get("keep_version") or 0)

    path = ""
    real = (gkeepapi.Keep, time.sleep, time.monotonic)
    gkeepapi.Keep = OfflineKeep
    time.sleep = sleep  # type: ignore[assignment]
    time.monotonic = lambda: clock[0]  # type: ignore[assignment]
    try:
        start(60)
        check("a download below the limit never waits", complete(snapshot()))
        check("no nap below the limit", naps == [])
        check("the cache lock is private", os.stat(f"{path}.lock").st_mode & 0o777 == 0o600)

        start(190)
        check("a download above the limit gets through", complete(snapshot()))
        check("it waits a whole window each time", naps == [60.0, 60.0])
        asked = len(server.sent)
        check("the next run only asks for news", complete(snapshot()))
        check("one request brings the news", len(server.sent) == asked + 1)

        # `status -r` has 30 s in all: too little to wait for anything.
        start(190)
        failed = snapshot(22)
        check("a short run does not wait", naps == [])
        check(
            "a short run says how far it got",
            isinstance(failed, AdapterFail)
            and failed.kind == "rate_limit"
            and "after 150 page(s)" in failed.message,
        )
        check("a short run keeps its pages", kept_version() == 150)
        clock[0] += 3600
        check("the next run gets on", isinstance(snapshot(22), AdapterFail))
        clock[0] += 3600
        check("a download over three runs is whole", complete(snapshot(22)))

        start(20)
        server.break_at = {0: gkeep_exception.APIException(429, {"code": 429})}
        failed = snapshot()
        check(
            "a limit on the first request is reported at once",
            isinstance(failed, AdapterFail)
            and failed.kind == "rate_limit"
            and naps == []
            and not os.path.exists(path),
        )
        server.break_at = {7: ConnectionError("cable")}
        failed = snapshot()
        check(
            "an outage keeps the pages",
            isinstance(failed, AdapterFail)
            and failed.kind == "network"
            and kept_version() == 7,
        )
        check("the pages are whole after an outage", complete(snapshot()))

        # Nothing runs any more once the adapter is killed.
        start(60)
        server.break_at = {80: KeyboardInterrupt()}
        try:
            snapshot()
            check("a killed run ends", False)
        except KeyboardInterrupt:
            check("a killed run keeps its older pages", 40 <= kept_version() < 80)

        # The library calls an edit sent before Google has it.
        start(1)
        note = snapshot()[0]
        server.break_at = {}
        fetch = server.changes

        def refuse_edits(target_version=None, nodes=None, labels=None):
            if nodes:
                raise gkeep_exception.APIException(429, {"code": 429})
            return fetch(target_version, nodes, labels)

        server.changes = refuse_edits
        failed = run(
            op_archive, 225, notes=[{"id": "n0", "expect": note["content"]}]
        )
        check(
            "a refused edit is reported",
            isinstance(failed, AdapterFail) and failed.kind == "rate_limit",
        )
        kept = [row for row in load_state(path)["nodes"] if row["id"] == "n0"]
        check("a refused edit stays out of the cache", kept[0]["isArchived"] is False)

        # Another run is busy with the cache.
        start(5)
        os.makedirs(os.path.dirname(path))
        other = os.open(f"{path}.lock", os.O_RDWR | os.O_CREAT, 0o600)
        fcntl.flock(other, fcntl.LOCK_EX)
        failed = snapshot(22)
        check(
            "a second download does not start",
            isinstance(failed, AdapterFail)
            and failed.kind == "lock"
            and server.sent == [],
        )
        check("it waits as long as it may", 21 <= sum(naps) <= 23)
        on_sleep.append(lambda: len(naps) == 8 and os.close(other))
        check("a second run goes on after the first", complete(snapshot(22)))
        check("it starts right away then", len(naps) == 8)
    finally:
        gkeepapi.Keep, time.sleep, time.monotonic = real  # type: ignore[misc]
        _SHARING.clear()


def _self_test_gkeepapi_retitle(check) -> None:  # type: ignore[no-untyped-def]
    """``retitle`` with the real library: no network and no account."""
    import gkeepapi

    class Server:
        """A Keep that takes edits, except for the titles it is told to keep."""

        def __init__(self):
            self.nodes = {}
            self.sent = []
            self.stubborn = set()

        def add(self, rows):
            self.nodes.update({row["id"]: row for row in rows})

        def changes(self, target_version=None, nodes=None, labels=None):
            edits = [dict(edit) for edit in nodes or []]
            self.sent.extend(edits)
            for edit in edits:
                kept = self.nodes[edit["id"]]
                if edit["id"] not in self.stubborn:
                    kept.update(edit)
            return {
                "toVersion": "v1",
                "truncated": False,
                "nodes": list(self.nodes.values()),
            }

    server = Server()
    peer = {"email": "peer@example.invalid", "role": "W"}
    server.add(_raw_note("plain"))
    server.add(_raw_note("shared", roleInfo=[peer]))
    server.add(_raw_note("stubborn"))
    server.add(_raw_note("untitled", title=""))
    server.add(_raw_note("wrong"))
    server.stubborn.add("stubborn")
    path = os.path.join(tempfile.mkdtemp(), "state.json")

    class OfflineKeep(gkeepapi.Keep):
        def authenticate(self, _email, _token, state=None, sync=True, device_id=None):
            self._keep_api = server
            if state is not None:
                self.restore(state)
            self._sync_notes()

    def retitle(*rows):
        """One adapter run. Returns each note's status."""
        _SHARING.clear()
        server.sent.clear()
        response = op_retitle(
            {
                "protocol": 1,
                "op": "retitle",
                "email": "t@example.com",
                "master_token": "secret",
                "device_id": "d",
                "state_path": path,
                "notes": [
                    {"id": note_id, "expect_title": expect, "title": title}
                    for note_id, expect, title in rows
                ],
            }
        )
        return {row["id"]: row["status"] for row in response["results"]}

    real_keep = gkeepapi.Keep
    gkeepapi.Keep = OfflineKeep
    try:
        # The body changed after Bob read the note. That is no reason to stop.
        server.nodes["plain-text"]["text"] = "body, edited on the phone"
        check(
            "retitle outcomes",
            retitle(
                ("plain", "plain", "⏳ plain"),
                ("shared", "shared", "⏳ shared"),
                ("stubborn", "stubborn", "⏳ stubborn"),
                ("untitled", "", "⏳"),
                ("wrong", "what it was", "⏳ what it was"),
                ("gone", "gone", "⏳ gone"),
            )
            == {
                "plain": "retitled",
                "shared": "shared",
                "stubborn": "error",
                "untitled": "retitled",
                "wrong": "changed",
                "gone": "missing",
            },
        )
        titles = {key: row.get("title") for key, row in server.nodes.items()}
        check("retitle changes the title in Keep", titles["plain"] == "⏳ plain")
        check("retitle marks an untitled note", titles["untitled"] == "⏳")
        check(
            "retitle leaves the others alone",
            (titles["shared"], titles["wrong"]) == ("shared", "wrong"),
        )
        check(
            "retitle sends no note bodies",
            {row["id"] for row in server.sent} == {"plain", "stubborn", "untitled"}
            and server.nodes["plain-text"]["text"] == "body, edited on the phone",
        )
        check(
            "a title that is there already is not sent again",
            retitle(("plain", "plain", "⏳ plain")) == {"plain": "retitled"}
            and not server.sent,
        )
    finally:
        gkeepapi.Keep = real_keep
        _SHARING.clear()


def self_test() -> int:
    """Exercise the offline paths: no network and no Keep account."""
    failures: list[str] = []

    def check(label: str, condition: bool) -> None:
        if not condition:
            failures.append(label)

    class Item:
        def __init__(
            self,
            text: str,
            checked: bool = False,
            indented: bool = False,
            deleted: bool = False,
            trashed: bool = False,
        ) -> None:
            self.text = text
            self.checked = checked
            self.indented = indented
            self.deleted = deleted
            self.trashed = trashed

    class StubNote:
        def __init__(self, title: str, text: str) -> None:
            self.title = title
            self.text = text

    class StubList:
        def __init__(self, title: str, items: list) -> None:
            self.title = title
            self.items = items

    note = StubNote("Call dentist", "They close at 5")
    check(
        "content_of note",
        content_of(note)
        == {"title": "Call dentist", "text": "They close at 5", "items": []},
    )

    items = [
        Item("wood screws"),
        Item("sandpaper", checked=True),
        Item("nested", indented=True),
        Item("gone", deleted=True),
        Item("binned", trashed=True),
    ]
    listing = StubList("Hardware store", items)
    content = content_of(listing)
    check("content_of list title", content["title"] == "Hardware store")
    check("content_of list text is empty", content["text"] == "")
    check(
        "content_of list items",
        content["items"]
        == [
            {"text": "wood screws", "checked": False, "indented": False},
            {"text": "sandpaper", "checked": True, "indented": False},
            {"text": "nested", "checked": False, "indented": True},
        ],
    )

    expect = content_of(listing)
    status, proceed = decide_archive(listing, expect)
    check("decide_archive proceed", (status, proceed) == ("proceed", True))
    check(
        "decide_archive changed",
        decide_archive(listing, {"title": "x", "text": "", "items": []})
        == ("changed", False),
    )
    listing.archived = True  # type: ignore[attr-defined]
    check(
        "decide_archive already_archived",
        decide_archive(listing, expect) == ("already_archived", False),
    )
    check("decide_archive missing", decide_archive(None, expect)[0] == "missing")

    check("decide_retitle missing", decide_retitle(None, "a", "b")[0] == "missing")
    for flag in ("trashed", "deleted"):
        gone = StubNote("a", "")
        setattr(gone, flag, True)
        check(
            f"decide_retitle {flag}",
            decide_retitle(gone, "a", "b") == ("missing", False),
        )
    # Nothing is known about who has this note, so it counts as shared.
    check(
        "decide_retitle shared",
        decide_retitle(StubNote("a", ""), "a", "b") == ("shared", False),
    )
    for label, rows in (
        ("no list", None),
        ("no title", [{"id": "n", "expect_title": "a"}]),
        ("no expect_title", [{"id": "n", "title": "a"}]),
        ("no id", [{"expect_title": "a", "title": "b"}]),
    ):
        try:
            op_retitle(
                {
                    "email": "t@example.com",
                    "master_token": "secret",
                    "device_id": "d",
                    "state_path": "/nonexistent/state.json",
                    "notes": rows,
                }
            )
            check(f"retitle request with {label}", False)
        except AdapterFail as exc:
            check(f"retitle request with {label}", exc.kind == "protocol")

    guarded = StubList("Hardware store", items)
    guarded_expect = content_of(guarded)
    check(
        "decide_archive attachment match",
        decide_archive(guarded, guarded_expect, 0) == ("proceed", True),
    )
    check(
        "decide_archive attachment mismatch",
        decide_archive(guarded, guarded_expect, 1) == ("changed", False),
    )
    check(
        "decide_archive no attachment guard",
        decide_archive(guarded, guarded_expect) == ("proceed", True),
    )

    class StubLink:
        def __init__(self, url, title=""):
            self.url = url
            self.title = title

    class StubAnnotations:
        def __init__(self, links):
            self.links = links

    class StubShared:
        def __init__(self, links=(), blobs=()):
            self.id = "shared-1"
            self.title = ""
            self.text = "https://example.com/post"
            self.items = []
            self.blobs = list(blobs)
            self.pinned = False
            self.archived = False
            self.trashed = False
            self.deleted = False
            self.labels = []
            self.collaborators = []
            self.annotations = StubAnnotations(list(links))
            self.url = None
            self.timestamps = None

    linked = StubShared(
        [StubLink("https://example.com/post", "Example Post")]
    )
    serialized = serialize_note(linked)
    check(
        "serialize_note links",
        serialized["links"]
        == [{"url": "https://example.com/post", "title": "Example Post"}],
    )
    check(
        "serialize_note no annotations",
        serialize_note(StubShared())["links"] == [],
    )
    check(
        "serialize_note skips empty urls",
        serialize_note(StubShared([StubLink("")]))["links"] == [],
    )

    try:
        validate_request({"protocol": 999, "op": "ping"})
        check("protocol-version rejection", False)
    except AdapterFail as exc:
        check("protocol-version rejection", exc.kind == "protocol")

    try:
        validate_request({"protocol": 1, "op": "bogus"})
        check("unknown-op rejection", False)
    except AdapterFail as exc:
        check("unknown-op rejection", exc.kind == "protocol")

    try:
        validate_request({"protocol": 1, "op": "ping"})
    except AdapterFail:
        check("valid request passes", False)

    response = fail_response("auth", "bad token")
    check(
        "error-response shape",
        response
        == {"ok": False, "error": {"kind": "auth", "message": "bad token"}},
    )

    kind, _message = classify_error(ImportError("no module gkeepapi"))
    check("dependency mapping", kind == "dependency")

    # Built like gkeepapi's own: the answer is the first argument.
    login_error = type("LoginException", (Exception,), {})
    browser_error = type("BrowserLoginRequiredException", (login_error,), {})
    for exc in (
        login_error("BadAuthentication"),
        login_error("BadAuthentication", None),
        login_error("NeedsBrowser"),
        browser_error("https://accounts.example.test/"),
    ):
        check(f"{exc!r} is auth", classify_error(exc)[0] == "auth")
    for exc in (
        login_error("Unknown IssueToken error"),
        login_error("ServiceUnavailable"),
    ):
        check(
            f"{exc!r} is signin",
            classify_error(exc)
            == ("signin", f"Google did not finish the sign-in: {exc.args[0]}"),
        )
    for exc in (login_error(), login_error(None), login_error("")):
        kind, message = classify_error(exc)
        check(
            f"{exc!r} is signin without a reason",
            kind == "signin" and message.endswith(": no reason given"),
        )

    ping = op_ping({"protocol": 1, "op": "ping"})
    check(
        "ping shape",
        ping.get("ok") is True
        and ping.get("protocol") == PROTOCOL_VERSION
        and all(key in ping for key in ("python", "gkeepapi", "gpsoauth")),
    )

    check(
        "token scrubbing",
        scrub("token aas_et/secret here", ["aas_et/secret"])
        == "token <redacted> here",
    )

    class UnknownBlob:
        pass

    class NoneBlob:
        blob = None

    check("unknown attachment kind is other", _attachment_kind(object()) == "other")
    check(
        "none attachment kind is other",
        _attachment_kind(type("B", (), {})()) == "other",
    )
    check("unknown blob instance is other", _attachment_kind(UnknownBlob()) == "other")

    try:
        validate_request({"protocol": 1, "op": ["ping"]})
        check("non-string op rejection", False)
    except AdapterFail as exc:
        check("non-string op rejection", exc.kind == "protocol")

    check(
        "missing package version is unknown",
        _package_version("definitely-not-a-real-package-xyz") == "unknown",
    )

    secret = "aas_et/self-test-secret"
    try:
        raise ValueError(f"boom {secret}")
    except ValueError as exc:
        buf = io.StringIO()
        with contextlib.redirect_stderr(buf):
            internal = _report_internal(exc, [secret])
        captured = buf.getvalue()
        check(
            "internal error response shape",
            isinstance(internal, AdapterFail)
            and internal.kind == "internal"
            and "<redacted>" in internal.message
            and secret not in internal.message,
        )
        check(
            "internal traceback is scrubbed",
            "<redacted>" in captured and secret not in captured,
        )
        check(
            "internal stderr is not empty",
            "ValueError" in captured or "Traceback" in captured,
        )

    _self_test_media(check)
    if gkeepapi_patch_error is None:
        _self_test_gkeepapi_blobs(check)
        _self_test_gkeepapi_sharing(check)
        _self_test_gkeepapi_labels(check)
        _self_test_gkeepapi_download(check)
        _self_test_gkeepapi_retitle(check)

    check("_parent_alive self", _parent_alive(os.getpid()) is True)
    import subprocess

    with subprocess.Popen(["true"]) as child:
        dead_pid = child.pid
    # Reaped after context exit.
    check("_parent_alive dead", _parent_alive(dead_pid) is False)

    def _http_error(code: int, payload: object, message: str) -> Exception:
        # Mimic gkeepapi APIException: the payload rides along in args.
        exc = Exception(message)
        exc.code = code  # type: ignore[attr-defined]
        exc.args = (message, payload)
        return exc

    rate_payload = {
        "error": {
            "code": 403,
            "errors": [{"reason": "rateLimitExceeded"}],
        }
    }
    user_rate_payload = {
        "error": {
            "code": 403,
            "errors": [{"reason": "userRateLimitExceeded"}],
        }
    }
    rate_403 = _http_error(403, rate_payload, "forbidden")
    user_rate_403 = _http_error(403, user_rate_payload, "forbidden")
    message_rate_403 = _http_error(403, {"error": {"code": 403}}, "Rate limit exceeded")
    plain_403 = _http_error(403, {"error": {"code": 403}}, "forbidden")
    plain_401 = _http_error(401, {"error": {"code": 401}}, "unauthorized")
    check("403 rateLimitExceeded is rate_limit", classify_error(rate_403)[0] == "rate_limit")
    check(
        "403 userRateLimitExceeded is rate_limit",
        classify_error(user_rate_403)[0] == "rate_limit",
    )
    check(
        "403 rate-limit message is rate_limit",
        classify_error(message_rate_403)[0] == "rate_limit",
    )
    check("plain 403 is auth", classify_error(plain_403)[0] == "auth")
    check("plain 401 is auth", classify_error(plain_401)[0] == "auth")
    limited_login = login_error("Rate limit exceeded")
    limited_login.code = 403
    check(
        "a rate limit comes before a failed sign-in",
        classify_error(limited_login)[0] == "rate_limit",
    )

    try:
        import gkeepapi as _gkeepapi_for_test
    except ImportError:
        _gkeepapi_for_test = None  # type: ignore[assignment]

    if _gkeepapi_for_test is None:
        check("gkeepapi importable for 429 tests", False)
    elif gkeepapi_patch_error is not None:
        check(f"429 patch active ({gkeepapi_patch_error})", False)
    else:
        from gkeepapi import exception as _gexc

        class _CannedResponse:
            def __init__(self, payload: dict) -> None:
                self._payload = payload

            def json(self) -> dict:
                return self._payload

        class _CannedAuth:
            def __init__(self) -> None:
                self.refreshes = 0

            def refresh(self) -> None:
                self.refreshes += 1

            def getAuthToken(self) -> str:
                return "token"

        class _CannedAPI:
            RETRY_CNT = 2

            def __init__(self, script: list) -> None:
                self._script = list(script)
                self._auth = _CannedAuth()
                self.calls = 0

            def _send(self, **kwargs: object) -> _CannedResponse:
                self.calls += 1
                return _CannedResponse(self._script.pop(0))

        ok_payload: dict = {"items": []}
        err_429 = {
            "error": {
                "code": 429,
                "message": "Rate exceeded",
                "errors": [{"reason": "rateLimitExceeded"}],
            }
        }
        err_401 = {"error": {"code": 401, "message": "Unauthorized"}}

        real_sleep = time.sleep
        slept: list[float] = []
        time.sleep = slept.append  # type: ignore[method-assign]
        try:
            api = _CannedAPI([err_429, err_429, err_429])
            try:
                _gkeepapi_for_test.API.send(api)
                check("429 x3 raises", False)
            except _gexc.APIException as exc:
                check("429 x3 raises", exc.code == 429)
                check(
                    "429 x3 maps to rate_limit",
                    classify_error(exc)[0] == "rate_limit",
                )
            check("429 x3 makes 3 attempts", api.calls == 3)
            check("429 x3 sleeps 2s then 4s", slept == [2.0, 4.0])

            slept.clear()
            api_ok = _CannedAPI([err_429, ok_payload])
            check(
                "429 then success",
                _gkeepapi_for_test.API.send(api_ok) == ok_payload,
            )
            check("429 then success sleeps once", slept == [2.0])

            api_auth = _CannedAPI([err_401, ok_payload])
            check(
                "401 still refreshes and retries",
                _gkeepapi_for_test.API.send(api_auth) == ok_payload
                and api_auth._auth.refreshes == 1,
            )
        finally:
            time.sleep = real_sleep

        import tempfile as _tempfile

        real_keep_cls = _gkeepapi_for_test.Keep

        def _run_connect(
            first_error: Exception, with_state: bool
        ) -> tuple[object, dict]:
            state = {"instances": 0, "authenticates": 0}

            class _FakeKeep:
                def __init__(self, *args: object, **kwargs: object) -> None:
                    state["instances"] += 1
                    self._keep_api = _gkeepapi_for_test.KeepAPI()

                def authenticate(
                    self, *args: object, **kwargs: object
                ) -> None:
                    state["authenticates"] += 1
                    if state["authenticates"] == 1:
                        raise first_error

                def dump(self) -> dict:
                    return {"stub": True}

            _gkeepapi_for_test.Keep = _FakeKeep
            tmp = _tempfile.mkdtemp()
            state_path = os.path.join(tmp, "state.json")
            if with_state:
                with open(state_path, "w", encoding="utf-8") as handle:
                    json.dump(
                        {_STATE_GENERATION_KEY: _STATE_GENERATION}, handle
                    )
            auth = {
                "email": "t@example.com",
                "master_token": "secret",
                "device_id": "d",
                "state_path": state_path,
                "deadline": time.monotonic(),
            }
            try:
                keep, _secrets = connect(auth)
                return (keep, state)
            except Exception as exc:
                return (exc, state)
            finally:
                _gkeepapi_for_test.Keep = real_keep_cls

        outcome, seen = _run_connect(ConnectionError("blip"), True)
        check("network blip raises", isinstance(outcome, ConnectionError))
        check("network blip never retries stateless", seen["instances"] == 1)

        for answer, kind in (
            ("BadAuthentication", "auth"),
            ("Unknown IssueToken error", "signin"),
            (None, "signin"),
        ):
            outcome, seen = _run_connect(_gexc.LoginException(answer), True)
            check(
                f"sign-in answer {answer!r} is {kind}",
                isinstance(outcome, _gexc.LoginException)
                and classify_error(outcome)[0] == kind,
            )
            check(
                f"sign-in answer {answer!r} is asked for once",
                seen == {"instances": 1, "authenticates": 1},
            )

        resync_error = type("ResyncRequiredException", (Exception,), {})(
            "resync demanded"
        )
        outcome, seen = _run_connect(resync_error, True)
        check(
            "resync retries stateless once",
            not isinstance(outcome, Exception) and seen["instances"] == 2,
        )

        real_save_state = save_state
        saves = {"count": 0}

        def _counting_save(keep: object, path: str) -> None:
            saves["count"] += 1
            real_save_state(keep, path)

        class _SnapKeep:
            _keep_api = _gkeepapi_for_test.KeepAPI()

            def authenticate(
                self, *args: object, **kwargs: object
            ) -> None:
                return None

            def find(self, **kwargs: object) -> list:
                return []

            def dump(self) -> dict:
                return {"stub": True}

        globals()["save_state"] = _counting_save
        _gkeepapi_for_test.Keep = _SnapKeep
        try:
            tmp = _tempfile.mkdtemp()
            response = op_snapshot(
                {
                    "protocol": 1,
                    "op": "snapshot",
                    "email": "t@example.com",
                    "master_token": "secret",
                    "device_id": "d",
                    "state_path": os.path.join(tmp, "state.json"),
                }
            )
            check("snapshot ok", response.get("ok") is True)
            check("snapshot saves state once", saves["count"] == 1)
        finally:
            globals()["save_state"] = real_save_state
            _gkeepapi_for_test.Keep = real_keep_cls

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
        print(json.dumps(fail_response("internal", f"could not read stdin: {exc}")))
        return 0
    try:
        data = json.loads(raw)
    except ValueError as exc:
        print(
            json.dumps(
                fail_response("protocol", f"adapter request was not valid JSON: {exc}")
            )
        )
        return 0
    try:
        print(json.dumps(dispatch(validate_request(data))))
        return 0
    except AdapterFail as fail:
        print(json.dumps(fail_response(fail.kind, fail.message)))
        return 0
    except Exception as exc:  # noqa: BLE001 - unexpected: traceback + ok:false
        secrets: list[str] = []
        if isinstance(data, dict):
            for key in ("master_token", "oauth_token"):
                value = data.get(key)
                if isinstance(value, str) and value:
                    secrets.append(value)
        kind, message = classify_error(exc)
        if kind == "internal":
            sys.stderr.write(scrub(traceback.format_exc(), secrets))
            sys.stderr.write("\n")
        print(json.dumps(fail_response(kind, scrub(message, secrets))))
        return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
