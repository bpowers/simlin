"""Low-level FFI helpers and lifecycle management for simlin.

Thread-safety: The module-level ``_finalizer_refs`` dictionary is
protected by ``_refs_lock`` so that ``_register_finalizer`` is safe to
call from any thread, including free-threaded Python (PEP 703 / 3.13t+).
"""

from __future__ import annotations

import threading
import weakref
from typing import TYPE_CHECKING, Any

# Import the compiled CFFI extension (generated at build time by _ffi_build.py)
from ._clib import ffi, lib  # type: ignore[import-not-found]

if TYPE_CHECKING:
    from collections.abc import Callable

    from .errors import ErrorDetail

# Lock protecting module-level mutable state (_finalizer_refs).
# Required for free-threaded Python where the GIL no longer serialises
# access to pure-Python containers.
_refs_lock = threading.Lock()

# Registry used by tests to observe outstanding objects.
_finalizer_refs: weakref.WeakValueDictionary[int, Any] = weakref.WeakValueDictionary()


def _register_finalizer(obj: Any, cleanup_func: Any, *args: Any) -> None:
    """Register a one-shot weak-ref finalizer and track *obj* for tests."""
    # weakref.finalize guarantees the callback runs at most once.
    finalizer = weakref.finalize(obj, cleanup_func, *args)
    obj._finalizer = finalizer
    with _refs_lock:
        _finalizer_refs[id(obj)] = obj


def string_to_c(s: str | None) -> Any:
    """Convert Python string to C string.

    Note: The returned memory is managed by CFFI and will be garbage collected.
    For long-lived usage or when passing to C functions that might store the pointer,
    consider using a different approach.
    """
    if s is None:
        return ffi.NULL
    return ffi.new("char[]", s.encode("utf-8"))


def c_to_string(c_str: Any) -> str | None:
    if c_str == ffi.NULL:
        return None
    result: str = ffi.string(c_str).decode("utf-8")
    return result


def free_c_string(c_str: Any) -> None:
    if c_str != ffi.NULL:
        lib.simlin_free_string(c_str)


def get_error_string(error_code: Any) -> str:
    """Get error string from SimlinErrorCode.

    Args:
        error_code: Either an int or SimlinErrorCode enum value

    Returns:
        String description of the error
    """
    c_str = lib.simlin_error_str(error_code)
    if c_str == ffi.NULL:
        return f"Unknown error code: {error_code}"
    # Note: simlin_error_str returns a const static string that should NOT be freed
    result: str = ffi.string(c_str).decode("utf-8")
    return result


def extract_error_details(err_ptr: Any) -> list[Any]:
    """Extract error details from a SimlinError pointer.

    Args:
        err_ptr: Pointer to a SimlinError structure

    Returns:
        List of ErrorDetail objects
    """
    from .errors import ErrorCode, ErrorDetail, ErrorKind, ErrorSeverity, UnitErrorKind

    if err_ptr == ffi.NULL:
        return []

    details = []
    count = lib.simlin_error_get_detail_count(err_ptr)
    for i in range(count):
        c_detail = lib.simlin_error_get_detail(err_ptr, i)
        if c_detail != ffi.NULL:
            details.append(
                ErrorDetail(
                    code=coerce_int_enum(ErrorCode, c_detail.code, ErrorCode.GENERIC),
                    message=c_to_string(c_detail.message) or "",
                    model_name=c_to_string(c_detail.model_name),
                    variable_name=c_to_string(c_detail.variable_name),
                    start_offset=c_detail.start_offset,
                    end_offset=c_detail.end_offset,
                    kind=coerce_int_enum(ErrorKind, c_detail.kind, ErrorKind.VARIABLE),
                    unit_error_kind=coerce_int_enum(
                        UnitErrorKind,
                        c_detail.unit_error_kind,
                        UnitErrorKind.NOT_APPLICABLE,
                    ),
                    severity=coerce_int_enum(ErrorSeverity, c_detail.severity, ErrorSeverity.ERROR),
                    details=c_to_string(c_detail.details),
                    element_name=c_to_string(c_detail.element_name),
                )
            )
    return details


def coerce_int_enum(enum_cls: Any, value: int, default: Any) -> Any:
    """Decode C enum values without letting future ABI additions mask the error."""
    try:
        return enum_cls(value)
    except ValueError:
        return default


