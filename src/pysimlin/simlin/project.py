"""Project class for loading, editing, and saving system dynamics models.

pattern: Imperative Shell

A ``Project`` wraps the engine handle and, when opened from or saved to a
file, owns that file: it serializes in the file's own format, writes
atomically, tracks a monotonic ``revision``, and (optionally) polls the file
so external writers -- Claude Code, the ``simlin`` MCP server, ``git
checkout`` -- are picked up.  What each disk/edit/widget event *means* is
decided by the pure state machine in ``simlin._sync``; this class executes
those decisions.

Thread-safety: each ``Project`` owns two locks.  ``_lock`` (a plain
``Lock``) protects ``_ptr`` and the FFI calls.
``_file_lock`` (an ``RLock``) protects the file-backing state -- path,
format, sync state, listeners, models -- and serialises whole
mutate-then-write sequences so a poll-thread reload cannot interleave with
an ``edit()`` commit.  Lock order is ``_file_lock`` -> ``_lock`` ->
``Model._lock``; a ``Model`` method must release its own lock before calling
any ``Project`` method, and nothing may take ``_file_lock`` while holding
``_lock``.  Change callbacks always fire with no lock held.
"""

from __future__ import annotations

import dataclasses
import json
import sys
import threading
import warnings
import weakref
from pathlib import Path
from typing import TYPE_CHECKING, Any, Self, TypeVar, Union, cast

from . import _sync
from ._disk import FileWatcher, atomic_write, content_hash
from ._dt import validate_dt
from ._ffi import (
    _register_finalizer,
    c_to_string,
    check_out_error,
    extract_error_details,
    ffi,
    free_c_string,
    lib,
    string_to_c,
)
from ._ffi import (
    apply_patch_json as _ffi_apply_patch_json,
)
from ._ffi import (
    diagram_sync as _ffi_diagram_sync,
)
from ._ffi import (
    open_json as _ffi_open_json,
)
from ._ffi import (
    render_png as _ffi_render_png,
)
from ._ffi import (
    render_svg as _ffi_render_svg,
)
from ._ffi import (
    replace_contents as _ffi_replace_contents,
)
from ._ffi import (
    save_into as _ffi_save_into,
)
from ._ffi import (
    serialize_json as _ffi_serialize_json,
)
from ._ffi import (
    serialize_mdl as _ffi_serialize_mdl,
)
from ._formats import (
    SAVED_INTO,
    FileFormat,
    is_read_only_suffix,
    read_only_suffix_message,
    resolve_read_format,
    resolve_write_format,
)
from ._sync import ChangeEvent, SyncState
from ._widget_core import user_stacklevel
from .errors import (
    ErrorDetail,
    ErrorKind,
    SimlinError,
    SimlinImportError,
    SimlinRuntimeError,
    SimlinWriteError,
)
from .json_converter import converter
from .json_types import (
    JsonProjectPatch,
    SetSimSpecs,
)
from .json_types import (
    Model as JsonModel,
)
from .json_types import (
    Project as JsonProject,
)
from .json_types import (
    SimSpecs as JsonSimSpecs,
)

if TYPE_CHECKING:
    from collections.abc import Callable
    from types import TracebackType

    from .model import Model

    ChangeCallback = Callable[[ChangeEvent], None]
    Dispatch = Callable[[Callable[[], None]], None]

_PathLike = Union[str, Path]
_T = TypeVar("_T")

# JSON format constants
JSON_FORMAT_SIMLIN = "simlin"
JSON_FORMAT_SDAI = "sd-ai"


def _collect_error_details(err_ptr: Any) -> list[ErrorDetail]:
    """Convert a C SimlinError pointer into Python ErrorDetail objects.

    Note: This function does NOT free the C memory. The caller is responsible
    for calling simlin_error_free() on the original pointer.
    """
    return extract_error_details(err_ptr)


# Patch operations that add, remove, or rename variables.  Only these make a
# diagram stale (a new variable needs a view element; a deleted one must lose
# its element), so only they trigger the incremental layout after an edit --
# the same rule simlin-mcp-core's edit_model applies (``has_variable_ops``).
# View ops are the caller placing elements explicitly; sim-spec and loop-name
# ops do not touch structure.
_VARIABLE_OP_TYPES = frozenset(
    {
        "upsertStock",
        "upsertFlow",
        "upsertAux",
        "upsertModule",
        "deleteVariable",
        "renameVariable",
        "updateStockFlows",
    }
)


def _models_with_variable_ops(patch_json: bytes) -> list[str]:
    """Names of the models in an engine patch that gain/lose/rename variables.

    Returns ``[]`` for a patch that is not JSON or has no model ops -- the
    engine reports malformed patches itself, and this only decides whether a
    layout pass is needed afterwards.
    """
    try:
        patch = json.loads(patch_json)
    except (ValueError, UnicodeDecodeError):
        return []
    if not isinstance(patch, dict):
        return []
    names: dict[str, None] = {}
    for model_patch in patch.get("models") or []:
        if not isinstance(model_patch, dict):
            continue
        ops = model_patch.get("ops") or []
        if any(isinstance(op, dict) and op.get("type") in _VARIABLE_OP_TYPES for op in ops):
            # The engine treats "" and "main" as the same default model, but
            # the FFI requires a non-empty name.  A patch may legally carry
            # several entries for one model; lay it out once.
            names[model_patch.get("name") or "main"] = None
    return list(names)


_VARIABLE_KEYS = ("stocks", "flows", "auxiliaries", "modules")


def _models_with_views(project_json: bytes) -> set[str]:
    """Names of the models in an engine-native JSON project that carry at
    least one diagram view (an empty ``stock_flow`` view counts: it is a
    diagram to keep in step, and what the editor mounts).  Names are the
    ones the FFI takes: the default model is ``"main"``, never ``""``."""
    doc = json.loads(project_json)
    names: set[str] = set()
    for model in doc.get("models") or []:
        if isinstance(model, dict) and model.get("views"):
            names.add(model.get("name") or "main")
    return names


def _models_needing_a_layout_for_display(project_json: bytes) -> set[str]:
    """Names of the models an interactive display must lay out first: those
    with no view, and those whose first view places nothing although the
    model has variables (a project written before its variables existed) --
    both mount as a blank editor.  An empty view over an empty model is not
    among them: there is nothing to place."""
    doc = json.loads(project_json)
    names: set[str] = set()
    for model in doc.get("models") or []:
        if not isinstance(model, dict):
            continue
        views = model.get("views") or []
        has_variables = any(model.get(key) for key in _VARIABLE_KEYS)
        first = views[0] if views and isinstance(views[0], dict) else None
        if not views or (has_variables and first is not None and not first.get("elements")):
            names.add(model.get("name") or "main")
    return names


def _anchor(path: _PathLike) -> Path:
    """The absolute form of ``path`` as a project remembers it: anchored to
    the CWD at the moment it is adopted (``open()``, ``save_as()``) so that a
    later ``os.chdir()`` -- a notebook's ``%cd`` -- cannot retarget autosave,
    the watcher, or the conflict check to a same-named file elsewhere.
    ``absolute()`` rather than ``resolve()``: :attr:`Project.path` keeps
    reporting the name the user gave (a symlinked model file stays under its
    link name); only the anchor is added."""
    return Path(path).absolute()


def _read_model_file(path: Path) -> bytes:
    """Read a model file for :func:`simlin.load` / :meth:`Project.open`,
    turning the two ways a path can be wrong into ``SimlinImportError``."""
    if not path.exists():
        raise SimlinImportError(f"File not found: {path}")
    if not path.is_file():
        raise SimlinImportError(f"{path} is not a file")
    return path.read_bytes()


def _number(format: FileFormat) -> int:
    """The number the engine's C functions have for ``format``, one of
    :data:`SAVED_INTO`."""
    mdl = format is FileFormat.MDL
    return int(lib.SIMLIN_SAVE_FORMAT_MDL if mdl else lib.SIMLIN_SAVE_FORMAT_XMILE)


def _pretty_json(compact: bytes) -> bytes:
    """Re-indent engine JSON for on-disk files: line-oriented output diffs
    well in git, matching what simlin-mcp-core writes."""
    return json.dumps(json.loads(compact), indent=2, ensure_ascii=False).encode("utf-8")


