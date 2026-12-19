"""Model class for working with system dynamics models.

Thread-safety: ``Model`` instances own a ``threading.Lock`` that
protects the underlying ``_ptr`` and the ``_cached_base_case`` field.
The targeted FFI queries (``model_get_var_json``, etc.) operate
directly on the model pointer, so there is no need for double-checked
locking or cross-lock ordering with the parent ``Project``.
"""

from __future__ import annotations

import json
import threading
import warnings
from typing import TYPE_CHECKING, Any, Self, TypeVar

import numpy as np

from ._dt import parse_dt
from ._ffi import (
    _register_finalizer,
    c_to_string,
    check_out_error,
    ffi,
    free_c_string,
    lib,
    model_get_sim_specs_json,
    model_get_var_json,
    model_get_var_names,
    string_to_c,
)
from ._widget_core import user_stacklevel
from .analysis import Analysis, Link, LinkPolarity, Loop, LoopPolarity, Partition
from .diagram import Diagram
from .errors import (
    ErrorKind,
    ErrorSeverity,
    SimlinAssetError,
    SimlinDependencyError,
    SimlinError,
    SimlinRuntimeError,
)
from .json_converter import converter, structure_variable
from .json_types import (
    DeleteVariable,
    DeleteView,
    JsonModelOperation,
    JsonModelPatch,
    JsonProjectPatch,
    RenameVariable,
    SetLoopName,
    UpdateStockFlows,
    UpsertAux,
    UpsertFlow,
    UpsertModule,
    UpsertStock,
    UpsertView,
)
from .json_types import (
    View as JsonView,
)
from .types import (
    Aux,
    Flow,
    ModelIssue,
    Module,
    Stock,
    TimeSpec,
    UnitIssue,
    Variable,
)

if TYPE_CHECKING:
    from collections.abc import Sequence
    from pathlib import Path
    from types import TracebackType

    from .project import Project
    from .run import Run
    from .sim import Sim
    from .widget import ModelWidget


# Variable type bitmask constants, matching SIMLIN_VARTYPE_* from the C FFI.
VARTYPE_STOCK: int = 1 << 0
VARTYPE_FLOW: int = 1 << 1
VARTYPE_AUX: int = 1 << 2
VARTYPE_MODULE: int = 1 << 3


V = TypeVar("V", Stock, Flow, Aux, Module)


class ModelPatchBuilder:
    """Accumulates model operations before applying them as JSON."""

    def __init__(self, model_name: str) -> None:
        self._model_name = model_name
        self._ops: list[JsonModelOperation] = []

    @property
    def model_name(self) -> str:
        return self._model_name

    def has_operations(self) -> bool:
        return bool(self._ops)

    def build(self) -> JsonModelPatch:
        return JsonModelPatch(name=self._model_name, ops=list(self._ops))

    def upsert(self, var: V) -> V:
        """Insert or update a variable (Stock, Flow, Aux, or Module).

        The variable's type selects the operation; the variable is returned
        unchanged so calls compose with ``dataclasses.replace``:

            patch.upsert(replace(current["rate"], equation="0.5"))
        """
        match var:
            case Stock():
                self._ops.append(UpsertStock(stock=var))
            case Flow():
                self._ops.append(UpsertFlow(flow=var))
            case Aux():
                self._ops.append(UpsertAux(aux=var))
            case Module():
                self._ops.append(UpsertModule(module=var))
            case _:
                raise TypeError(
                    f"upsert expects a Stock, Flow, Aux, or Module, got {type(var).__name__}"
                )
        return var

    def delete_variable(self, ident: str) -> None:
        self._ops.append(DeleteVariable(ident=ident))

    def rename_variable(self, current_ident: str, new_ident: str) -> None:
        self._ops.append(RenameVariable(from_=current_ident, to=new_ident))

    def upsert_view(self, index: int, view: JsonView) -> JsonView:
        self._ops.append(UpsertView(index=index, view=view))
        return view

    def delete_view(self, index: int) -> None:
        self._ops.append(DeleteView(index=index))

    def update_stock_flows(
        self,
        ident: str,
        inflows: Sequence[str],
        outflows: Sequence[str],
    ) -> None:
        """Replace a stock's inflow and outflow lists, leaving every other
        field of the stock untouched.

        Equivalent to ``upsert(replace(current[ident], inflows=..., outflows=...))``
        but does not need the current definition in hand, so it composes
        with patches built from a variable name alone.
        """
        self._ops.append(
            UpdateStockFlows(ident=ident, inflows=list(inflows), outflows=list(outflows))
        )

    def set_loop_name(
        self, name: str, variables: list[str], description: str | None = None
    ) -> None:
        """Pin (name) a feedback loop by the variables forming its cycle.

        Pinning forces the LTM engine to ALWAYS score this loop, even in
        discovery mode, whose reported list is capped and might not name it. The
        pinned loop then appears in ``model.loops`` / ``run.loops`` and its
        score is readable via ``Sim.get_relative_loop_score`` by the loop's
        ``pin{n}`` id. ``variables`` lists the loop's member variables (order
        is irrelevant; the cycle is recovered from the causal graph).

        ``variables`` must be plain variable idents. An element-subscripted
        name (``"c_in_mixed_layer[deterministic]"``) is rejected with a
        ``does_not_exist`` error -- and that is exactly the form
        ``Analysis.loops`` reports on an arrayed model, so a discovered loop
        cannot be handed back verbatim. Stripping the subscripts pins the whole
        apply-to-all family rather than the single element instance discovery
        found; pinning one element is not expressible today.

        .. note::
            A pinned loop occupies its own single-slot cycle partition.  When
            it is the only loop scored in that partition -- always so in
            discovery mode, where no enumerated loop scores exist --
            ``Sim.get_relative_loop_score`` degenerates to ``+1``/``-1``
            (active/inactive) because there is nothing to normalize against.
            The RAW ``loop_score`` series is the informative one for a lone
            pin; read it via ``Sim.get_series`` using the synthetic variable
            name for the loop's raw score (the ``loop_score`` synthetic with
            the ``pin{n}`` id, joined by the U+205A separator).  Multiple pins
            on stocks in the same SCC partition DO normalize against each other.
        """
        self._ops.append(SetLoopName(variables=list(variables), name=name, description=description))