def check_out_error(out_error_ptr: Any, operation: str = "operation") -> None:
    """Check an out_error pointer and raise exception if error present.

    Args:
        out_error_ptr: Pointer to OutError (SimlinError **) to check
        operation: Description of the operation that failed (for error message)

    Raises:
        SimlinRuntimeError: If an error is present; carries the underlying
            diagnostics on its ``details`` attribute.
    """
    if out_error_ptr[0] == ffi.NULL:
        return

    err = out_error_ptr[0]
    code = lib.simlin_error_get_code(err)
    msg_ptr = lib.simlin_error_get_message(err)
    message = c_to_string(msg_ptr) or "Unknown error"
    details = extract_error_details(err)

    lib.simlin_error_free(err)

    from .errors import ErrorCode, SimlinRuntimeError

    try:
        error_code = ErrorCode(code)
    except ValueError:
        error_code = None

    # The C-side message is the first detail; note how many more there
    # are so a multi-error failure isn't mistaken for a single issue.
    suffix = f" (and {len(details) - 1} more issues)" if len(details) > 1 else ""
    raise SimlinRuntimeError(f"{operation} failed: {message}{suffix}", error_code, details)


def check_error(result: int, operation: str = "operation") -> None:
    """Legacy error checking for int return codes.

    Args:
        result: Integer error code (0 = success, non-zero = error)
        operation: Description of the operation that failed (for error message)

    Raises:
        SimlinRuntimeError: If result is non-zero
    """
    if result != 0:
        from .errors import ErrorCode, SimlinRuntimeError

        error_str = get_error_string(result)
        code = None
        try:
            code = ErrorCode(result)
        except ValueError:
            code = None
        raise SimlinRuntimeError(f"{operation} failed: {error_str}", code)


def apply_patch_json(
    project_ptr: Any,
    patch_json: bytes,
    dry_run: bool,
    allow_errors: bool,
) -> list[ErrorDetail]:
    """Apply a JSON patch to a project.

    Args:
        project_ptr: Pointer to a SimlinProject
        patch_json: JSON-encoded patch data (UTF-8 bytes)
        dry_run: If True, validate without applying changes
        allow_errors: If True, collect errors instead of failing on first error

    Returns:
        List of ErrorDetail objects for collected validation errors

    Raises:
        SimlinRuntimeError: If operation fails
    """
    c_patch = ffi.new("uint8_t[]", patch_json)
    out_collected_errors_ptr = ffi.new("SimlinError **")
    err_ptr = ffi.new("SimlinError **")

    lib.simlin_project_apply_patch(
        project_ptr,
        c_patch,
        len(patch_json),
        dry_run,
        allow_errors,
        out_collected_errors_ptr,
        err_ptr,
    )
    errors: list[ErrorDetail] = []
    errors_ptr = out_collected_errors_ptr[0]
    try:
        check_out_error(err_ptr, "Apply JSON patch")
        if errors_ptr != ffi.NULL:
            errors = extract_error_details(errors_ptr)
        return errors
    finally:
        if errors_ptr != ffi.NULL:
            lib.simlin_error_free(errors_ptr)


def model_get_var_json(model_ptr: Any, var_name: str) -> bytes | None:
    """Get a single variable from a model as tagged JSON.

    Args:
        model_ptr: Pointer to a SimlinModel
        var_name: Name of the variable to query

    Returns:
        JSON bytes for the variable, or None if the variable does not exist

    Raises:
        SimlinRuntimeError: If the operation fails for a reason other than
            the variable not existing
    """
    output_ptr = ffi.new("uint8_t **")
    output_len_ptr = ffi.new("uintptr_t *")
    err_ptr = ffi.new("SimlinError **")
    c_name = string_to_c(var_name)

    lib.simlin_model_get_var_json(
        model_ptr,
        c_name,
        output_ptr,
        output_len_ptr,
        err_ptr,
    )

    if err_ptr[0] != ffi.NULL:
        err = err_ptr[0]
        code = lib.simlin_error_get_code(err)
        from .errors import ErrorCode

        if code == ErrorCode.DOES_NOT_EXIST.value:
            lib.simlin_error_free(err)
            return None
        # Re-pack and let check_out_error raise
        err_ptr_recheck = ffi.new("SimlinError **")
        err_ptr_recheck[0] = err
        check_out_error(err_ptr_recheck, f"Get variable JSON for '{var_name}'")

    try:
        return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
    finally:
        lib.simlin_free(output_ptr[0])


