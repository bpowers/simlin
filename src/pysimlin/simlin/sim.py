"""Simulation class for running system dynamics simulations.

Thread-safety: Each ``Sim`` owns a ``threading.Lock`` that protects
its ``_ptr`` and ``_ran`` flag.  The underlying Rust layer also uses a
per-object Mutex for the simulation state, so the Python lock only
guards Python-level invariants.
"""

from __future__ import annotations

import threading
from dataclasses import replace
from typing import TYPE_CHECKING, Any, Self

import numpy as np

from ._ffi import (
    _register_finalizer,
    c_to_string,
    check_out_error,
    ffi,
    free_c_string,
    lib,
    string_to_c,
)
from .analysis import Link, LinkPolarity, Loop, LoopPolarity, LtmMode
from .errors import SimlinRuntimeError

if TYPE_CHECKING:
    from types import TracebackType

    from numpy.typing import NDArray

    from .model import Model
    from .run import DominantPeriod, Run, RunLoops


class Sim:
    """Represents a simulation instance.

    A Sim object manages the execution of a system dynamics simulation,
    including running the simulation, accessing results, and performing
    interventions during the run.

    Thread-safety: individual instances are safe to use from multiple
    threads.  All public methods acquire an internal lock before
    touching ``_ptr``.
    """

    def __init__(self, ptr: Any, model: Model, overrides: dict[str, float] | None = None) -> None:
        """Initialize a Sim from a C pointer and Model reference."""
        if ptr == ffi.NULL:
            raise ValueError("Cannot create Sim from NULL pointer")
        # RLock, not Lock: get_run() holds the lock across the whole Run
        # snapshot so a concurrent run_to/reset/close cannot tear it, and the
        # materialization re-enters the individually-locked accessors
        # (get_series etc.) on the same thread.
        self._lock = threading.RLock()
        self._ptr = ptr
        self._model = model
        # Copy: the caller owns the dict it passed to Model.simulate(), and
        # mutating it afterwards must not rewrite what this Sim (and any Run
        # snapshot taken from it) reports as its overrides.
        self._overrides: dict[str, float] = dict(overrides) if overrides else {}
        self._ran = False
        _register_finalizer(self, lib.simlin_sim_unref, ptr)

    def _check_alive(self) -> None:
        """Raise if the underlying C object has been freed.

        Must be called while ``_lock`` is held.
        """
        if self._ptr == ffi.NULL:
            raise SimlinRuntimeError("Sim has been closed")

    @property
    def time(self) -> float:
        """Current simulation time.

        Returns:
            Current time value

        Raises:
            SimlinRuntimeError: If unable to get current time
        """
        try:
            return self.get_value("time")
        except SimlinRuntimeError:
            return 0.0

    def run_to(self, time: float) -> None:
        """Run the simulation through the specified time.

        Every step at or before ``time`` is evaluated, and the simulation
        rests at the step after it. A value set next (``set_value``) holds
        from that following step on: the step at ``time`` has already been
        computed with the old value. To have a value hold from ``time``
        itself, run to the step before it (``run_to(time - dt)``) and set
        it then. Once it has run through its stop time the simulation rests
        one step past it, so ``time`` never goes back from one call to the
        next, and a further ``run_to`` takes no step. After ``run_to_end()``
        the simulation holds only its results: ``run_to`` raises until
        ``reset()``.

        Args:
            time: The simulation time to run through

        Raises:
            SimlinRuntimeError: If the simulation fails
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_sim_run_to(self._ptr, time, err_ptr)
            check_out_error(err_ptr, f"Run simulation to time {time}")
            self._ran = True

    def run_to_end(self) -> None:
        """Run the simulation to completion.

        Runs the simulation from its current state to the final time
        specified in the model's simulation specifications.

        Raises:
            SimlinRuntimeError: If the simulation fails
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_sim_run_to_end(self._ptr, err_ptr)
            check_out_error(err_ptr, "Run simulation to end")
            self._ran = True

    def reset(self) -> None:
        """Reset the simulation to its initial state.

        This allows re-running the simulation with different parameters
        or interventions.

        Raises:
            SimlinRuntimeError: If the reset fails
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_sim_reset(self._ptr, err_ptr)
            check_out_error(err_ptr, "Reset simulation")
            self._ran = False

    def get_var_names(self) -> list[str]:
        """Return the simulation's flattened variable names."""
        with self._lock:
            self._check_alive()
            count_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_sim_get_var_count(self._ptr, count_ptr, err_ptr)
            check_out_error(err_ptr, "Get sim variable count")

            count = int(count_ptr[0])
            if count == 0:
                return []

            name_ptrs = ffi.new("char *[]", count)
            written_ptr = ffi.new("uintptr_t *")
            err_ptr2 = ffi.new("SimlinError **")
            lib.simlin_sim_get_var_names(self._ptr, name_ptrs, count, written_ptr, err_ptr2)
            check_out_error(err_ptr2, "Get sim variable names")

            names: list[str] = []
            for i in range(written_ptr[0]):
                if name_ptrs[i] != ffi.NULL:
                    name = ffi.string(name_ptrs[i]).decode("utf-8")
                    free_c_string(name_ptrs[i])
                    names.append(name)
            return names

    def get_step_count(self) -> int:
        """Get the number of time steps in the simulation results.

        Returns:
            The number of time steps

        Raises:
            SimlinRuntimeError: If the operation fails
        """
        with self._lock:
            self._check_alive()
            count_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_sim_get_stepcount(self._ptr, count_ptr, err_ptr)
            check_out_error(err_ptr, "Get step count")
            return int(count_ptr[0])

    def get_value(self, name: str) -> float:
        """Get the current value of a variable.

        Args:
            name: The variable name

        Returns:
            The current value

        Raises:
            SimlinRuntimeError: If the variable doesn't exist
        """
        with self._lock:
            self._check_alive()
            c_name = string_to_c(name)
            value_ptr = ffi.new("double *")
            err_ptr = ffi.new("SimlinError **")

            lib.simlin_sim_get_value(self._ptr, c_name, value_ptr, err_ptr)
            check_out_error(err_ptr, f"Get value for '{name}'")

            return float(value_ptr[0])

    def set_value(self, name: str, value: float) -> None:
        """Set the value of a variable.

        The behavior depends on the simulation state:
        - Before first run_to: Sets initial value
        - During simulation: Sets value for the next step to be evaluated,
          the one after the time last run to (see ``run_to``)
        - After run_to_end: Raises error

        Args:
            name: The variable name
            value: The new value

        Raises:
            SimlinRuntimeError: If the variable doesn't exist or can't be set
        """
        with self._lock:
            self._check_alive()
            c_name = string_to_c(name)
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_sim_set_value(self._ptr, c_name, value, err_ptr)
            check_out_error(err_ptr, f"Set value for '{name}'")

    def get_series(self, name: str) -> NDArray[np.float64]:
        """Get the time series for a variable.

        Args:
            name: The variable name

        Returns:
            NumPy array of values over time

        Raises:
            SimlinRuntimeError: If the variable doesn't exist
        """
        with self._lock:
            self._check_alive()
            step_count = self._get_step_count_unlocked()
            if step_count <= 0:
                return np.array([], dtype=np.float64)

            c_name = string_to_c(name)
            results = np.zeros(step_count, dtype=np.float64)
            out_written_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")

            lib.simlin_sim_get_series(
                self._ptr,
                c_name,
                ffi.cast("double *", ffi.from_buffer(results)),
                step_count,
                out_written_ptr,
                err_ptr,
            )
            check_out_error(err_ptr, f"Get series for '{name}'")

            return results

    def _get_step_count_unlocked(self) -> int:
        """Get step count without acquiring the lock.  Caller must hold ``_lock``."""
        count_ptr = ffi.new("uintptr_t *")
        err_ptr = ffi.new("SimlinError **")
        lib.simlin_sim_get_stepcount(self._ptr, count_ptr, err_ptr)
        check_out_error(err_ptr, "Get step count")
        return int(count_ptr[0])

    def get_links(self, include_internal: bool = False) -> list[Link]:
        """Get all causal links from the simulation.

        Each has its score at every step that was saved so far; before the
        simulation has run, its polarity alone. A link that goes through a
        ``SMTH1``, a macro or a sum inside an equation is one link, from the
        variable that goes in to the one whose equation it is, and a module's
        variables are named with it (``hares·births``).

        Args:
            include_internal: Has no effect. What a function is made of inside is
                nobody's variable.

        Returns:
            List of Link objects with optional score data
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            links_ptr = lib.simlin_analyze_get_links(self._ptr, include_internal, err_ptr)
            check_out_error(err_ptr, "Get links")

        if links_ptr == ffi.NULL:
            return []

        try:
            if links_ptr.count == 0:
                return []

            links = []
            for i in range(links_ptr.count):
                c_link = links_ptr.links[i]

                # Convert score array if present
                score = None
                if c_link.score_len > 0 and c_link.score != ffi.NULL:
                    score = np.zeros(c_link.score_len, dtype=np.float64)
                    for j in range(c_link.score_len):
                        score[j] = c_link.score[j]

                # Convert the relative-score array if present (GH #652). It is
                # populated exactly when the raw score is, and has the same
                # length; it is the comparable [-1, 1] series for ranking.
                relative_score = None
                if c_link.relative_score_len > 0 and c_link.relative_score != ffi.NULL:
                    relative_score = np.zeros(c_link.relative_score_len, dtype=np.float64)
                    for j in range(c_link.relative_score_len):
                        relative_score[j] = c_link.relative_score[j]

                link = Link(
                    from_var=c_to_string(getattr(c_link, "from")) or "",
                    to_var=c_to_string(c_link.to) or "",
                    polarity=LinkPolarity(c_link.polarity),
                    score=score,
                    relative_score=relative_score,
                    scored_input_count=int(c_link.scored_input_count),
                )
                links.append(link)

            return links

        finally:
            lib.simlin_free_links(links_ptr)

    def get_loops_runtime(self) -> list[Loop]:
        """The feedback loops of what was run so far, the most important first.

        Each has the polarity it showed, which for a loop of both signs is
        ``MOSTLY_REINFORCING`` or ``MOSTLY_BALANCING`` where at least 0.99 of what
        it did was of one, and ``UNDETERMINED`` otherwise. A loop that never acted
        has the polarity its equations give it. The numbers in the ids are those of
        :attr:`Model.loops` (see :attr:`Loop.id`).

        :attr:`Run.loops` has the same loops, with the share of each at every step.

        Raises:
            SimlinRuntimeError: If the simulation has no results (never run).
        """
        return self._read_loops()[0]

    def _run_loops(self) -> RunLoops:
        """The loops with the share of each, and when each led."""
        from .run import RunLoops

        # One analysis answers every call below, so nothing may move the
        # simulation between them.
        with self._lock:
            loops, periods, complete = self._read_loops()
            scored: list[Loop] = []
            for loop in loops:
                try:
                    shares = self.get_relative_loop_score(loop.id)
                except SimlinRuntimeError:
                    # The loops of a model with a conveyor or a queue have none.
                    scored.append(loop)
                    continue
                scored.append(replace(loop, behavior_time_series=shares))
        return RunLoops(tuple(scored), tuple(periods), complete)

    def _read_loops(self) -> tuple[list[Loop], list[DominantPeriod], bool]:
        """The loops of the run so far, when each led, and whether they are all."""
        from .run import DominantPeriod

        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            loops_ptr = lib.simlin_analyze_get_loops_runtime(self._ptr, err_ptr)
            check_out_error(err_ptr, "Get runtime loops")

        try:
            loops = []
            for i in range(loops_ptr.count):
                c_loop = loops_ptr.loops[i]
                names = (c_to_string(c_loop.variables[j]) for j in range(c_loop.var_count))
                loops.append(
                    Loop(
                        id=c_to_string(c_loop.id) or f"loop_{i}",
                        variables=tuple(name for name in names if name),
                        polarity=LoopPolarity(c_loop.polarity),
                        polarity_confidence=float(c_loop.polarity_confidence),
                        name=c_to_string(c_loop.name),
                        partition=None if c_loop.partition < 0 else int(c_loop.partition),
                    )
                )
            periods = []
            for i in range(loops_ptr.period_count):
                c_period = loops_ptr.periods[i]
                ids = (
                    c_to_string(c_period.dominant_loops[j])
                    for j in range(c_period.dominant_loop_count)
                )
                periods.append(
                    DominantPeriod(
                        dominant_loops=tuple(id for id in ids if id),
                        start_time=float(c_period.start),
                        end_time=float(c_period.end),
                        partition=None if c_period.partition < 0 else int(c_period.partition),
                    )
                )
            return loops, periods, bool(loops_ptr.complete)
        finally:
            lib.simlin_free_loops(loops_ptr)

    def get_ltm_mode(self) -> LtmMode:
        """Whether this simulation was asked for its loops, and they have scores.

        Returns:
            :class:`~simlin.analysis.LtmMode`: ``EXHAUSTIVE``, or ``DISABLED`` for
            one created with ``enable_ltm=False`` and for a model with a conveyor
            or a queue. The loops of any simulation can be asked for.

        Raises:
            SimlinRuntimeError: If the underlying query fails.
        """
        with self._lock:
            self._check_alive()
            err_ptr = ffi.new("SimlinError **")
            mode = lib.simlin_sim_get_ltm_mode(self._ptr, err_ptr)
            check_out_error(err_ptr, "Get LTM mode")
            return LtmMode(int(mode))

    def get_relative_loop_score(
        self,
        loop_id: str,
        element: str | int | tuple[str | int, ...] | None = None,
    ) -> NDArray[np.float64]:
        """Get the relative loop score time series for a specific loop.

        It is the loop's share of what all the loops of its cycle partition did at
        each step, from -1 to 1, negative where it balances: the sizes of the shares
        of a partition add up to 1 at every step at which it acts. A loop alone in
        its partition has a share of 1 whatever it does, and :meth:`get_loop_score`
        says more of it.

        Args:
            loop_id: The identifier of the loop (e.g. ``"r1"``).
            element: For arrayed (Apply-to-All) loops, the specific
                element slot to read.  Pass a string for named-dim
                element names (``"Boston"``), an integer for indexed
                dims (1-based, ``2``), or a tuple for multi-dim
                loops (``("Boston", 2)``).  When ``None`` (default):
                scalar loops return their single series; arrayed
                loops return what the loops of all elements are
                together, or where the elements do not feed each other
                the mean of what each is.

        Returns:
            NumPy array of relative loop scores over time.

        Raises:
            SimlinRuntimeError: If the simulation has not run, there is no
                such loop, or it has no such element.
        """
        with self._lock:
            self._check_alive()
            step_count = self._get_step_count_unlocked()
            if step_count <= 0:
                return np.array([], dtype=np.float64)

            qualified_id = self._format_subscripted_loop_id(loop_id, element)
            c_loop_id = string_to_c(qualified_id)
            results = np.zeros(step_count, dtype=np.float64)
            out_written_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")

            lib.simlin_analyze_get_relative_loop_score(
                self._ptr,
                c_loop_id,
                ffi.cast("double *", ffi.from_buffer(results)),
                step_count,
                out_written_ptr,
                err_ptr,
            )
            check_out_error(err_ptr, f"Get relative loop score for '{qualified_id}'")

            return results

    def get_loop_score(
        self,
        loop_id: str,
        element: str | int | tuple[str | int, ...] | None = None,
    ) -> NDArray[np.float64]:
        """Get the RAW loop score time series for a specific loop (GH #998).

        It is the product of the scores of its links, before it is made a share of
        its cycle partition: what says something of a loop that is alone in its
        partition, whose share is 1 whatever it does.

        Args:
            loop_id: The identifier of the loop (e.g. ``"r1"``).
            element: For arrayed (Apply-to-All) loops, the specific element
                slot to read (same forms as
                :meth:`get_relative_loop_score`).

        Returns:
            NumPy array of raw loop scores over time.

        Raises:
            SimlinRuntimeError: As :meth:`get_relative_loop_score`.
        """
        with self._lock:
            self._check_alive()
            step_count = self._get_step_count_unlocked()
            if step_count <= 0:
                return np.array([], dtype=np.float64)

            qualified_id = self._format_subscripted_loop_id(loop_id, element)
            c_loop_id = string_to_c(qualified_id)
            results = np.zeros(step_count, dtype=np.float64)
            out_written_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")

            lib.simlin_analyze_get_loop_score(
                self._ptr,
                c_loop_id,
                ffi.cast("double *", ffi.from_buffer(results)),
                step_count,
                out_written_ptr,
                err_ptr,
            )
            check_out_error(err_ptr, f"Get loop score for '{qualified_id}'")

            return results

    def get_loop_element_count(self, loop_id: str) -> int:
        """Return how many loops an id stands for.

        One, or as many as the elements of an array have alike, each of which can be
        read by its ``element`` (:meth:`get_relative_loop_score`).

        Raises:
            SimlinRuntimeError: If there is no such loop.
        """
        with self._lock:
            self._check_alive()
            c_loop_id = string_to_c(loop_id)
            out_count_ptr = ffi.new("uintptr_t *")
            err_ptr = ffi.new("SimlinError **")
            lib.simlin_analyze_get_loop_element_count(
                self._ptr,
                c_loop_id,
                out_count_ptr,
                err_ptr,
            )
            check_out_error(err_ptr, f"Get element count for loop '{loop_id}'")
            return int(out_count_ptr[0])

    @staticmethod
    def _format_subscripted_loop_id(
        loop_id: str,
        element: str | int | tuple[str | int, ...] | None,
    ) -> str:
        """Format ``loop_id[e1, e2, ...]`` from a Python element argument."""
        if element is None:
            return loop_id
        parts: list[str | int] = list(element) if isinstance(element, tuple) else [element]
        formatted = ", ".join(str(p) for p in parts)
        return f"{loop_id}[{formatted}]"

    def get_run(self) -> Run:
        """Get simulation results as a Run object.

        Can be called mid-run for partial results; calling it on a simulation
        with no results yet raises ``SimlinRuntimeError``.

        The returned Run is a self-contained snapshot taken at call time: it
        stays fully usable after this Sim is closed (e.g. after the
        ``with model.simulate() as sim:`` block exits), and it does not
        reflect any simulation steps executed after the call.

        Returns:
            Run object with results and analysis

        Example:
            >>> with model.simulate(enable_ltm=True) as sim:
            ...     sim.run_to_end()
            ...     run = sim.get_run()
            >>> print(run.dominant_periods)
        """
        from .run import Run

        run = Run(self, self._overrides)
        # Hold the lock across the whole materialization: it issues many
        # individually-locked reads (time series, per-variable series, loops,
        # ltm mode), and a concurrent run_to/reset/close landing between them
        # would tear the snapshot. The lock is an RLock, so the re-entrant
        # accessor calls on this thread are fine.
        with self._lock:
            self._check_alive()
            run._materialize()
        return run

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
        """Return a string representation of the Sim."""
        try:
            step_count = self.get_step_count()
            return f"<Sim with {step_count} time step(s)>"
        except Exception:
            return "<Sim (not run)>"