class _ModelEditContext:
    def __init__(self, model: Model, dry_run: bool, allow_errors: bool) -> None:
        self._model = model
        self._dry_run = dry_run
        self._allow_errors = allow_errors
        self._current: dict[str, Variable] = {}
        self._patch = ModelPatchBuilder(model._name or "")
        self._base_revision: int | None = None

    def __enter__(self) -> tuple[dict[str, Variable], ModelPatchBuilder]:
        # The revision the edit is built against; if the project changes
        # before the block exits (a reload from disk, another edit), the
        # patch would be applied to contents ``current`` never described,
        # so it is rejected instead (see Project._apply_patch_json).
        project = self._model._project
        self._base_revision = project.revision if project is not None else None
        with self._model._lock:
            self._model._check_alive()
            names = model_get_var_names(self._model._ptr)

        model_name = self._model._name
        self._patch = ModelPatchBuilder(model_name)

        self._current = {}
        for name in names:
            with self._model._lock:
                self._model._check_alive()
                raw = model_get_var_json(self._model._ptr, name)
            if raw is None:
                continue
            var_dict = json.loads(raw.decode("utf-8"))
            display_name = var_dict.get("name", "")
            self._current[display_name] = structure_variable(var_dict)

        return self._current, self._patch

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        if exc_type is not None:
            return

        if not self._patch.has_operations():
            return

        project = self._model._project
        if project is None:
            raise SimlinRuntimeError("Model is not attached to a Project")

        # Build JSON patch
        project_patch = JsonProjectPatch(models=[self._patch.build()])
        patch_dict = converter.unstructure(project_patch)
        patch_json = json.dumps(patch_dict).encode("utf-8")

        # The project invalidates every attached model's caches (this one
        # included) as part of committing the change.
        project._apply_patch_json(
            patch_json,
            dry_run=self._dry_run,
            allow_errors=self._allow_errors,
            expected_revision=self._base_revision,
        )