def model_get_var_names(
    model_ptr: Any, type_mask: int = 0, filter_str: str | None = None
) -> list[str]:
    """Get variable names from a model, optionally filtered.

    Args:
        model_ptr: Pointer to a SimlinModel
        type_mask: Bitmask of variable types (0 = all). Use VARTYPE_STOCK=1,
            VARTYPE_FLOW=2, VARTYPE_AUX=4, VARTYPE_MODULE=8.
        filter_str: Substring filter on canonicalized names. None = no filter.

    Returns:
        List of canonical variable name strings

    Raises:
        SimlinRuntimeError: If the operation fails
    """
    c_filter = string_to_c(filter_str)
    count_ptr = ffi.new("uintptr_t *")
    err_ptr = ffi.new("SimlinError **")

    lib.simlin_model_get_var_count(model_ptr, type_mask, c_filter, count_ptr, err_ptr)
    check_out_error(err_ptr, "Get model variable count")

    count = count_ptr[0]
    if count == 0:
        return []

    name_ptrs = ffi.new("char *[]", count)
    written_ptr = ffi.new("uintptr_t *")
    err_ptr2 = ffi.new("SimlinError **")

    lib.simlin_model_get_var_names(
        model_ptr, type_mask, c_filter, name_ptrs, count, written_ptr, err_ptr2
    )
    check_out_error(err_ptr2, "Get model variable names")

    names: list[str] = []
    for i in range(written_ptr[0]):
        if name_ptrs[i] != ffi.NULL:
            name = ffi.string(name_ptrs[i]).decode("utf-8")
            lib.simlin_free_string(name_ptrs[i])
            names.append(name)
    return names


def model_get_sim_specs_json(model_ptr: Any) -> bytes:
    """Get the effective sim specs for a model as JSON.

    Args:
        model_ptr: Pointer to a SimlinModel

    Returns:
        JSON-encoded sim specs (UTF-8 bytes)

    Raises:
        SimlinRuntimeError: If the operation fails
    """
    output_ptr = ffi.new("uint8_t **")
    output_len_ptr = ffi.new("uintptr_t *")
    err_ptr = ffi.new("SimlinError **")

    lib.simlin_model_get_sim_specs_json(
        model_ptr,
        output_ptr,
        output_len_ptr,
        err_ptr,
    )
    check_out_error(err_ptr, "Get sim specs JSON")

    try:
        return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
    finally:
        lib.simlin_free(output_ptr[0])


def serialize_json(project_ptr: Any) -> bytes:
    """Serialize a project to JSON format.

    Args:
        project_ptr: Pointer to a SimlinProject

    Returns:
        JSON-encoded project data (UTF-8 bytes)

    Raises:
        SimlinRuntimeError: If serialization fails
    """
    output_ptr = ffi.new("uint8_t **")
    output_len_ptr = ffi.new("uintptr_t *")
    err_ptr = ffi.new("SimlinError **")

    # SimlinJsonFormat::Native = 0, include_stdlib = false
    lib.simlin_project_serialize_json(
        project_ptr,
        0,  # SIMLIN_JSON_FORMAT_NATIVE
        False,  # include_stdlib
        output_ptr,
        output_len_ptr,
        err_ptr,
    )
    check_out_error(err_ptr, "Project JSON serialization")

    try:
        return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
    finally:
        lib.simlin_free(output_ptr[0])


def serialize_mdl(project_ptr: Any) -> tuple[bytes, list[ErrorDetail]]:
    """Serialize a project to Vensim MDL text.

    The MDL surface cannot represent every construct, and the engine splits
    the gap in two. A structural impossibility (a project with more than one
    ordinary model, an ordinary module instance) is a hard failure and
    raises. A lossy-but-representable construct (a dropped non-negative
    flag, a discrete lookup emitted as continuous, a truncated group name)
    never fails the export: the text is still produced and each such
    degradation is returned as a ``Warning``-severity ``ErrorDetail``,
    mirroring how ``apply_patch_json`` returns collected diagnostics for an
    accepted patch.

    Args:
        project_ptr: Pointer to a SimlinProject

    Returns:
        ``(mdl_text, warnings)``: the MDL document as UTF-8 bytes and the
        (possibly empty) list of lossiness warnings

    Raises:
        SimlinRuntimeError: If the project cannot be expressed as MDL
    """
    return _text_and_warnings(
        "Project MDL serialization",
        lambda *out: lib.simlin_project_serialize_mdl(project_ptr, *out),
    )