def _warn_at_file(message: str, path: Path) -> None:
    """Emit a ``RuntimeWarning`` from the poll thread, located at the model
    file it concerns.  A ``stacklevel`` cannot reach user code from a thread
    that has none on its stack -- it would name whichever internal frame
    happens to be running, which tells the reader nothing -- so the warning
    is placed explicitly at the file whose change it reports; line 0 keeps
    the formatter from quoting a line of the model file as if it were source.
    No registry is passed, so the standard "once per location" filter does
    not swallow a later, different message about the same file; the sync
    state machine already keeps the same bad bytes from warning twice."""
    warnings.warn_explicit(message, RuntimeWarning, filename=str(path), lineno=0, module=__name__)


def _warn_each_time(message: str) -> None:
    """Emit a ``RuntimeWarning`` at the user's code each time it is true.

    ``warnings.warn`` shows the same text from the same line once, which would
    keep the second loss of a file from whoever runs a cell or a loop again. No
    registry is passed, so only the filters a user set are asked."""
    frame = sys._getframe(user_stacklevel() - 1)
    warnings.warn_explicit(
        message,
        RuntimeWarning,
        filename=frame.f_code.co_filename,
        lineno=frame.f_lineno,
        module=frame.f_globals.get("__name__"),
    )


@dataclasses.dataclass(frozen=True)
class _Written:
    """What a write left behind: the bytes our own file held before it, and why
    it was written anew when it was (``ChangeEvent.written_anew``)."""

    original: bytes | None
    anew: str | None


def _disk_handler(project_ref: weakref.ref[Project]) -> Callable[[FileWatcher, bytes, str], bool]:
    """Build the poll-thread callback for a project.

    The watcher thread must never keep the project alive, so the handler
    holds only a weak reference and asks the watcher to stop (returns
    ``False``) once the project has been collected.  (The project also
    stops its watcher from a ``weakref.finalize``, so an idle file does not
    leave the thread polling until the next change either.)
    """

    def handler(watcher: FileWatcher, data: bytes, digest: str) -> bool:
        project = project_ref()
        if project is None:
            return False
        project._ingest_disk_bytes(watcher, data, digest)
        return True

    return handler