class Model:
    """Represents a system dynamics model within a project.

    A model contains variables, equations, and structure that define
    the system dynamics simulation.  Models can be simulated by
    creating ``Sim`` instances.

    Thread-safety: individual instances are safe to use from multiple
    threads.  All public methods acquire an internal lock before
    touching mutable state.
    """

    def __init__(self, ptr: Any, project: Project | None = None, name: str | None = None) -> None:
        """Initialize a Model from a C pointer."""
        if ptr == ffi.NULL:
            raise ValueError("Cannot create Model from NULL pointer")
        self._lock = threading.Lock()
        self._ptr = ptr
        self._project = project
        self._name = name or ""
        _register_finalizer(self, lib.simlin_model_unref, ptr)

        self._cached_base_case: Run | None = None
        self._selection: tuple[str, ...] = ()
        if project is not None:
            project._register_model(self)

    def _check_alive(self) -> None:
        """Raise if the underlying C object has been freed.

        Must be called while ``_lock`` is held.
        """
        if self._ptr == ffi.NULL:
            raise SimlinRuntimeError("Model has been closed")

    @property
    def project(self) -> Project | None:
        """The Project this model belongs to.

        Returns:
            The parent Project instance, or None if this model is not attached to a project
        """
        return self._project

    def _require_project(self) -> Project:
        if self._project is None:
            raise SimlinRuntimeError("Model is not attached to a Project")
        return self._project

    # ── file-backing proxies (see Project) ──────────────────────────────

    @property
    def path(self) -> Path | None:
        """The file the containing project is backed by, or ``None``."""
        return self._require_project().path

    @property
    def revision(self) -> int:
        """The containing project's revision (see :attr:`Project.revision`)."""
        return self._require_project().revision

    @property
    def dirty(self) -> bool:
        """Whether the containing project has unsaved changes."""
        return self._require_project().dirty

    @property
    def writable(self) -> bool:
        """Whether the containing project can write its file (see
        :attr:`Project.writable`): ``False`` in memory and under a read-only
        suffix such as ``.vpm``, where edits stay in memory until
        ``project.save_as()``."""
        return self._require_project().writable

    def save(self, *, force: bool = False) -> None:
        """Save the containing project to its file (see :meth:`Project.save`;
        ``force=True`` overwrites a file another tool changed)."""
        self._require_project().save(force=force)

    def reload(self) -> bool:
        """Reload the containing project from its file (see
        :meth:`Project.reload`); this handle stays valid."""
        return self._require_project().reload()

    @property
    def selection(self) -> tuple[str, ...]:
        """Variable names currently selected in an interactive display of
        this model (empty when none is shown or nothing is selected).  Set
        by the widget layer; readable so a cell can ask what the human is
        looking at."""
        with self._lock:
            return self._selection

    @selection.setter
    def selection(self, names: tuple[str, ...] | list[str]) -> None:
        with self._lock:
            self._selection = tuple(names)

    # ── display ─────────────────────────────────────────────────────────

    def diagram(self) -> Diagram:
        """Render this model's stock-and-flow diagram.

        A model without a saved view is drawn with a transient automatic
        layout (nothing is persisted; use ``project.auto_layout()`` for
        that).  The result displays inline in notebooks.
        """
        project = self._require_project()
        return Diagram(project.render_svg_string(self._name or "main"))

    def _svg_mimebundle(self) -> dict[str, str]:
        """The static ``image/svg+xml`` representation, the fallback for
        renderers that cannot show an interactive widget."""
        return {"image/svg+xml": self.diagram().svg}

    def widget(
        self,
        *,
        height: int = 600,
        theme: str = "auto",
        read_only: bool = False,
        max_snapshot_bytes: int | None = None,
    ) -> ModelWidget:
        """An interactive diagram editor for this model, for a notebook cell.

        Edits made in the browser are applied to the project exactly like
        :meth:`edit` (written to the file, ``revision`` bumped, ``on_change``
        subscribers told with ``source == "widget"``); Python edits and
        external changes to the file appear in the editor.  Displaying the
        model itself does the same thing (``_repr_mimebundle_``), with an SVG
        fallback for static renderers; call this to keep a handle on the
        widget or to set its options.

        A model with no diagram view yet (one built from scratch through
        :meth:`edit`, a sketch-less ``.mdl``) is laid out first -- the same
        committed change as ``project.auto_layout()``: ``revision`` advances
        and a file-backed project writes the file, ``read_only`` or not --
        because the editor mounts the model's first view (see the README's
        "Interactive Editing in Notebooks").  A model whose view already
        places its variables is shown as it is.

        Args:
            height: Editor height in CSS pixels.
            theme: ``"auto"`` (follow the notebook), ``"light"``, or ``"dark"``.
            read_only: Show the diagram without allowing edits.
            max_snapshot_bytes: Largest edit the editor sends back to the
                kernel, measured on the wire (the project as native JSON,
                JSON-string-escaped, in UTF-8 bytes); the default,
                ``simlin._widget_core.MAX_SNAPSHOT_BYTES`` (8 MiB), stays
                inside the notebook server's 10 MiB websocket message limit.
                Raise it only together with that server limit.

        Raises:
            SimlinDependencyError: if the ``notebook`` extra is not
                installed (``pip install "pysimlin[notebook]"``); the
                message carries the install line for the running host.
            SimlinAssetError: if the widget's JS/wasm assets are missing
                from the installation.
            SimlinRuntimeError: if this model is not attached to a project.
        """
        # Imported here: anywidget/ipywidgets are the optional ``notebook``
        # extra, and ``import simlin`` never pays for them (a few hundred
        # milliseconds) unless a widget is used.
        from ._widget_core import import_widget_module

        widget_class: type[ModelWidget] = import_widget_module().ModelWidget
        options: dict[str, Any] = {"height": height, "theme": theme, "read_only": read_only}
        if max_snapshot_bytes is not None:
            options["max_snapshot_bytes"] = max_snapshot_bytes
        return widget_class(self, **options)

    def _repr_mimebundle_(
        self, include: object = None, exclude: object = None
    ) -> tuple[dict[str, Any], dict[str, Any]]:
        """Display as a fresh :meth:`widget` plus the static SVG.

        Each display creates a new widget (each subscribes to the project;
        the browser shares one compiled engine per page), and the model
        keeps no reference to any of them.  The SVG rides in the same
        bundle so nbconvert, GitHub, and other static renderers show the
        diagram; a model whose diagram cannot be rendered still gets the
        interactive view (with a warning).  Conversely, when the
        ``notebook`` extra is not installed, or the widget's assets are
        missing from the installation, the display degrades to the SVG and
        a ``RuntimeWarning`` carrying the actionable message (the install
        line, the missing file) -- a notebook user then sees the diagram and
        the fix rather than a traceback; :meth:`widget` itself still raises.
        The warning is attributed to the user's cell (``user_stacklevel``:
        the display formatter frames between the cell and this method are
        skipped, else it would point at IPython's ``formatters.py`` and be
        shown once per kernel session); the same message also rides in the
        bundle's ``text/plain``, which Python's once-per-location warning
        filter never dedupes.
        """
        data: dict[str, Any] = {}
        metadata: dict[str, Any] = {}
        unavailable: str | None = None
        try:
            widget = self.widget()
        except (SimlinDependencyError, SimlinAssetError) as exc:
            unavailable = str(exc)
            warnings.warn(
                f"simlin: showing the static diagram only; the interactive editor is "
                f"unavailable because {unavailable}",
                RuntimeWarning,
                stacklevel=user_stacklevel(),
            )
        else:
            bundle = widget._repr_mimebundle_()
            if isinstance(bundle, tuple):
                data, metadata = dict(bundle[0]), dict(bundle[1])
            elif isinstance(bundle, dict):
                data = dict(bundle)
        data["text/plain"] = (
            repr(self)
            if unavailable is None
            else f"{self!r} -- interactive editor unavailable: {unavailable}"
        )
        try:
            data.update(self._svg_mimebundle())
        except SimlinError as exc:
            warnings.warn(
                f"simlin: no static diagram for this model ({exc}); only the interactive "
                f"widget is displayed",
                RuntimeWarning,
                stacklevel=2,
            )
        return data, metadata

    def get_variable(self, name: str) -> Variable | None:
        """Get a single variable by name, or None if not found.

        Args:
            name: The variable name to look up

        Returns:
            A Stock, Flow, Aux, or Module object, or None if not found.
        """
        with self._lock:
            self._check_alive()
            raw = model_get_var_json(self._ptr, name)

        if raw is None:
            return None
        var_dict = json.loads(raw.decode("utf-8"))
        return structure_variable(var_dict)

    def get_incoming_links(self, var_name: str) -> list[str]:
        """Get the dependencies (incoming links) for a given variable.

        For flows and auxiliary variables, returns dependencies from their equations.
        For stocks, returns dependencies from their initial value equation.

        Args:
            var_name: The name of the variable to query

        Returns:
            List of variable names that this variable depends on

        Raises:
            SimlinRuntimeError: If the variable doesn't exist or operation fails
        """
        with self._lock:
            self._check_alive()
            c_var_name = string_to_c(var_name)

            # First query the number of dependencies
            out_written_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_model_get_incoming_links(
                self._ptr, c_var_name, ffi.NULL, 0, out_written_ptr, err_ptr
            )
            check_out_error(err_ptr, f"Get incoming links count for '{var_name}'")

            count = int(out_written_ptr[0])
            if count == 0:
                return []

            # Allocate array for dependency names
            c_deps = ffi.new("char *[]", count)
            out_written_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")

            # Get the actual dependencies
            lib.simlin_model_get_incoming_links(
                self._ptr, c_var_name, c_deps, count, out_written_ptr, err_ptr
            )
            check_out_error(err_ptr, f"Get incoming links for '{var_name}'")

            actual_count = int(out_written_ptr[0])
            if actual_count != count:
                for i in range(count):
                    if c_deps[i] != ffi.NULL:
                        free_c_string(c_deps[i])
                raise SimlinRuntimeError(
                    f"Failed to get incoming links for '{var_name}': "
                    f"count mismatch (expected {count}, got {actual_count})"
                )

            # Convert to Python strings and free C memory
            deps: list[str] = []
            for i in range(count):
                if c_deps[i] != ffi.NULL:
                    name = c_to_string(c_deps[i])
                    free_c_string(c_deps[i])
                    if name is not None:
                        deps.append(name)

            return deps

    def get_links(self) -> list[Link]:
        """Get all causal links in the model (static analysis).

        This returns the structural links in the model without simulation data,
        with each link's statically analyzed polarity (``+``, ``-``, or ``?``
        when the equation's monotonicity cannot be determined). Macro/module
        internals (e.g. the stocks inside a SMOOTH) are collapsed into composite
        edges between the variables the modeler authored, matching
        ``Sim.get_links()``'s default view.

        To get links with LTM scores, run a simulation with enable_ltm=True
        and call get_links() on the Sim instance.

        Returns:
            List of Link objects representing causal relationships
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            links_ptr = lib.simlin_model_get_links(self._ptr, err_ptr)
            check_out_error(err_ptr, "Get links")

        if links_ptr == ffi.NULL:
            return []

        try:
            if links_ptr.count == 0:
                return []

            links = []
            for i in range(links_ptr.count):
                c_link = links_ptr.links[i]

                link = Link(
                    from_var=c_to_string(getattr(c_link, "from")) or "",
                    to_var=c_to_string(c_link.to) or "",
                    polarity=LinkPolarity(c_link.polarity),
                    score=None,  # No scores in static analysis
                )
                links.append(link)

            return links

        finally:
            lib.simlin_free_links(links_ptr)

    def _invalidate_caches(self) -> None:
        """Invalidate all cached data. Called after model edits."""
        with self._lock:
            self._cached_base_case = None

    def get_var_names(self, type_mask: int = 0, filter_str: str | None = None) -> list[str]:
        """Get canonical variable names, optionally filtered.

        Args:
            type_mask: Bitmask of variable types (0 = all).
                Compose with ``VARTYPE_STOCK | VARTYPE_FLOW | VARTYPE_AUX | VARTYPE_MODULE``.
            filter_str: Substring filter on canonicalized names. None = no filter.

        Returns:
            List of canonical variable name strings
        """
        with self._lock:
            self._check_alive()
            return model_get_var_names(self._ptr, type_mask, filter_str)

    @property
    def variables(self) -> tuple[Variable, ...]:
        """All variables in the model (stocks, flows, auxs, and modules).

        Returns:
            Tuple of all variable objects (Stock, Flow, Aux, or Module)
        """
        with self._lock:
            self._check_alive()
            names = model_get_var_names(self._ptr)

        result: list[Variable] = []
        for name in names:
            var = self.get_variable(name)
            if var is not None:
                result.append(var)
        return tuple(result)

    @property
    def time_spec(self) -> TimeSpec:
        """Time bounds and step size.

        Returns:
            TimeSpec with simulation time configuration
        """
        with self._lock:
            self._check_alive()
            raw = model_get_sim_specs_json(self._ptr)

        sim_specs = json.loads(raw.decode("utf-8"))

        return TimeSpec(
            start=sim_specs.get("startTime", 0.0),
            stop=sim_specs.get("endTime", 10.0),
            dt=parse_dt(sim_specs.get("dt", "1")),
            units=sim_specs.get("timeUnits") or None,
        )

    def _get_loops_and_partitions(self) -> tuple[list[Loop], list[Partition]]:
        """Read the exhaustive/pinned loop list AND its cycle partitions from a
        single FFI call, so a loop's ``partition`` index and the
        ``Partition`` it names come from the same result (the indices are
        result-scoped -- see :attr:`Loop.partition`).
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            loops_ptr = lib.simlin_analyze_get_loops(self._ptr, err_ptr)
            check_out_error(err_ptr, "Get loops")

        if loops_ptr == ffi.NULL:
            return [], []

        try:
            loops: list[Loop] = []
            for i in range(loops_ptr.count):
                c_loop = loops_ptr.loops[i]

                variables = []
                for j in range(c_loop.var_count):
                    var_name = c_to_string(c_loop.variables[j])
                    if var_name:
                        variables.append(var_name)

                loop = Loop(
                    id=c_to_string(c_loop.id) or f"loop_{i}",
                    variables=tuple(variables),
                    polarity=LoopPolarity(c_loop.polarity),
                    polarity_confidence=float(c_loop.polarity_confidence),
                    name=c_to_string(c_loop.name),
                    # -1 = no parent-level partition (a pure module-internal
                    # loop); otherwise the result-scoped index into the
                    # partitions list below.
                    partition=None if c_loop.partition < 0 else int(c_loop.partition),
                )
                loops.append(loop)

            partitions: list[Partition] = []
            for i in range(loops_ptr.partition_count):
                c_part = loops_ptr.partitions[i]
                stocks = []
                for j in range(c_part.stock_count):
                    stock = c_to_string(c_part.stocks[j])
                    if stock:
                        stocks.append(stock)
                partitions.append(
                    Partition(stocks=tuple(stocks), loop_count=int(c_part.loop_count))
                )

            return loops, partitions

        finally:
            lib.simlin_free_loops(loops_ptr)

    def get_loops(self) -> list[Loop]:
        """Get all feedback loops in the model.

        Each loop carries a result-scoped :attr:`Loop.partition` index into
        :attr:`loop_partitions`; the partitions' stock SETS agree with the
        discovery surface (:attr:`Analysis.partitions`) for the same model.

        Returns:
            List of Loop objects
        """
        loops, _partitions = self._get_loops_and_partitions()
        return loops

    @property
    def loops(self) -> tuple[Loop, ...]:
        """Structural feedback loops (no behavior data).

        Returns an immutable tuple of Loop objects.
        For loops with behavior time series, use model.base_case.loops
        or run.loops from a specific simulation run.

        Returns:
            Tuple of Loop objects (structural only, no behavior data)
        """
        return tuple(self.get_loops())

    @property
    def loop_partitions(self) -> tuple[Partition, ...]:
        """The cycle partitions referenced by :attr:`loops`.

        Each :attr:`Loop.partition` index from :attr:`loops` indexes this
        tuple. A partition is a group of stocks connected by feedback (a
        strongly-connected component of the stock-to-stock graph); loop scores
        are only comparable WITHIN a partition, so group loops by partition to
        present each feedback subsystem separately. Indices are dense and
        result-scoped -- key on :attr:`Partition.stocks` for a durable
        identity. Both the exhaustive (``Model.loops``) and discovery
        (:attr:`Analysis.partitions`) surfaces partition stocks at ELEMENT
        granularity (``population[nyc]``; plain names for scalar models), so
        the stock set is a usable cross-surface key for scalar and arrayed
        models alike.

        Returns:
            Tuple of Partition objects (exhaustive/structural surface).
        """
        _loops, partitions = self._get_loops_and_partitions()
        return tuple(partitions)

    def analyze(self, timeout: float | None = None) -> Analysis:
        """Run post-simulation loop *discovery* on this model.

        Discovery is the "Loops That Matter" analysis over the recorded link
        scores: it finds the feedback loops that drive behavior, even on large
        models where the exhaustive structural enumeration behind
        ``Model.loops`` / ``Run.loops`` returns nothing (because such models
        auto-flip to discovery mode).

        This is an EXPLICIT, opt-in call: ``Model.run()`` never triggers
        discovery, because discovery can be slow or even infeasible on very
        large models. Pass a ``timeout`` to bound the wall-clock time spent
        finding candidate loops; when it elapses before discovery finishes, the
        returned :class:`Analysis` has ``truncated=True`` and its ``loops`` /
        ``dominant_periods`` reflect only the work done so far.

        .. note::
            The ``timeout`` bounds only the search for candidate loops. The
            model must first be compiled with LTM instrumentation and
            simulated, and that time is NOT counted against the timeout -- on
            large models it can dominate the total wall-clock time of this
            call. Scoring and ranking the candidates the search proposed also
            run after the timeout, so a call can outlast it.

        The analysis runs against the model's base configuration (no overrides
        or time-range changes); it compiles and simulates internally in LTM
        discovery mode.

        How complete is the answer? Four fields on the result say so, and
        they matter most on the large models discovery exists for. Check
        them in this order -- the completeness fields are meaningless if
        analysis never ran at all:

        * ``analysis_error`` is non-``None`` when the model could not be
          compiled/analyzed for LTM AT ALL (a malformed equation, an
          unresolved reference, or a hard compile failure). When set,
          ``loops``/``dominant_periods``/``partitions`` are
          empty, ``enumeration_complete`` is False, and ``universe_loops`` is
          ``None`` -- the SAME shape a genuinely sampled analysis with zero
          discovered loops would report, which is exactly why this is the
          field to check first: "never ran" (``analysis_error`` set) and
          "sampled, found nothing" (``analysis_error`` is ``None``,
          ``enumeration_complete`` False) are different claims that look
          identical everywhere else.
        * ``enumeration_complete`` is True when the engine ENUMERATED every
          loop that could ever score and picked from that whole set. The
          report is exact when it is True AND ``agg_recovery_truncated`` is
          False (cross-aggregate reducer loops are recovered under their own
          budget). False means the budgets or the ``timeout`` cut the
          enumeration short and a shortest-path fallback SAMPLED the model's
          loops instead -- a loop missing from a sampled analysis is not
          evidence the model lacks it.
        * ``universe_loops`` is how many loops that enumerated universe held,
          or ``None`` on a sampled analysis (which has no universe to report;
          ``None`` and ``0`` are different claims).
        * ``retained_loops`` is how many loops passed the importance filter
          before the report cap truncated ``loops``. When it exceeds
          ``len(loops)``, ``loops`` is a coverage-aware SUBSET of the retained
          set -- every step's dominant loop in each competing partition is
          guaranteed a slot (while those dominant loops fit the cap) and the
          rest is filled by mean importance -- so
          it is presented in importance order but is not a strict
          most-important-first prefix: an omitted loop can outrank a reported
          one that anchors a step.

        Args:
            timeout: Maximum seconds to spend in discovery, or ``None`` for no
                limit. Must be non-negative.

        Returns:
            An :class:`Analysis` with the discovered loops (each carrying its
            importance ``behavior_time_series``), the dominant periods, a
            ``truncated`` flag, and the completeness fields above.
            ``truncated`` is True when candidate generation stopped before
            covering every saved step -- because the ``timeout`` elapsed OR
            because the shortest-path fallback hit its candidate cap (a
            byte budget over materialized score series, which a long run
            can reach with ``timeout=None``); in the second case a longer
            timeout cannot change the result.

        Example:
            >>> analysis = model.analyze(timeout=5.0)
            >>> if analysis.truncated:
            ...     print("discovery hit the timeout; results are partial")
            >>> if not analysis.enumeration_complete:
            ...     print("loops below are a sample, not every loop")
            >>> for loop in analysis.loops:
            ...     print(loop.id, loop.average_importance())
        """
        from .run import DominantPeriod

        if timeout is not None and timeout < 0:
            raise ValueError(f"timeout must be non-negative, got {timeout}")

        # The FFI takes a millisecond budget where 0 means unlimited; map a
        # None/absent timeout to 0 and round a fractional-millisecond positive
        # timeout up to at least 1ms so a tiny positive value never silently
        # becomes "unlimited".
        budget_ms = 0 if timeout is None else max(1, round(timeout * 1000.0))

        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            result_ptr = lib.simlin_analyze_discover_loops(self._ptr, budget_ms, err_ptr)
            check_out_error(err_ptr, "Discover loops")

        if result_ptr == ffi.NULL:
            # No result to describe: nothing ran, so nothing is claimed about
            # completeness either (`enumeration_complete` False,
            # `universe_loops` None -- the "no universe reported" value).
            return Analysis(loops=(), dominant_periods=(), truncated=False, partitions=())

        try:
            loops: list[Loop] = []
            for i in range(result_ptr.loop_count):
                c_loop = result_ptr.loops[i]

                variables = []
                for j in range(c_loop.var_count):
                    var_name = c_to_string(c_loop.variables[j])
                    if var_name:
                        variables.append(var_name)

                behavior_ts = None
                if c_loop.importance_len > 0 and c_loop.importance != ffi.NULL:
                    behavior_ts = np.frombuffer(
                        ffi.buffer(c_loop.importance, c_loop.importance_len * 8),
                        dtype=np.float64,
                    ).copy()

                loops.append(
                    Loop(
                        id=c_to_string(c_loop.id) or f"loop_{i}",
                        variables=tuple(variables),
                        polarity=LoopPolarity(c_loop.polarity),
                        polarity_confidence=float(c_loop.polarity_confidence),
                        behavior_time_series=behavior_ts,
                        name=c_to_string(c_loop.name),
                        partition=None if c_loop.partition < 0 else int(c_loop.partition),
                    )
                )

            periods: list[DominantPeriod] = []
            for i in range(result_ptr.period_count):
                c_period = result_ptr.periods[i]
                dominant_loops = []
                for j in range(c_period.dominant_loop_count):
                    loop_id = c_to_string(c_period.dominant_loops[j])
                    if loop_id:
                        dominant_loops.append(loop_id)
                periods.append(
                    DominantPeriod(
                        dominant_loops=tuple(dominant_loops),
                        start_time=float(c_period.start),
                        end_time=float(c_period.end),
                        partition=None if c_period.partition < 0 else int(c_period.partition),
                    )
                )

            partitions: list[Partition] = []
            for i in range(result_ptr.partition_count):
                c_partition = result_ptr.partitions[i]
                stocks = []
                for j in range(c_partition.stock_count):
                    stock = c_to_string(c_partition.stocks[j])
                    if stock:
                        stocks.append(stock)
                partitions.append(
                    Partition(
                        stocks=tuple(stocks),
                        loop_count=int(c_partition.loop_count),
                    )
                )

            # `universe_loops` rides the FFI as an int64 with -1 meaning
            # "the fallback sampled, so there is no universe" -- decoded back
            # to None here so a caller never mistakes the sentinel for a count.
            universe_loops = int(result_ptr.universe_loops)
            return Analysis(
                loops=tuple(loops),
                dominant_periods=tuple(periods),
                truncated=bool(result_ptr.truncated),
                agg_recovery_truncated=bool(result_ptr.agg_recovery_truncated),
                partitions=tuple(partitions),
                enumeration_complete=bool(result_ptr.enumeration_complete),
                retained_loops=int(result_ptr.retained_loops),
                universe_loops=None if universe_loops < 0 else universe_loops,
                analysis_error=c_to_string(result_ptr.analysis_error),
            )
        finally:
            lib.simlin_free_discovery_result(result_ptr)

    def simulate(
        self,
        overrides: dict[str, float] | None = None,
        enable_ltm: bool = False,
    ) -> Sim:
        """Create low-level simulation for step-by-step execution.

        Use this for gaming applications where you need to inspect state
        and modify variables during simulation. For batch analysis, use
        model.run() instead.

        Args:
            overrides: Variable value overrides
            enable_ltm: Enable Loops That Matter tracking

        Returns:
            Sim context manager for step-by-step execution

        Example:
            >>> with model.simulate() as sim:
            ...     sim.run_to_end()
            ...     run = sim.get_run()
        """
        from .sim import Sim

        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            sim_ptr = lib.simlin_sim_new(self._ptr, enable_ltm, err_ptr)
            check_out_error(err_ptr, "Create simulation")

        sim = Sim(sim_ptr, self, overrides or {})
        if overrides:
            for name, value in overrides.items():
                sim.set_value(name, value)
        return sim

    def run(
        self,
        overrides: dict[str, float] | None = None,
        analyze_loops: bool = True,
    ) -> Run:
        """Run simulation with optional variable overrides.

        To run with different time bounds or a different time step, change the
        project's simulation specs first via ``model.project.set_sim_specs()``.

        When ``analyze_loops`` is True but the LTM-instrumented compile fails
        (very large models can exceed engine limits), the run degrades
        gracefully: a ``RuntimeWarning`` explains why, and the simulation
        reruns without loop analysis so results are still produced.

        Only variables the engine lays out as overridable constants can be
        overridden; a computed auxiliary, a flow, or a stock raises
        ``SimlinRuntimeError`` ("not found in offsets map"). An arrayed
        constant is addressed per element (``"decay_rate[north]"``) -- its bare
        name is not a slot and is rejected. :meth:`Sim.get_var_names` lists
        every addressable name.

        Args:
            overrides: Values for overridable constants, keyed by the name as
                it appears in :meth:`Sim.get_var_names`
            analyze_loops: Whether to compute loop dominance analysis (LTM)

        Returns:
            Run object with results and analysis

        Example:
            >>> run = model.run(overrides={"birth_rate": 0.03})
            >>> run.results["population"].plot()
        """
        from .run import Run

        sim: Sim
        if analyze_loops:
            # The engine defers compilation errors from sim creation to run time
            # (sim_new stores them and run_to_end reports them), so BOTH calls
            # must be inside the fallback's try block.
            try:
                sim = self.simulate(overrides=overrides or {}, enable_ltm=True)
                sim.run_to_end()
            except SimlinRuntimeError as ltm_err:
                # LTM instrumentation can push very large models over engine
                # limits (e.g. the bytecode VM's 65,536-result-slot ceiling).
                # Retry without LTM so the user still gets correct results; if
                # the model is broken independent of LTM, this second attempt
                # raises and that error propagates.
                sim = self.simulate(overrides=overrides or {}, enable_ltm=False)
                sim.run_to_end()
                warnings.warn(
                    f"loop analysis (LTM) could not be enabled for this run, so it "
                    f"was skipped: run.loops will carry the model's structural loops "
                    f"with structural polarity and no behavior series (no runtime "
                    f"reclassification or relative scores). Pass analyze_loops=False "
                    f"to silence this warning. Underlying error: {ltm_err}",
                    RuntimeWarning,
                    stacklevel=2,
                )
        else:
            sim = self.simulate(overrides=overrides or {}, enable_ltm=False)
            sim.run_to_end()

        run = Run(sim, overrides or {})

        # The discovery auto-flip warning below keys off whether the model has
        # any enumerable structural loops; that is a separate question from the
        # runtime loop surface `Run.loops` exposes, so query it directly here.
        loops_structural = self.loops

        # Surface the discovery auto-flip: on models too large for exhaustive
        # loop enumeration, LTM resolves to post-simulation discovery,
        # where run.loops contains only explicitly pinned loops.
        # Without this warning an empty loop list is indistinguishable from
        # "this model has no feedback loops".
        if analyze_loops and not loops_structural and run.ltm_mode == "discovery":
            warnings.warn(
                "this model is too large for exhaustive feedback-loop enumeration, "
                "so LTM resolved to discovery mode and run.loops is empty. Use "
                "Model.analyze(timeout=...) for post-simulation loop discovery, or pin "
                "the loops you care about with set_loop_name() in model.edit() so "
                "they are always scored.",
                RuntimeWarning,
                stacklevel=2,
            )

        return run

    @property
    def base_case(self) -> Run:
        """Simulation results with default parameters.

        Computed on first access and cached.

        Returns:
            Run object with baseline simulation results

        Example:
            >>> model.base_case.results["population"].plot()
        """
        with self._lock:
            if self._cached_base_case is not None:
                return self._cached_base_case

        # A run computed against revision N is only a valid cache entry if
        # the project is still at N when the run finishes; a change landing
        # mid-run (an edit, a reload from disk) invalidates the cache before
        # we would fill it, so fill it only when nothing moved.
        project = self._project
        revision_before = project.revision if project is not None else 0
        result = self.run()
        revision_after = project.revision if project is not None else 0

        with self._lock:
            if self._cached_base_case is None and revision_after == revision_before:
                self._cached_base_case = result
            return self._cached_base_case if self._cached_base_case is not None else result

    def check(self) -> tuple[ModelIssue, ...]:
        """Check model for common issues.

        Returns tuple of warnings/errors about model structure, equations, etc.

        Returns:
            Tuple of ModelIssue objects, or empty tuple if no issues

        Example:
            >>> issues = model.check()
            >>> for issue in issues:
            ...     print(f"{issue.severity}: {issue.message}")
        """
        if self._project is None:
            return ()

        error_details = self._project.get_errors()
        issues = []

        for detail in error_details:
            severity = "warning" if detail.severity == ErrorSeverity.WARNING else "error"

            issue = ModelIssue(
                severity=severity,
                message=detail.message,
                variable=detail.variable_name,
                suggestion=None,
            )
            issues.append(issue)

        return tuple(issues)

    def check_units(self) -> tuple[UnitIssue, ...]:
        """Check dimensional consistency of equations.

        Lists every problem with units: a mismatch in an equation or between
        variables, and units that do not parse or are declared twice. The
        message says what is wrong; ``expected_units`` and ``actual_units``
        are None, since the engine reports the two only within the message.

        Returns:
            Tuple of UnitIssue objects, or empty tuple if no unit issues

        Example:
            >>> for issue in model.check_units():
            ...     print(f"{issue.variable}: {issue.message}")
        """
        if self._project is None:
            return ()

        error_details = self._project.get_errors()
        unit_issues = []

        for detail in error_details:
            if detail.kind == ErrorKind.UNITS:
                issue = UnitIssue(
                    variable=detail.variable_name or "",
                    message=detail.message,
                    expected_units=None,
                    actual_units=None,
                )
                unit_issues.append(issue)

        return tuple(unit_issues)

    def explain(self, variable: str) -> str:
        """Get human-readable explanation of a variable.

        Args:
            variable: Variable name

        Returns:
            Textual description of what defines/drives this variable

        Example:
            >>> print(model.explain("population"))
            "population is a stock increased by births and decreased by deaths"

        Raises:
            SimlinRuntimeError: If variable doesn't exist
        """
        var = self.get_variable(variable)
        if var is None:
            raise SimlinRuntimeError(f"Variable '{variable}' not found in model")

        if isinstance(var, Stock):
            inflows_str = ", ".join(var.inflows) if var.inflows else "no inflows"
            outflows_str = ", ".join(var.outflows) if var.outflows else "no outflows"
            return (
                f"{var.name} is a stock with initial value {var.initial_equation}, "
                f"increased by {inflows_str}, decreased by {outflows_str}"
            )

        if isinstance(var, Flow):
            return f"{var.name} is a flow computed as {var.equation}"

        if isinstance(var, Aux):
            active_initial = var.compat.active_initial if var.compat else None
            if active_initial:
                return (
                    f"{var.name} is an auxiliary variable computed as {var.equation} "
                    f"with initial value {active_initial}"
                )
            return f"{var.name} is an auxiliary variable computed as {var.equation}"

        if isinstance(var, Module):
            return f"{var.name} is an instance of the '{var.model_name}' model"

        raise AssertionError(f"unexpected variable type: {type(var)}")

    def edit(self, *, dry_run: bool = False, allow_errors: bool = False) -> _ModelEditContext:
        """Return a context manager for batching model edits.

        The batched operations are validated and applied atomically when the
        ``with`` block exits. A patch is rejected -- raising
        ``SimlinRuntimeError`` and leaving the model unchanged -- if it would
        introduce any error-severity problem (an invalid or unparseable
        equation, a reference to an undefined variable, a circular
        dependency, a model that no longer compiles) or a unit warning in a
        model that previously had none. A model already carrying unit
        warnings accepts edits that add more, so fixing units incrementally
        is possible. Because rejection raises, a ``with`` block that
        completes means the edit was accepted and the model is valid; there
        is no need to call ``check()`` afterwards.

        Args:
            dry_run: Validate the batched operations without applying them.
            allow_errors: Apply the patch even if validation reports errors.
        """
        self._require_project()
        return _ModelEditContext(self, dry_run=dry_run, allow_errors=allow_errors)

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
        with self._lock:
            finalizer = getattr(self, "_finalizer", None)
            if finalizer and getattr(finalizer, "alive", False):
                finalizer()
            self._ptr = ffi.NULL

    def __repr__(self) -> str:
        """Return a string representation of the Model."""
        try:
            var_count = len(self.get_var_names())
            name = f" '{self._name}'" if self._name else ""
            return f"<Model{name} with {var_count} variable(s)>"
        except Exception:
            return "<Model (invalid)>"