def save_into(project_ptr: Any, format: int, original: bytes) -> tuple[bytes, list[ErrorDetail]]:
    """Save a project into the XMILE or Vensim file it was opened from.

    The text returned is ``original`` changed where the project was edited and
    nowhere else, so what no project keeps of a file (interface pages, sliders,
    comments) stays; a project that was not edited gives back the same bytes.
    When the edits cannot be made in ``original``, or it is not a file a
    project opens from, the project is written alone and the first warning says
    so and what that leaves out.

    Args:
        project_ptr: Pointer to a SimlinProject
        format: ``SIMLIN_SAVE_FORMAT_XMILE`` or ``SIMLIN_SAVE_FORMAT_MDL``, the file's
        original: The bytes the file holds now

    Returns:
        ``(text, warnings)``: the bytes to put in the file, and what is to be
        said of them, as :func:`serialize_mdl` returns it

    Raises:
        SimlinRuntimeError: If the project cannot be written in the format
    """
    return _text_and_warnings(
        "Save into file",
        # No directory of data: a file that needs one does not open here.
        lambda *out: lib.simlin_project_save_into(
            project_ptr, format, original, len(original), ffi.NULL, 0, *out
        ),
    )


def _text_and_warnings(
    what: str, write: Callable[[Any, Any, Any, Any], None]
) -> tuple[bytes, list[ErrorDetail]]:
    """The bytes and the warnings of a writer that takes, last, where to put
    its buffer, the buffer's length, its warnings and its error."""
    output_ptr = ffi.new("uint8_t **")
    output_len_ptr = ffi.new("uintptr_t *")
    out_collected_errors_ptr = ffi.new("SimlinError **")
    err_ptr = ffi.new("SimlinError **")

    write(output_ptr, output_len_ptr, out_collected_errors_ptr, err_ptr)
    warnings_ptr = out_collected_errors_ptr[0]
    try:
        # On a hard error the engine leaves output_ptr NULL (simlin_free of
        # NULL is a no-op) and no warnings handle, so both frees below are
        # unconditional and cover every exit, including extract_error_details
        # raising.
        check_out_error(err_ptr, what)
        warnings: list[ErrorDetail] = []
        if warnings_ptr != ffi.NULL:
            warnings = extract_error_details(warnings_ptr)
        return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0])), warnings
    finally:
        lib.simlin_free(output_ptr[0])
        if warnings_ptr != ffi.NULL:
            lib.simlin_error_free(warnings_ptr)


def replace_contents(dst_project_ptr: Any, src_project_ptr: Any) -> None:
    """Replace the contents of one project in place with another's.

    ``dst`` shares ``src``'s datamodel until either is edited (the edit copies
    it first). ``Model`` objects already obtained from ``dst`` (which hold
    the project pointer plus a model name) stay valid and observe the new
    contents on their next call. ``src`` is only read: its refcount is
    untouched and it may be closed immediately afterwards. This is the
    primitive for reloading a project from disk: open the new bytes with the
    matching ``simlin_project_open_*`` into a scratch project, then replace
    from it, so every format is covered without per-format variants.

    This is a pointer-level operation: it does not know about the Python
    wrappers, so the caller owns invalidating any Python-side caches held
    against the old contents -- in particular ``Model._invalidate_caches()``
    for every ``Model`` on ``dst`` (its ``_cached_base_case`` was run
    against the replaced model).

    A model name present in a live ``Model`` but absent from the replacement
    is not invalidated: queries through it raise ``BadModelName`` and a sim
    created through it fails on first run, until a model of that name exists
    again. A ``Sim`` created BEFORE the replace is a stale snapshot for the
    simulation calls (``run_to``, ``get_series``, ``reset``): it keeps the
    program it compiled. Its sim-bearing analysis calls (runtime loops,
    links) are NOT snapshots -- they enumerate from the project's current
    contents and read the stale results by position -- so create and run a
    new ``Sim`` after a replace before analyzing.

    Args:
        dst_project_ptr: Pointer to the SimlinProject to overwrite
        src_project_ptr: Pointer to the SimlinProject to copy from

    Raises:
        SimlinRuntimeError: If either pointer is NULL
    """
    err_ptr = ffi.new("SimlinError **")
    lib.simlin_project_replace_contents(dst_project_ptr, src_project_ptr, err_ptr)
    check_out_error(err_ptr, "Replace project contents")


def open_json(json_data: bytes) -> Any:
    """Open a project from JSON data.

    Args:
        json_data: JSON-encoded project data (UTF-8 bytes)

    Returns:
        Pointer to SimlinProject

    Raises:
        SimlinRuntimeError: If parsing or opening fails
    """
    c_data = ffi.new("uint8_t[]", json_data)
    err_ptr = ffi.new("SimlinError **")

    # SIMLIN_JSON_FORMAT_NATIVE = 0
    project_ptr = lib.simlin_project_open_json(c_data, len(json_data), 0, err_ptr)
    check_out_error(err_ptr, "Open JSON project")

    return project_ptr