class Project:
    """Represents a simulation project containing one or more models.

    A project is the top-level container for system dynamics models.
    It can be loaded from various formats (XMILE, Vensim MDL, JSON,
    protobuf) and provides access to models and analysis functions.

    A project opened with :meth:`open` (or given a path by :meth:`save_as`)
    is *file-backed*: it remembers its :attr:`path` and :attr:`format`,
    every accepted change bumps :attr:`revision`, and with
    :attr:`autosave` on (the default), each change is written straight back
    to the file, so :attr:`dirty` only becomes true when such a write fails
    (and clears once :meth:`save` succeeds).  A save never overwrites a
    change another tool made to the file since we last read or wrote it;
    see :meth:`save`.  A file under a read-only suffix (``.vpm``, ``.proto``)
    is opened WITHOUT write permission (:attr:`writable` is ``False``):
    edits stay in memory, :meth:`save` refuses, and :meth:`save_as` to a
    writable suffix is the way to keep them.  The path is anchored to an
    absolute one when it is adopted, so a later ``os.chdir()`` (a notebook's
    ``%cd``) never retargets autosave or the watcher.
    :meth:`watch` polls the file so changes made by other tools are loaded
    in place -- existing :class:`Model` handles keep working and see the
    new contents.  Subscribe with :meth:`on_change` to be told about every
    accepted change and where it came from.

    Thread-safety: individual instances are safe to use from multiple
    threads.  All public methods acquire the internal locks described in
    the module docstring before touching ``_ptr`` or file state.
    """

    def __init__(
        self,
        ptr: Any,
        *,
        path: _PathLike | None = None,
        format: FileFormat | None = None,
        autosave: bool = True,
        writable: bool = True,
        disk_hash: str | None = None,
    ) -> None:
        """Initialize a Project from a C pointer.

        ``path``/``format``/``disk_hash`` describe the file the pointer was
        loaded from (all ``None`` for an in-memory project) and ``writable``
        whether that file may be written in place (``False`` for a read-only
        suffix); use :meth:`open` rather than passing them by hand.
        """
        if ptr == ffi.NULL:
            raise ValueError("Cannot create Project from NULL pointer")
        if (path is None) != (format is None):
            raise ValueError("path and format must be given together")
        self._lock = threading.Lock()
        self._ptr = ptr
        _register_finalizer(self, lib.simlin_project_unref, ptr)

        # File-backing state, all guarded by _file_lock (see module docstring).
        self._file_lock = threading.RLock()
        self._path: Path | None = _anchor(path) if path is not None else None
        self._format: FileFormat | None = format
        # Whether _path may be written in place.  False for a read-only
        # suffix (.vpm/.proto): the same rule resolve_write_format applies to
        # save_as(), enforced here for every write the project itself makes
        # (autosave, save(), a display's layout).  Meaningless without a path.
        self._path_writable = bool(writable)
        # The caller's autosave wish; effective only while the path is
        # writable (``autosave`` reports the effective value), so a project
        # opened from a .vpm autosaves once save_as() gives it a writable file.
        self._autosave = bool(autosave)
        self._sync = SyncState(disk_hash=disk_hash)
        self._listeners: dict[int, tuple[ChangeCallback, Dispatch | None]] = {}
        self._next_listener_id = 0
        # Subscriber failures already reported, by message: a dead
        # dispatcher (closed kernel loop) or a buggy callback fails on every
        # change, and one report per distinct failure is enough.
        self._notify_warned: set[str] = set()
        self._watcher: FileWatcher | None = None
        self._closed = False
        # What was already said of this project's files (_warn_once).
        self._export_warned: set[str] = set()
        # Model handles created by get_model(); their caches are invalidated
        # on every accepted change.  Weak so a project never pins its models.
        self._models: weakref.WeakSet[Model] = weakref.WeakSet()

    def _check_alive(self) -> None:
        """Raise if the underlying C object has been freed.

        Must be called while ``_lock`` is held.
        """
        if self._ptr == ffi.NULL:
            raise SimlinRuntimeError("Project has been closed")

    # ── construction from bytes / files ─────────────────────────────────

    @staticmethod
    def _open_bytes(data: bytes, format: FileFormat) -> Any:
        """Parse ``data`` in ``format`` into a fresh engine project pointer.

        The single reader dispatch: :func:`simlin.load`, :meth:`open`,
        :meth:`reload`, and the poll thread all come through here.
        """
        c_data = ffi.new("uint8_t[]", data)
        err_ptr = ffi.new("SimlinError **")
        match format:
            case FileFormat.XMILE:
                ptr = lib.simlin_project_open_xmile(c_data, len(data), err_ptr)
            case FileFormat.MDL:
                ptr = lib.simlin_project_open_vensim(c_data, len(data), err_ptr)
            case FileFormat.NATIVE_JSON:
                ptr = lib.simlin_project_open_json(
                    c_data, len(data), lib.SIMLIN_JSON_FORMAT_NATIVE, err_ptr
                )
            case FileFormat.SDAI_JSON:
                ptr = lib.simlin_project_open_json(
                    c_data, len(data), lib.SIMLIN_JSON_FORMAT_SDAI, err_ptr
                )
            case FileFormat.PROTOBUF:
                ptr = lib.simlin_project_open_protobuf(c_data, len(data), err_ptr)
        check_out_error(err_ptr, f"Open {format.name} project")
        if ptr == ffi.NULL:
            raise SimlinImportError(f"Open {format.name} project returned no project")
        return ptr

    @staticmethod
    def _warn_of_losses(data: bytes, format: FileFormat, path: Path, *, kept: bool) -> None:
        """Warn of what the file at ``path`` says that the project opened from
        it runs otherwise than, and, unless its saves are ``kept`` in that
        file, of what it holds that the project does not.

        Said once, by :func:`simlin.load` and :meth:`open`, and of a kept
        file's contents when :meth:`save_as` leaves them behind; a reload of
        the file does not say it again.
        """
        if format not in SAVED_INTO:
            return
        losses_ptr = ffi.new("SimlinError **")
        err_ptr = ffi.new("SimlinError **")
        lib.simlin_import_losses(_number(format), data, len(data), ffi.NULL, 0, losses_ptr, err_ptr)
        check_out_error(err_ptr, f"Report on {format.name} file")
        if losses_ptr[0] == ffi.NULL:
            return
        try:
            summary = c_to_string(lib.simlin_error_get_message(losses_ptr[0]))
            details = extract_error_details(losses_ptr[0])
        finally:
            lib.simlin_error_free(losses_ptr[0])
        if kept:
            of_the_run = [d.details for d in details if d.kind is ErrorKind.SIMULATION]
            if not of_the_run:
                return
            summary = ". ".join(filter(None, of_the_run))
        warnings.warn(
            f"simlin: {path.name}: {summary}", RuntimeWarning, stacklevel=user_stacklevel()
        )

    @classmethod
    def _from_bytes(cls, data: bytes, format: FileFormat) -> Project:
        """An in-memory project parsed from ``data`` in ``format``."""
        return cls(cls._open_bytes(data, format))

    @classmethod
    def open(
        cls,
        path: _PathLike,
        *,
        autosave: bool = True,
        watch: bool = True,
    ) -> Project:
        """Open a model file as a file-backed project.

        The format is taken from the suffix (``.stmx``/``.xmile``/``.xml``
        XMILE, ``.mdl`` Vensim, ``.sd.json``/``.json`` JSON sniffed for
        native vs SD-AI, ``.pb`` protobuf) or, for an unknown suffix, from
        the contents.  Saves are in that same format.  An XMILE or Vensim file
        changes only where the model was edited, so its interface pages,
        sliders and comments stay; a file of any other format is written
        anew.  A
        relative ``path`` is anchored to the current directory now
        (:attr:`path` is absolute), so a later ``os.chdir()`` does not move
        where autosave writes or what is watched.

        A read-only suffix (``.vpm``, a packaged Vensim model read as MDL
        text; ``.proto``, a schema suffix accepted for protobuf input) is
        opened without write permission: :attr:`writable` is ``False``,
        :attr:`autosave` is off whatever was asked and cannot be turned on
        for that path, every accepted change stays in memory
        (:attr:`dirty`), :meth:`save` refuses, and :meth:`save_as` to a
        writable suffix keeps the changes.  Watching still works.

        Args:
            path: The model file.
            autosave: Write every accepted change back to ``path``
                immediately.  With ``False`` changes stay in memory
                (``dirty`` becomes true) until :meth:`save`.
            watch: Poll ``path`` (every 0.5 s) and load external changes in
                place; see :meth:`watch`.

        Raises:
            SimlinImportError: if the file does not exist or its format
                cannot be determined.
            SimlinRuntimeError: if the engine cannot parse the file.
        """
        p = _anchor(path)
        data = _read_model_file(p)
        fmt = resolve_read_format(p, data)
        project = cls(
            cls._open_bytes(data, fmt),
            path=p,
            format=fmt,
            autosave=autosave,
            writable=not is_read_only_suffix(p),
            disk_hash=content_hash(data),
        )
        cls._warn_of_losses(data, fmt, p, kept=fmt in SAVED_INTO)
        if watch:
            project.watch(True)
        return project

    # ── file-backing surface ────────────────────────────────────────────

    @property
    def path(self) -> Path | None:
        """The file this project is backed by, or ``None`` for an
        in-memory project (:meth:`new`, :func:`simlin.load`)."""
        with self._file_lock:
            return self._path

    @property
    def format(self) -> FileFormat | None:
        """The on-disk format saves are written in (``None`` in memory)."""
        with self._file_lock:
            return self._format

    @property
    def revision(self) -> int:
        """Monotonic per-process counter, ``0`` at open; ``+1`` for every
        accepted change from any source (``edit()``, a widget, an external
        write picked up from disk, an explicit :meth:`reload`)."""
        with self._file_lock:
            return self._sync.revision

    @property
    def dirty(self) -> bool:
        """``True`` while the in-memory project differs from what is on
        disk (an unsaved change, or an autosave that failed)."""
        with self._file_lock:
            return self._sync.dirty

    @property
    def writable(self) -> bool:
        """Whether this project can write its file: ``False`` for an
        in-memory project (no path yet) and for a file under a read-only
        suffix (``.vpm``, ``.proto``; see :meth:`open`).  While ``False``,
        accepted changes stay in memory and :meth:`save` refuses; use
        :meth:`save_as`."""
        with self._file_lock:
            return self._writable_locked()

    def _writable_locked(self) -> bool:
        return self._path is not None and self._path_writable

    def _autosave_effective_locked(self) -> bool:
        """Whether the next accepted change is written; caller holds
        ``_file_lock``.  True only for a writable file the caller wants
        autosaved -- an in-memory project or a read-only suffix never
        persists, whatever was asked."""
        return self._autosave and self._writable_locked()

    @property
    def autosave(self) -> bool:
        """Whether accepted changes are written to :attr:`path` immediately.
        Reports the effective setting: ``False`` for a file that cannot be
        written (:attr:`writable`), however it was opened."""
        with self._file_lock:
            return self._autosave_effective_locked()

    @autosave.setter
    def autosave(self, enabled: bool) -> None:
        with self._file_lock:
            if enabled and self._path is not None and not self._path_writable:
                # Refused loudly rather than stored and ignored: the caller
                # would otherwise believe edits are reaching a file that
                # this project will never write.
                raise SimlinRuntimeError(
                    f"cannot autosave to {self._path}: " + read_only_suffix_message(self._path)
                )
            self._autosave = bool(enabled)

    @property
    def watching(self) -> bool:
        """Whether the poll thread is running for :attr:`path`."""
        with self._file_lock:
            return self._watcher is not None and self._watcher.running

    def save(self, *, force: bool = False) -> None:
        """Write the project to :attr:`path` in :attr:`format`, atomically.

        An XMILE or Vensim file changes only where the model was edited (see
        :meth:`open`).  A ``RuntimeWarning`` says what else a person should
        know of the file: once, that a graph in it still shows a deleted
        variable or that Vensim cannot express a construct, and at every save
        it is true of, that the file had to be written anew and what that
        left out.

        A save never silently overwrites someone else's work: if the file
        on disk no longer holds the bytes this project last loaded or wrote
        (another tool changed it and, because of unsaved local changes, the
        change was held back), ``save()`` raises and leaves both the file
        and the in-memory project as they are.  Resolve it with
        :meth:`reload` (take the on-disk version, discarding local changes)
        or ``save(force=True)`` (overwrite the file with the local version).

        Raises:
            SimlinRuntimeError: if the project has no path (use
                :meth:`save_as`), its path has a read-only suffix
                (``.vpm``/``.proto``, also :meth:`save_as`; ``force`` does
                not override this), or the file changed on disk and
                ``force`` is not set.
            OSError: if the write fails; the in-memory project is kept and
                :attr:`dirty` is unchanged.
        """
        with self._file_lock:
            if self._path is None or self._format is None:
                raise SimlinRuntimeError(
                    "project has no file path; use save_as(path) to choose one"
                )
            if not self._path_writable:
                raise SimlinRuntimeError(
                    f"cannot save {self._path}: " + read_only_suffix_message(self._path)
                )
            self._write_to(self._path, self._format, force=force)

    def save_as(self, path: _PathLike, format: FileFormat | None = None) -> None:
        """Write the project to ``path`` and adopt it as :attr:`path`.

        A copy of an XMILE or Vensim file in its own format is that file,
        changed where the model was edited.  In any other format it holds the
        model alone, and a ``RuntimeWarning`` says what of the file is left
        behind.

        The format comes from ``format`` or, if omitted, the suffix of
        ``path``.  If the project was watching its previous file, it now
        watches the new one.  The new path is adopted in absolute form and
        is writable from here on -- an explicit ``format`` is the documented
        way to put, say, MDL text under a read-only suffix, and a path
        chosen that way is the caller's to keep writing -- so a project
        opened from a ``.vpm`` autosaves again after ``save_as("x.mdl")``
        unless autosave was turned off.

        Saving to a *different* path never conflicts with changes to the
        current file; ``save_as`` to the current path behaves like
        :meth:`save`.

        Raises:
            ValueError: if the suffix is unknown and no ``format`` is given.
            SimlinRuntimeError: if the suffix is read-only (``.vpm``,
                ``.proto``) and no ``format`` is given.
            OSError: if the write fails; nothing is adopted.
        """
        target = _anchor(path)
        fmt = resolve_write_format(target, format)
        old_watcher: FileWatcher | None = None
        with self._file_lock:
            old_path, old_format = self._path, self._format
            original = self._write_to(target, fmt).original
            self._path = target
            self._format = fmt
            self._path_writable = True
            if self._watcher is not None:
                old_watcher = self._watcher
                self._watcher = self._start_watcher(target, old_watcher.interval)
        self._retire_watcher(old_watcher)
        if original is not None and old_format in SAVED_INTO and old_format is not fmt:
            assert old_path is not None
            assert old_format is not None
            self._warn_of_losses(original, old_format, old_path, kept=False)

    def reload(self) -> bool:
        """Re-read :attr:`path` and replace the project contents in place.

        Existing :class:`Model` handles stay valid and see the new
        contents; their cached ``base_case`` is dropped.  Idempotent: when
        the file still holds the bytes we last wrote or loaded (and there
        are no unsaved local changes), nothing happens and ``False`` is
        returned.  With unsaved local changes, ``reload()`` discards them in
        favour of the file.

        Returns:
            ``True`` if the contents changed (``revision`` advanced).

        Raises:
            SimlinRuntimeError: if the project has no path, or the file no
                longer parses (the previous contents are kept).
            OSError: if the file cannot be read (e.g. it was deleted).
        """
        with self._file_lock:
            path = self._path
            if path is None:
                raise SimlinRuntimeError("project has no file path to reload from")
            data = path.read_bytes()
            digest = content_hash(data)
            decision, self._sync = _sync.decide(self._sync, _sync.ExplicitReload(digest))
            if isinstance(decision, _sync.NoChange):
                return False
            revision = self._load_disk_bytes(path, data, digest)
        # revision is None only when parsing failed, and that raised above.
        assert revision is not None
        self._notify(ChangeEvent("reload", revision))
        return True

    def watch(self, enabled: bool = True, interval: float = 0.5) -> None:
        """Start (or stop) polling :attr:`path` for external changes.

        A change made by another writer is loaded in place within about
        ``interval`` seconds: :attr:`revision` advances, model caches are
        invalidated, and :meth:`on_change` subscribers are told with
        ``source == "disk"``.  Our own writes are recognised by content hash
        and never round-trip as external changes.  A file rewritten with
        unparsable contents is NOT loaded: the last-known-good project stays,
        a ``RuntimeWarning`` names the error (once per distinct content), and
        the next valid write is picked up.  While unsaved local changes exist
        (:attr:`dirty`), external changes are likewise held back with a
        warning; resolve with :meth:`reload` (take the file's version) or
        ``save(force=True)`` (overwrite it) -- a plain :meth:`save` refuses.

        Polling is a stdlib daemon thread; see ``simlin._disk.FileWatcher``
        for why polling rather than inotify/``watchfiles``.

        Raises:
            SimlinRuntimeError: if enabling on a project with no path.
        """
        old_watcher: FileWatcher | None = None
        with self._file_lock:
            if enabled:
                if self._closed:
                    raise SimlinRuntimeError("cannot watch a closed project")
                if self._path is None:
                    raise SimlinRuntimeError(
                        "cannot watch an in-memory project; save_as(path) first"
                    )
                current = self._watcher
                if (
                    current is not None
                    and current.running
                    and current.path == self._path
                    and current.interval == interval
                ):
                    return
                old_watcher = current
                self._watcher = self._start_watcher(self._path, interval)
            else:
                old_watcher = self._watcher
                self._watcher = None
        self._retire_watcher(old_watcher)

    def _start_watcher(self, path: Path, interval: float) -> FileWatcher:
        watcher = FileWatcher(path, _disk_handler(weakref.ref(self)), interval=interval)
        # The handler only runs when the file changes, so it alone would let
        # the thread outlive a collected project on an idle file; the
        # finalizer asks the thread to exit as soon as the project is gone
        # (request_stop, not stop: never join from inside garbage collection).
        watcher.finalizer = weakref.finalize(self, watcher.request_stop)
        watcher.start()
        return watcher

    @staticmethod
    def _retire_watcher(watcher: FileWatcher | None) -> None:
        """Stop a watcher this project no longer uses and drop the GC
        finalizer that would otherwise reference it until the project dies.
        Must be called with ``_file_lock`` released: ``stop()`` joins the
        poll thread, which may be blocked on that lock."""
        if watcher is None:
            return
        finalizer = watcher.finalizer
        if finalizer is not None:
            finalizer.detach()
        watcher.stop()

    def on_change(
        self,
        callback: ChangeCallback,
        *,
        dispatch: Dispatch | None = None,
    ) -> Callable[[], None]:
        """Subscribe to accepted changes.

        ``callback(event)`` receives a :class:`ChangeEvent` after every
        revision bump, from whichever thread caused it (the caller's thread
        for ``edit()``/``reload()``, the poll thread for disk changes).  Pass
        ``dispatch`` to marshal the call elsewhere -- e.g. a Jupyter
        kernel's IO loop, ``dispatch=loop.call_soon_threadsafe`` -- in which
        case ``dispatch(fn)`` is invoked with a zero-argument callable.
        Callbacks never run under a project lock, and an exception in one --
        or in ``dispatch`` itself, e.g. a kernel loop that has since closed
        -- is reported as a ``RuntimeWarning`` (once per distinct message)
        rather than propagating into the edit or poll that triggered it; the
        remaining subscribers are still notified.

        Because delivery happens after the lock is released, two changes
        racing on different threads may deliver their events out of
        revision order.  ``event.revision`` says which change an event is
        about; a listener that wants the project's state should read the
        current :attr:`revision` / contents at delivery time rather than
        assume the event describes the latest state.

        Returns:
            A zero-argument function that unsubscribes.
        """
        with self._file_lock:
            token = self._next_listener_id
            self._next_listener_id += 1
            self._listeners[token] = (callback, dispatch)

        def unsubscribe() -> None:
            with self._file_lock:
                self._listeners.pop(token, None)

        return unsubscribe

    def _notify(self, event: ChangeEvent) -> None:
        """Deliver ``event`` to every subscriber, outside all locks.

        By the time this runs the change is committed (and autosaved), so a
        subscriber failing -- its callback raising, or its ``dispatch``
        raising synchronously because the loop it marshals to is closed --
        is that subscriber's problem, not the edit's: it is reported as a
        warning and delivery continues with the other subscribers.
        """
        with self._file_lock:
            listeners = list(self._listeners.values())
        for callback, dispatch in listeners:

            def deliver(callback: ChangeCallback = callback) -> None:
                try:
                    callback(event)
                except Exception as exc:  # a listener must not break the edit
                    self._warn_subscriber_failure(
                        f"simlin: on_change callback {callback!r} raised: {exc!r}"
                    )

            if dispatch is None:
                deliver()
                continue
            try:
                dispatch(deliver)
            except Exception as exc:  # a dead dispatcher must not break the edit
                self._warn_subscriber_failure(
                    f"simlin: on_change dispatch {dispatch!r} for {callback!r} raised: {exc!r}"
                )

    def _warn_subscriber_failure(self, message: str) -> None:
        """Report a subscriber failure once per distinct message."""
        with self._file_lock:
            if message in self._notify_warned:
                return
            self._notify_warned.add(message)
        warnings.warn(message, RuntimeWarning, stacklevel=3)

    # ── internal: writing ───────────────────────────────────────────────

    def _serialize(self, format: FileFormat, original: bytes | None) -> tuple[bytes, str | None]:
        """The bytes for this project in ``format`` -- the single writer
        dispatch shared by :meth:`save`, :meth:`save_as`, and autosave --
        and why they are not ``original`` with the edits made in it, if so.
        ``original`` is this project's own file, when it is in ``format``."""
        if original is not None and format in SAVED_INTO:
            with self._lock:
                self._check_alive()
                data, issues = _ffi_save_into(self._ptr, _number(format), original)
            anew = [issue for issue in issues if issue.kind is ErrorKind.PROJECT]
            # Under the name to_mdl() warns by, so that neither repeats the other.
            what = "Vensim export" if format is FileFormat.MDL else "XMILE export"
            self._warn_once(what, [i for i in issues if i not in anew])
            return data, anew[0].details if anew else None
        match format:
            case FileFormat.XMILE:
                return self.to_xmile(), None
            case FileFormat.MDL:
                return self.to_mdl(), None
            case FileFormat.NATIVE_JSON:
                return _pretty_json(self.serialize_json()), None
            case FileFormat.SDAI_JSON:
                return _pretty_json(self.serialize_json(JSON_FORMAT_SDAI)), None
            case FileFormat.PROTOBUF:
                return self.serialize_protobuf(), None

    def _own_file(self, saving_to: Path) -> bytes | None:
        """What this project's own file holds now, to save into; ``None``
        when it has none, or none is there.  Caller holds ``_file_lock``."""
        if self._path is None:
            return None
        try:
            return self._path.read_bytes()
        except FileNotFoundError:
            return None
        except OSError:
            # save_as() is the way out when the file cannot be reached.
            if saving_to != self._path:
                return None
            raise

    def _write_to(self, path: Path, format: FileFormat, *, force: bool = False) -> _Written:
        """Serialize and atomically write; caller holds ``_file_lock``.

        Writing to our own :attr:`path` first checks that nobody else has
        changed the file since we last read or wrote it (see :meth:`save`;
        a missing file is no such change, since re-creating it loses
        nothing), and again once there is something to write, which takes a
        large file a while; ``force`` skips both.  On success the sync state records the
        written bytes' hash so the poll thread treats them as our echo.  On
        failure the exception propagates and the sync state is untouched:
        ``dirty`` already says whether memory differs from the file.
        """
        checked = path == self._path and not force
        original = self._own_file(path)
        if checked:
            self._refuse_if_changed(path, original)
        data, anew = self._serialize(format, original if format is self._format else None)
        if checked:
            self._refuse_if_changed(path, self._own_file(path))
        if anew is not None:
            # Before the write, so that a filter that makes an error of it
            # keeps the file as it is.
            _warn_each_time(f"simlin: {path.name}: {anew}")
        atomic_write(path, data)
        _, self._sync = _sync.decide(self._sync, _sync.WriteCompleted(content_hash(data)))
        return _Written(original, anew)

    def _refuse_if_changed(self, path: Path, now: bytes | None) -> None:
        """Raise when ``now``, what our own file at ``path`` holds, is not what
        we last read or wrote there."""
        known = self._sync.disk_hash
        if now is not None and known is not None and content_hash(now) != known:
            raise SimlinRuntimeError(
                f"{path} changed on disk since it was loaded or last saved; call "
                f"reload() to take the on-disk version (discarding local changes) or "
                f"save(force=True) to overwrite it"
            )

    def _snapshot(self) -> tuple[bytes, int]:
        """The current native-JSON contents and the revision they belong to,
        read together under ``_file_lock`` so a change on another thread
        cannot land between the two reads and split the pair.  This is what
        a widget seeds and re-seeds the browser from."""
        with self._file_lock:
            return self.serialize_json(), self._sync.revision

    # ── internal: accepting changes ─────────────────────────────────────

    def _register_model(self, model: Model) -> None:
        with self._file_lock:
            self._models.add(model)

    def _invalidate_model_caches(self) -> None:
        """Drop every live model's cached run results after the project
        changed.  Takes each ``Model._lock`` briefly; callers hold
        ``_file_lock`` (never ``_lock``), which respects the lock order."""
        with self._file_lock:
            models = list(self._models)
        for model in models:
            model._invalidate_caches()

    def _models_with_views_locked(self) -> set[str]:
        """Which models currently have a diagram; caller holds ``_file_lock``.
        Answered from a serialization because the FFI has no view query.
        That is O(model) per in-memory variable-changing edit -- accepted:
        the edit itself already parsed and re-laid out comparable state, a
        display asks once, and a JSON serialization of even C-LEARN is
        milliseconds; a view-query FFI would be the fix if this ever shows
        in a profile."""
        return _models_with_views(self.serialize_json())

    def _sync_diagram_for_patch(self, patch_json: bytes) -> None:
        """Keep a model's diagram in step with the variables after an edit.

        Runs the engine's incremental layout for every model whose patch
        adds, deletes, or renames variables: existing element positions are
        preserved, new elements are placed, removed ones dropped.  A diagram
        is kept only when there is one to keep -- a model that has a view
        (from its file, a display, or :meth:`auto_layout`), or any model of a
        file-backed project (files are opened by other tools, which expect a
        diagram; the same rule as simlin-mcp-core's ``edit_model``, where a
        model with no diagram yet gets a full layout).  A diagram-less
        in-memory model stays diagram-less: scripted model-building would
        otherwise pay for a full layout on every edit for a picture nobody
        asked for; displaying it (or :meth:`auto_layout`) creates the view,
        after which its edits keep it in step too.  Layout failure is not an
        edit failure -- the model data is already correct -- so it is
        reported as a ``RuntimeWarning`` and the edit stands.
        """
        model_names = _models_with_variable_ops(patch_json)
        if model_names and self._path is None:
            with_views = self._models_with_views_locked()
            model_names = [name for name in model_names if name in with_views]
        for model_name in model_names:
            try:
                with self._lock:
                    self._check_alive()
                    _ffi_diagram_sync(self._ptr, model_name, patch_json)
            except SimlinRuntimeError as exc:
                warnings.warn(
                    f"simlin: diagram layout for model {model_name!r} failed after "
                    f"the edit was applied; the diagram may be missing new "
                    f"variables: {exc}",
                    RuntimeWarning,
                    stacklevel=3,
                )

    def _commit_change_locked(self) -> tuple[ChangeEvent, BaseException | None]:
        """Bookkeeping after an in-memory mutation was accepted, with
        ``_file_lock`` held by the caller: bump the revision, invalidate model
        caches, and autosave if configured.  Returns the change and the
        autosave failure (if any) so the caller can release the lock, notify
        subscribers of the in-memory change, and only then raise -- a failed
        autosave still bumps and notifies because the in-memory change is
        real; :attr:`dirty` stays ``True`` until a save succeeds.
        """
        persist = self._autosave_effective_locked()
        decision, self._sync = _sync.decide(self._sync, _sync.LocalEdit(persist))
        assert isinstance(decision, _sync.Write | _sync.MarkDirty)
        self._invalidate_model_caches()
        written_anew, write_error = self._autosave_for(decision)
        return ChangeEvent("edit", decision.revision, written_anew), write_error

    def _autosave_for(
        self, decision: _sync.Write | _sync.MarkDirty
    ) -> tuple[str | None, BaseException | None]:
        """Autosave to the current path if ``decision`` says to; caller holds
        ``_file_lock`` and has just accepted a change (so ``_path``/``_format``
        are set when it does).  Returns why the file was written anew, when it
        was (``ChangeEvent.written_anew``), and the failure instead of raising
        so the caller can notify subscribers of the in-memory change before
        propagating it."""
        if isinstance(decision, _sync.MarkDirty):
            return None, None
        assert self._path is not None
        assert self._format is not None
        assert self._path_writable
        try:
            return self._write_to(self._path, self._format).anew, None
        except Exception as exc:
            return None, exc

    def _apply_snapshot(self, data: bytes, base_revision: int) -> bool:
        """Accept a whole-project native-JSON snapshot from a widget edited
        at ``base_revision``.

        Returns ``False`` (and changes nothing) when ``base_revision`` is
        not the current revision: the widget must be re-seeded from the
        kernel's state and the stale snapshot is never written.  Otherwise
        the contents are replaced in place, the revision bumps, autosave
        writes, and subscribers see ``source == "widget"``.

        Raises:
            SimlinRuntimeError: if the snapshot does not parse; the project
                and revision are unchanged.
            SimlinWriteError: if the snapshot was applied (revision bumped)
                but a step after that failed -- the autosave write
                (``write_failed``; ``dirty`` stays set) or, less likely,
                notifying subscribers (``_notify`` turns subscriber failures
                into warnings, so this takes a bug there or a warnings
                filter escalating them); ``__cause__`` is the underlying
                error.  The
                type is what lets the caller tell the browser its edit
                stands: an exception of any other type means nothing was
                applied, so every failure past the commit point below must
                be raised as this one or the widget would reply ``rejected``
                for a change that is real, costing the view a remount (undo
                history and any local edits since are lost) for nothing.
        """
        with self._file_lock:
            persist = self._autosave_effective_locked()
            decision, new_state = _sync.decide(
                self._sync, _sync.WidgetSnapshot(base_revision, persist)
            )
            if isinstance(decision, _sync.RejectStale):
                return False
            assert isinstance(decision, _sync.Write | _sync.MarkDirty)
            self._replace_from_bytes(data, FileFormat.NATIVE_JSON)
            # Commit point: the contents are replaced and the revision moves.
            self._sync = new_state
            revision = decision.revision
            try:
                self._invalidate_model_caches()
                written_anew, write_error = self._autosave_for(decision)
            except Exception as exc:
                raise SimlinWriteError(
                    f"snapshot applied (revision {revision}) but its bookkeeping failed: {exc!r}",
                    revision,
                    write_failed=False,
                ) from exc
        try:
            self._notify(ChangeEvent("widget", revision, written_anew))
        except Exception as exc:
            if write_error is not None:
                # The write failure is the one with a remedy (dirty; save()
                # retries), so it stays the cause; the second failure rides
                # in the message.
                raise SimlinWriteError(
                    f"snapshot applied (revision {revision}) but not written: {write_error}; "
                    f"notifying subscribers then failed too: {exc!r}",
                    revision,
                ) from write_error
            raise SimlinWriteError(
                f"snapshot applied (revision {revision}) but notifying subscribers failed: {exc!r}",
                revision,
                write_failed=False,
            ) from exc
        if write_error is not None:
            raise SimlinWriteError(
                f"snapshot applied (revision {revision}) but not written: {write_error}",
                revision,
            ) from write_error
        return True

    # ── internal: loading from disk ─────────────────────────────────────

    def _replace_from_bytes(self, data: bytes, format: FileFormat) -> None:
        """Replace this project's contents in place with ``data``.

        The bytes are parsed into a temporary project first, so a parse
        failure raises and leaves this project untouched.  Existing
        ``Model`` handles (which address the project by pointer + model
        name) stay valid across the swap.
        """
        replacement = Project._from_bytes(data, format)
        with self._lock:
            self._check_alive()
            with replacement._lock:
                _ffi_replace_contents(self._ptr, replacement._ptr)

    def _load_disk_bytes(self, path: Path, data: bytes, digest: str) -> int | None:
        """Shared tail of :meth:`reload` and the poll thread after the sync
        machine said ``AttemptReload``: parse, swap in place, record the
        outcome.  Caller holds ``_file_lock``.

        Returns the new revision on success.  On a parse failure the state
        records the declined hash and the exception propagates.
        """
        try:
            fmt = resolve_read_format(path, data)
            self._replace_from_bytes(data, fmt)
        except SimlinError:
            _, self._sync = _sync.decide(self._sync, _sync.DiskParsed(digest, ok=False))
            raise
        decision, self._sync = _sync.decide(self._sync, _sync.DiskParsed(digest, ok=True))
        assert isinstance(decision, _sync.Reload)
        # The write format follows the file: a .json rewritten as SD-AI
        # keeps being saved as SD-AI.
        self._format = fmt
        self._invalidate_model_caches()
        return decision.revision

    def _ingest_disk_bytes(self, watcher: FileWatcher, data: bytes, digest: str) -> None:
        """Poll-thread entry: ``watcher`` read ``data`` from the file.
        Executes the sync machine's decision; never raises (the watcher
        would only warn anyway, and these messages are more specific).

        The delivery is re-verified under ``_file_lock`` before it counts:
        it must come from the project's current watcher for its current
        path (``save_as`` retires watchers), and the file must still hold
        ``data``.  Between the watcher's read and this point our own
        ``edit()`` may have written the file; loading the watcher's older
        bytes over that write would silently revert it, so a delivery that
        no longer matches the file is dropped -- the watcher sees the newer
        write on its next tick.
        """
        revision: int | None = None
        with self._file_lock:
            path = self._path
            if path is None or watcher is not self._watcher or watcher.path != path:
                return
            try:
                if content_hash(path.read_bytes()) != digest:
                    return
            except OSError:
                return
            decision, self._sync = _sync.decide(self._sync, _sync.DiskObserved(digest))
            match decision:
                case _sync.IgnoreEcho():
                    return
                case _sync.KeepLastKnownGood(reason="dirty"):
                    _warn_at_file(
                        f"simlin: {path} changed on disk but this project has unsaved "
                        f"local changes; keeping the in-memory model. Call reload() to "
                        f"take the on-disk version (discarding the local changes) or "
                        f"save(force=True) to overwrite the file with them (or save_as() "
                        f"another path when this one cannot be written).",
                        path,
                    )
                    return
                case _sync.KeepLastKnownGood():
                    return
                case _sync.AttemptReload():
                    try:
                        revision = self._load_disk_bytes(path, data, digest)
                    except SimlinError as exc:
                        _warn_at_file(
                            f"simlin: {path} changed on disk but could not be loaded; "
                            f"keeping the previous model: {exc}",
                            path,
                        )
                        return
                case _:
                    raise AssertionError(f"unexpected sync decision {decision!r}")
        assert revision is not None
        self._notify(ChangeEvent("disk", revision))

    @classmethod
    def new(
        cls,
        *,
        name: str = "simlin project",
        sim_start: float = 0.0,
        sim_stop: float = 10.0,
        dt: float = 1.0,
        time_units: str = "",
    ) -> Project:
        """Create a new, empty project using default simulation settings.

        Args:
            name: Project name recorded in the metadata.
            sim_start: Simulation start time.
            sim_stop: Simulation stop time.
            dt: Simulation time step (Euler method by default).
            time_units: Optional time unit label.

        Returns:
            A new Project instance ready for editing.
        """
        sim_specs = JsonSimSpecs(
            start_time=float(sim_start),
            end_time=float(sim_stop),
            dt=str(dt),
            method="euler",
            time_units=time_units if time_units else "",
        )
        project = JsonProject(
            name=name,
            sim_specs=sim_specs,
            models=[JsonModel(name="main")],
        )
        json_data = json.dumps(converter.unstructure(project)).encode("utf-8")
        project_ptr = _ffi_open_json(json_data)
        return cls(project_ptr)

    def __get_model_count(self) -> int:
        """Internal method to get the number of models in the project.

        Caller must hold ``_lock``.
        """
        count_ptr = ffi.new("uintptr_t *")
        err_ptr = ffi.new("SimlinError **")
        lib.simlin_project_get_model_count(self._ptr, count_ptr, err_ptr)
        check_out_error(err_ptr, "Get model count")
        return int(count_ptr[0])

    def get_model_names(self) -> list[str]:
        """Get the names of all models in the project.

        Returns:
            List of model names
        """
        with self._lock:
            self._check_alive()
            count = self.__get_model_count()
            if count == 0:
                return []

            # Allocate array for C string pointers
            c_names = ffi.new("char *[]", count)
            out_written_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")

            lib.simlin_project_get_model_names(self._ptr, c_names, count, out_written_ptr, err_ptr)
            check_out_error(err_ptr, "Get model names")

            written = int(out_written_ptr[0])
            if written != count:
                for i in range(count):
                    if c_names[i] != ffi.NULL:
                        free_c_string(c_names[i])
                raise SimlinImportError(
                    f"Failed to get model names: got {written}, expected {count}"
                )

            # Convert to Python strings and free C memory
            names: list[str] = []
            for i in range(count):
                if c_names[i] != ffi.NULL:
                    name = c_to_string(c_names[i])
                    free_c_string(c_names[i])
                    if name is not None:
                        names.append(name)

            return names

    def get_model(self, name: str = "") -> Model:
        """Get a model from the project by name.

        Args:
            name: The model name, or empty string for the default/main model

        Returns:
            The requested Model instance

        Raises:
            SimlinImportError: If the model doesn't exist
        """
        from .model import Model

        names = self.get_model_names()
        if name:
            if name not in names:
                raise SimlinImportError(f"Model not found: {name}")
            resolved_name = name
        else:
            if not names:
                raise SimlinImportError("Project contains no models")
            resolved_name = names[0]

        with self._lock:
            self._check_alive()
            c_name = string_to_c(resolved_name) if name else ffi.NULL
            err_ptr = ffi.new("SimlinError **")
            model_ptr = lib.simlin_project_get_model(self._ptr, c_name, err_ptr)
            check_out_error(err_ptr, f"Get model '{name or 'default'}'")

        return Model(model_ptr, project=self, name=resolved_name)

    @property
    def models(self) -> tuple[Model, ...]:
        """All models in this project (immutable tuple).

        Returns:
            Tuple of all Model objects in the project

        Example:
            >>> for model in project.models:
            ...     print(model._name)
        """
        model_names = self.get_model_names()
        return tuple(self.get_model(name) for name in model_names)

    @property
    def main_model(self) -> Model:
        """The main/default model.

        Returns:
            The first/main model in the project

        Raises:
            SimlinImportError: If the project has no models

        Example:
            >>> model = project.main_model
        """
        return self.get_model()

    def get_errors(self) -> list[ErrorDetail]:
        """Get all errors in the project (compilation and validation).

        Returns:
            List of ErrorDetail objects, or empty list if no errors
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            error_ptr = lib.simlin_project_get_errors(self._ptr, err_ptr)
            check_out_error(err_ptr, "Get errors")

        if error_ptr == ffi.NULL:
            return []

        try:
            return _collect_error_details(error_ptr)
        finally:
            lib.simlin_error_free(error_ptr)

    def to_xmile(self) -> bytes:
        """Export the project to XMILE format.

        Returns:
            The XMILE XML data as bytes

        Raises:
            SimlinImportError: If export fails
        """
        with self._lock:
            self._check_alive()
            output_ptr = ffi.new("uint8_t **")
            output_len_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")

            lib.simlin_project_serialize_xmile(self._ptr, output_ptr, output_len_ptr, err_ptr)
            check_out_error(err_ptr, "Export to XMILE")

            if output_ptr[0] == ffi.NULL:
                raise SimlinImportError("Export returned null output")

            try:
                return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
            finally:
                lib.simlin_free(output_ptr[0])

    def _apply_patch_json(
        self,
        patch_json: bytes,
        *,
        dry_run: bool = False,
        allow_errors: bool = False,
        expected_revision: int | None = None,
    ) -> list[ErrorDetail]:
        """Apply a JSON patch, surfacing validation details as Python exceptions.

        Rejection vs diagnostics: the engine REJECTS a patch only for genuine
        validation failures (error-severity diagnostics, or a NEW unit warning
        in a previously-clean model); a rejection raises here with the
        underlying details attached. Separately, the engine reports every
        diagnostic on the patched project -- including warnings that existed
        BEFORE the patch -- through the collected-errors channel. Those are
        informational: an accepted-and-committed patch must not look like a
        failure just because the project already had warnings, so they are
        returned, not raised.

        Args:
            patch_json: JSON-encoded patch data (UTF-8 bytes)
            dry_run: If True, validate without applying changes
            allow_errors: If True, apply even when validation reports errors
            expected_revision: The :attr:`revision` the patch was built
                against; if the project has changed since (a reload from
                disk, another edit), the patch is rejected unapplied

        Returns:
            List of ErrorDetail objects for collected diagnostics (including
            pre-existing warnings on the project)

        Raises:
            SimlinRuntimeError: If the patch is rejected (or fails to
                parse/apply), or the project's revision no longer matches
                ``expected_revision``; the exception carries the underlying
                diagnostics on its ``details`` attribute.
        """
        with self._file_lock:
            if expected_revision is not None and expected_revision != self._sync.revision:
                raise SimlinRuntimeError(
                    f"project changed during edit (revision {expected_revision} -> "
                    f"{self._sync.revision}); the edit was not applied, re-run it "
                    f"against the current contents"
                )
            raised: BaseException | None = None
            with self._lock:
                self._check_alive()
                before = self._engine_revision_locked()
                try:
                    diagnostics = _ffi_apply_patch_json(
                        self._ptr, patch_json, dry_run, allow_errors
                    )
                except BaseException as exc:
                    # A KeyboardInterrupt can surface as the call returns,
                    # after the engine applied the patch: whether it did is
                    # the engine's revision, and what it did is committed.
                    raised = exc
                changed = self._engine_revision_locked() != before
            if not changed:
                if raised is not None:
                    raise raised
                return diagnostics
            # Every accepted mutation funnels through here (edit(),
            # set_sim_specs()); the diagram is brought in step with the
            # variables before the change is committed/saved.
            self._sync_diagram_for_patch(patch_json)
            event, write_error = self._commit_change_locked()
        self._notify(event)
        if raised is not None:
            if write_error is not None:
                raised.add_note(f"the edit was committed but not written: {write_error!r}")
            raise raised
        if write_error is not None:
            raise write_error
        return diagnostics

    def _commit_tool_edit(self, call: Callable[[], _T]) -> _T:
        """Run ``call`` -- a tool call that may edit this project inside the
        engine -- and commit what it changed as :meth:`_apply_patch_json`
        commits an edit: the revision moves, model caches are dropped, a
        file-backed project autosaves, and subscribers are told. The locks
        are an edit's (``_file_lock``, then ``_lock``), held across the call
        so nothing else edits the project between the engine's edit and its
        commit here.

        Whether the engine changed the project is the engine's own statement,
        its contents revision before and after the call: a refused,
        interrupted or cancelled edit leaves it where it was, and nothing is
        committed. That holds whatever the call raised: a KeyboardInterrupt
        that surfaces as the engine returns, after it made the edit, still
        finds the edit committed, and then continues.

        Raises:
            SimlinWriteError: When the edit was made and committed in memory
                but the autosave failed; its ``answer`` is what ``call``
                returned, and ``__cause__`` the failure.
        """
        raised: BaseException | None = None
        output: _T | None = None
        with self._file_lock:
            with self._lock:
                self._check_alive()
                before = self._engine_revision_locked()
                try:
                    output = call()
                except BaseException as exc:
                    raised = exc
                changed = self._engine_revision_locked() != before
            if not changed:
                if raised is not None:
                    raise raised
                return cast("_T", output)
            event, write_error = self._commit_change_locked()
        self._notify(event)
        if raised is not None:
            if write_error is not None:
                raised.add_note(f"the edit was committed but not written: {write_error!r}")
            raise raised
        if write_error is not None:
            raise SimlinWriteError(
                f"the tool's edit was made (revision {event.revision}) but not written: "
                f"{write_error}",
                event.revision,
                answer=output,
            ) from write_error
        return cast("_T", output)

    def _engine_revision_locked(self) -> int:
        """The engine's revision of the project's contents, which every
        mutation of them advances and no read does; the caller holds
        ``_lock``."""
        out_revision = ffi.new("uint64_t *")
        err_ptr = ffi.new("SimlinError **")
        lib.simlin_project_get_revision(self._ptr, out_revision, err_ptr)
        check_out_error(err_ptr, "Read the project's revision")
        return int(out_revision[0])

    def serialize_json(self, format: str = JSON_FORMAT_SIMLIN) -> bytes:
        """Serialize the project to JSON.

        Args:
            format: ``JSON_FORMAT_SIMLIN`` (native Simlin JSON, the default)
                or ``JSON_FORMAT_SDAI`` (the SD-AI interchange format).

        Returns:
            Compact JSON-encoded project data (UTF-8 bytes)

        Raises:
            ValueError: If ``format`` is not one of the two constants
            SimlinRuntimeError: If serialization fails
        """
        if format == JSON_FORMAT_SIMLIN:
            with self._lock:
                self._check_alive()
                return _ffi_serialize_json(self._ptr)
        if format != JSON_FORMAT_SDAI:
            raise ValueError(
                f"unknown JSON format {format!r}; expected "
                f"{JSON_FORMAT_SIMLIN!r} or {JSON_FORMAT_SDAI!r}"
            )
        with self._lock:
            self._check_alive()
            output_ptr = ffi.new("uint8_t **")
            output_len_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_project_serialize_json(
                self._ptr,
                lib.SIMLIN_JSON_FORMAT_SDAI,
                False,  # include_stdlib
                output_ptr,
                output_len_ptr,
                err_ptr,
            )
            check_out_error(err_ptr, "Project SD-AI JSON serialization")
            if output_ptr[0] == ffi.NULL:
                raise SimlinImportError("Serialize returned null output")
            try:
                return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
            finally:
                lib.simlin_free(output_ptr[0])

    def to_mdl(self) -> bytes:
        """Export the project to Vensim MDL format (including the sketch).

        Constructs MDL cannot express (a non-negative flag, a discrete
        lookup) are dropped and reported as ``RuntimeWarning``s, once per
        distinct message for the lifetime of this project.

        Returns:
            The ``.mdl`` text as UTF-8 bytes

        Raises:
            SimlinRuntimeError: If export fails
        """
        with self._lock:
            self._check_alive()
            data, issues = _ffi_serialize_mdl(self._ptr)
        self._warn_once("Vensim export", issues)
        return data

    def _warn_once(self, what: str, issues: list[ErrorDetail]) -> None:
        """Warn of what a writer said of a file.

        An autosaving project exports on every edit, and the same lossy
        constructs (a non-negative flag, a discrete lookup) are dropped
        every time; warn once per distinct message per project -- the same
        rule the watcher applies to bad on-disk content.  A message is
        remembered for the project's lifetime, so a construct that
        disappears and later reappears does not warn again.
        """
        fresh: list[str] = []
        with self._file_lock:
            for issue in issues:
                message = f"simlin: {what}: {issue.details or issue.message}" + (
                    f" ({issue.variable_name})" if issue.variable_name else ""
                )
                if message not in self._export_warned:
                    self._export_warned.add(message)
                    fresh.append(message)
        for message in fresh:
            warnings.warn(message, RuntimeWarning, stacklevel=user_stacklevel())

    def set_sim_specs(self, **kwargs: Any) -> None:
        """Update the project's simulation specifications.

        Args:
            start: Simulation start time (float)
            stop: Simulation stop time (float)
            dt: Time step (float or string)
            save_step: Save step interval (float)
            sim_method: Simulation method (0 for "euler", 1 for "rk4", or string)
            time_units: Time units string
        """
        if not kwargs:
            raise ValueError("set_sim_specs requires at least one field")

        # Read current specs via JSON
        project_json = json.loads(self.serialize_json().decode("utf-8"))
        current = converter.structure(project_json["simSpecs"], JsonSimSpecs)

        # Map from legacy protobuf-style field names to JSON field names
        field_mapping = {"start": "start_time", "stop": "end_time", "sim_method": "method"}

        # Build updates dict
        updates: dict[str, Any] = {}
        for key, value in kwargs.items():
            json_key = field_mapping.get(key, key)
            if json_key == "dt":
                updates["dt"] = validate_dt(value)
            elif json_key == "save_step":
                updates["save_step"] = float(value) if value is not None else 0.0
            elif json_key == "method":
                method_map = {0: "euler", 1: "rk4"}
                if isinstance(value, int):
                    updates["method"] = method_map.get(value, "euler")
                else:
                    updates["method"] = str(value).lower()
            elif json_key in {"start_time", "end_time"}:
                updates[json_key] = float(value)
            elif json_key == "time_units":
                updates["time_units"] = str(value) if value else ""
            else:
                raise ValueError(f"Unknown SimSpecs field: {key}")

        new_specs = dataclasses.replace(current, **updates)

        # Apply patch using JSON
        patch = JsonProjectPatch(project_ops=[SetSimSpecs(sim_specs=new_specs)])
        patch_json = json.dumps(converter.unstructure(patch)).encode("utf-8")
        self._apply_patch_json(patch_json)

    def serialize_protobuf(self) -> bytes:
        """Serialize the project to binary protobuf format.

        Returns:
            The protobuf binary data

        Raises:
            SimlinImportError: If serialization fails
        """
        with self._lock:
            self._check_alive()
            output_ptr = ffi.new("uint8_t **")
            output_len_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")

            lib.simlin_project_serialize_protobuf(self._ptr, output_ptr, output_len_ptr, err_ptr)
            check_out_error(err_ptr, "Project serialization")

            if output_ptr[0] == ffi.NULL:
                raise SimlinImportError("Serialize returned null output")

            try:
                return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
            finally:
                lib.simlin_free(output_ptr[0])

    def auto_layout(self, model_name: str = "main") -> None:
        """Generate and persist an automatic diagram layout for a model.

        Computes positions for every variable and replaces the model's
        diagram views with the result, so the layout survives serialization
        (:meth:`to_xmile`, :meth:`serialize_json`). Rendering does not
        require this: :meth:`render_svg` and :meth:`render_png` generate a
        transient layout automatically when the model has no view. On a
        model that already has a diagram, the existing layout is discarded
        and regenerated (only the zoom level is preserved).

        Args:
            model_name: Name of the model to lay out (default: ``"main"``)

        Raises:
            SimlinRuntimeError: If the model doesn't exist or layout fails
        """
        with self._file_lock:
            event, write_error = self._auto_layout_locked(model_name)
        self._notify(event)
        if write_error is not None:
            raise write_error

    def _auto_layout_locked(self, model_name: str) -> tuple[ChangeEvent, BaseException | None]:
        """:meth:`auto_layout`'s mutate-and-commit half; caller holds
        ``_file_lock`` and notifies of the returned change after releasing
        it."""
        with self._lock:
            self._check_alive()
            _ffi_diagram_sync(self._ptr, model_name)
        return self._commit_change_locked()

    def _ensure_view(self, model_name: str = "main") -> bool:
        """Give ``model_name`` a persisted diagram view if it has none.

        What an interactive display needs before it seeds an editor: the
        editor mounts the model's first view and shows a blank canvas without
        one -- or with an empty one over a model that has variables.  A model
        whose view already places its variables (or that has an empty view
        and no variables) is left exactly as it is and ``False`` is returned;
        otherwise this is :meth:`auto_layout` -- a committed change (revision
        bump, autosave when file-backed, subscribers notified with ``source ==
        "edit"``) -- and ``True``.  Note that for a file-backed project this
        WRITES THE FILE on display (when autosaving and :attr:`writable`;
        under a read-only suffix the layout stays in memory and the project
        is ``dirty``), ``read_only`` widget or not: a sketch-less ``.mdl`` is
        regenerated with a sketch the first time it is shown.  The
        check and the layout happen under ``_file_lock`` so a concurrent edit
        cannot slip between them.

        Raises:
            SimlinRuntimeError: If the model doesn't exist or layout fails
                (nothing is committed).
            Exception: the autosave failure when the layout was committed in
                memory but could not be written; :attr:`dirty` stays set.
        """
        with self._file_lock:
            needing = _models_needing_a_layout_for_display(self.serialize_json())
            if (model_name or "main") not in needing:
                return False
            event, write_error = self._auto_layout_locked(model_name)
        self._notify(event)
        if write_error is not None:
            raise write_error
        return True

    def render_svg(self, model_name: str = "main") -> bytes:
        """Render a model's stock-and-flow diagram as SVG.

        A model without a diagram view (e.g. one built from scratch through
        ``Model.edit()``) is rendered with an automatically generated
        layout; use :meth:`auto_layout` to persist such a layout instead.

        Args:
            model_name: Name of the model to render (default: ``"main"``)

        Returns:
            SVG data as UTF-8 encoded bytes

        Raises:
            SimlinRuntimeError: If the model doesn't exist or rendering fails
        """
        with self._lock:
            self._check_alive()
            return _ffi_render_svg(self._ptr, model_name)

    def render_svg_string(self, model_name: str = "main") -> str:
        """Render a model's stock-and-flow diagram as an SVG string.

        Convenience wrapper around :meth:`render_svg` that decodes the
        result to a Python string.

        Args:
            model_name: Name of the model to render (default: ``"main"``)

        Returns:
            SVG string
        """
        return self.render_svg(model_name).decode("utf-8")

    def render_png(
        self,
        model_name: str = "main",
        *,
        width: int = 0,
        height: int = 0,
    ) -> bytes:
        """Render a model's stock-and-flow diagram as a PNG image.

        Pass ``width=0`` and ``height=0`` (or omit them) to use the SVG's
        intrinsic dimensions. When only one dimension is non-zero the other
        is derived from the aspect ratio. When both are non-zero, ``width``
        takes precedence.

        A model without a diagram view (e.g. one built from scratch through
        ``Model.edit()``) is rendered with an automatically generated
        layout; use :meth:`auto_layout` to persist such a layout instead.

        Args:
            model_name: Name of the model to render (default: ``"main"``)
            width: Target width in pixels (0 for intrinsic)
            height: Target height in pixels (0 for intrinsic)

        Returns:
            PNG image data as bytes

        Raises:
            SimlinRuntimeError: If the model doesn't exist or rendering fails
        """
        with self._lock:
            self._check_alive()
            return _ffi_render_png(self._ptr, model_name, width, height)

    def __enter__(self) -> Self:
        """Context manager entry point."""
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_val: BaseException | None,
        exc_tb: TracebackType | None,
    ) -> None:
        """Context manager exit point with explicit cleanup."""
        self.close()

    def close(self) -> None:
        """Release the engine handle, stop watching, and drop subscribers.

        Idempotent.  Unsaved changes are NOT written; call :meth:`save`
        first if you want them.
        """
        # Detaching the watcher and marking the project closed happen in ONE
        # locked step: a ``watch(True)`` on another thread then either runs
        # before (and its watcher is the one detached here) or after (and is
        # refused as closed) -- never in between, where it would install a
        # poll thread that outlives the close.  The detached watcher is
        # retired after the lock is released (it joins the poll thread,
        # which may be waiting on this lock).
        with self._file_lock:
            old_watcher = self._watcher
            self._watcher = None
            self._listeners.clear()
            self._closed = True
            self._path = None
            self._format = None
        self._retire_watcher(old_watcher)
        with self._lock:
            finalizer = getattr(self, "_finalizer", None)
            if finalizer and getattr(finalizer, "alive", False):
                finalizer()
            self._ptr = ffi.NULL

    def __repr__(self) -> str:
        """Return a string representation of the Project."""
        try:
            with self._lock:
                self._check_alive()
                model_count = self.__get_model_count()
            return f"<Project with {model_count} model(s)>"
        except Exception:
            return "<Project (invalid)>"