def diagram_sync(project_ptr: Any, model_name: str, patch_json: bytes | None = None) -> None:
    """Lay out a model's diagram, replacing its views in place.

    With ``patch_json`` (the UTF-8 JSON project patch that was just applied
    with ``apply_patch_json``), the engine uses incremental layout: elements
    the patch touched are placed and every existing element keeps its
    position, so a variable created programmatically gets a diagram element
    without disturbing a hand-arranged view. When the patch has no
    operations for ``model_name`` and the model already has a non-empty
    view, the view is left untouched. Incremental layout needs an existing
    non-empty view to be incremental against; a model with no view is laid
    out from scratch either way.

    With ``patch_json=None`` the engine always generates a full layout from
    scratch (existing positions are discarded; only the zoom is kept).

    Args:
        project_ptr: Pointer to a SimlinProject
        model_name: Name of the model to lay out
        patch_json: The applied JSON project patch, or None for a full relayout

    Raises:
        SimlinRuntimeError: If the model doesn't exist, the patch does not
            parse, or layout fails
    """
    c_name = string_to_c(model_name)
    # A ``char[]`` built from bytes is NUL-terminated, which is what the
    # ``const char *patch_json`` parameter expects.
    c_patch = ffi.NULL if patch_json is None else ffi.new("char[]", patch_json)
    err_ptr = ffi.new("SimlinError **")

    lib.simlin_project_diagram_sync(project_ptr, c_name, c_patch, err_ptr)
    check_out_error(err_ptr, f"Auto-layout for model '{model_name}'")


def render_svg(project_ptr: Any, model_name: str) -> bytes:
    """Render a project model's diagram as SVG.

    Args:
        project_ptr: Pointer to a SimlinProject
        model_name: Name of the model to render

    Returns:
        SVG data as UTF-8 bytes

    Raises:
        SimlinRuntimeError: If rendering fails
    """
    c_name = string_to_c(model_name)
    output_ptr = ffi.new("uint8_t **")
    output_len_ptr = ffi.new("uintptr_t *")
    err_ptr = ffi.new("SimlinError **")

    lib.simlin_project_render_svg(
        project_ptr,
        c_name,
        output_ptr,
        output_len_ptr,
        err_ptr,
    )
    check_out_error(err_ptr, f"Render SVG for model '{model_name}'")

    try:
        return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
    finally:
        lib.simlin_free(output_ptr[0])


def render_png(
    project_ptr: Any,
    model_name: str,
    width: int = 0,
    height: int = 0,
) -> bytes:
    """Render a project model's diagram as a PNG image.

    Pass ``width=0`` and ``height=0`` (or omit them) to use the SVG's
    intrinsic dimensions. When only one dimension is non-zero the other
    is derived from the aspect ratio. When both are non-zero, ``width``
    takes precedence.

    Args:
        project_ptr: Pointer to a SimlinProject
        model_name: Name of the model to render
        width: Target width in pixels (0 for intrinsic)
        height: Target height in pixels (0 for intrinsic)

    Returns:
        PNG image data as bytes

    Raises:
        SimlinRuntimeError: If rendering fails
    """
    c_name = string_to_c(model_name)
    output_ptr = ffi.new("uint8_t **")
    output_len_ptr = ffi.new("uintptr_t *")
    err_ptr = ffi.new("SimlinError **")

    lib.simlin_project_render_png(
        project_ptr,
        c_name,
        width,
        height,
        output_ptr,
        output_len_ptr,
        err_ptr,
    )
    check_out_error(err_ptr, f"Render PNG for model '{model_name}'")

    try:
        return bytes(ffi.buffer(output_ptr[0], output_len_ptr[0]))
    finally:
        lib.simlin_free(output_ptr[0])


__all__ = [
    "_finalizer_refs",
    "_refs_lock",
    "_register_finalizer",
    "apply_patch_json",
    "c_to_string",
    "check_error",
    "check_out_error",
    "diagram_sync",
    "extract_error_details",
    "ffi",
    "free_c_string",
    "get_error_string",
    "lib",
    "model_get_sim_specs_json",
    "model_get_var_json",
    "model_get_var_names",
    "open_json",
    "render_png",
    "render_svg",
    "replace_contents",
    "save_into",
    "serialize_json",
    "serialize_mdl",
    "string_to_c",
]
