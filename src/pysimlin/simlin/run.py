"""Simulation run results and analysis."""

from __future__ import annotations

import contextlib
from dataclasses import dataclass
from typing import TYPE_CHECKING

import numpy as np
import pandas as pd

from .errors import SimlinRuntimeError
from .types import TimeSpec

if TYPE_CHECKING:
    from numpy.typing import NDArray

    from .analysis import Loop
    from .sim import Sim


@dataclass(frozen=True)
class DominantPeriod:
    """Time period where specific loops dominate model behavior.

    The loops that dominate at a step are the fewest of one polarity, strongest
    first, that together make at least half of what all the loops of their cycle
    partition do; a period is a stretch of steps with one such set.

    A loop's importance is its share of its own partition's activity, so loops of
    different partitions are not comparable, and a loop alone in its partition
    reads exactly 1 while active, by construction. A result therefore carries one
    period timeline per partition, and :attr:`partition` says which one this
    period describes.
    """

    dominant_loops: tuple[str, ...]
    """Loop IDs that dominate during this period (e.g., ('R1', 'B2', 'U3'))"""

    start_time: float
    """Period start time"""

    end_time: float
    """Period end time"""

    partition: int | None = None
    """Result-scoped index naming the cycle partition this period describes
    (the same index space as :attr:`Loop.partition` /
    :attr:`Analysis.partitions`)."""

    def duration(self) -> float:
        """Calculate the duration of this period.

        Returns:
            Duration in time units (end_time - start_time)
        """
        return self.end_time - self.start_time

    def contains_loop(self, loop_id: str) -> bool:
        """Check if a specific loop dominates during this period.

        Args:
            loop_id: Loop identifier to check (e.g., 'R1', 'B2', 'U3')

        Returns:
            True if the loop is in dominant_loops, False otherwise
        """
        return loop_id in self.dominant_loops


@dataclass(frozen=True)
class RunLoops:
    """What a simulation says of its loops, all of one analysis."""

    loops: tuple[Loop, ...]
    dominant_periods: tuple[DominantPeriod, ...]
    complete: bool


class Run:
    """Results and analysis from a single simulation run.

    This class bundles together time series data, loop analysis results,
    and metadata from a single simulation execution. It is returned by
    model.run() and model.base_case.

    Run objects provide access to:
    - Time series results for all variables (as pandas DataFrame)
    - Feedback loop analysis including behavioral importance over time
    - Dominant periods showing which loops drive behavior in each time interval
    - Metadata about the simulation configuration (overrides, time spec)

    Use standard pandas/numpy/matplotlib operations to analyze and visualize
    the results rather than custom methods. This makes Run objects composable
    with the broader Python data science ecosystem.

    Example:
        >>> model = simlin.load("model.stmx")
        >>> run = model.base_case
        >>> run.results["population"].plot()
        >>> print(f"Final value: {run.results['population'].iloc[-1]}")
        >>>
        >>> # Analyze loop dominance
        >>> for period in run.dominant_periods:
        ...     print(f"{period.start_time}-{period.end_time}: {period.dominant_loops}")
        >>>
        >>> # Compare scenarios
        >>> import pandas as pd
        >>> policy_run = model.run(overrides={"tax_rate": 0.3})
        >>> comparison = pd.DataFrame(
        ...     {"baseline": run.results["gdp"], "policy": policy_run.results["gdp"]}
        ... )
        >>> comparison.plot()
    """

    def __init__(
        self,
        sim: Sim,
        overrides: dict[str, float],
    ) -> None:
        """Initialize a Run from completed simulation.

        Args:
            sim: Completed Sim instance with results
            overrides: Variable overrides used for this run
        """
        self._sim = sim
        # Copy: callers own the dict they passed to Model.run()/simulate();
        # mutating it later must not rewrite this Run's record of what it
        # was simulated with.
        self._overrides = dict(overrides)
        self._cached_results: pd.DataFrame | None = None
        self._cached_analysis: RunLoops | None = None
        self._cached_time_spec: TimeSpec | None = None
        self._cached_ltm_mode: str | None = None

    def _materialize(self) -> None:
        """Populate every lazy cache so this Run no longer needs its Sim.

        Called by :meth:`Sim.get_run` before handing the Run to the caller:
        the natural usage is ``with model.simulate() as sim: run =
        sim.get_run()`` followed by analysis of ``run`` after the ``with``
        block closes the Sim, so every surface must be snapshotted while the
        Sim is still alive. :meth:`Model.run` deliberately does NOT call
        this -- its Sim is owned by the Run and never closed, and laziness
        there avoids computing loop surfaces the caller may never touch.
        """
        _ = self.results
        _ = self._analysis
        _ = self.time_spec
        _ = self.ltm_mode

    @property
    def results(self) -> pd.DataFrame:
        """Time series results as a pandas DataFrame.

        Index is simulation time. Columns are variable names.
        For arrayed variables, columns are named like "var[element]".

        Use standard pandas methods for analysis and visualization.

        Returns:
            DataFrame with time as index and variables as columns

        Example:
            >>> run.results["population"].plot()
            >>> print(run.results["population"].describe())
            >>> final_pop = run.results["population"].iloc[-1]
        """
        if self._cached_results is None:
            self._cached_results = self._build_results_dataframe()
        return self._cached_results

    def _build_results_dataframe(self) -> pd.DataFrame:
        """Build the results DataFrame from simulation data."""
        variables = self._sim.get_var_names()
        step_count = self._sim.get_step_count()

        if step_count <= 0:
            return pd.DataFrame()

        try:
            time_series = self._sim.get_series("time")
        except SimlinRuntimeError:
            time_series = np.arange(step_count, dtype=np.float64)

        data: dict[str, NDArray[np.float64]] = {}

        for var_name in variables:
            if var_name.lower() == "time":
                continue
            with contextlib.suppress(SimlinRuntimeError):
                data[var_name] = self._sim.get_series(var_name)

        df = pd.DataFrame(data, index=time_series)
        df.index.name = "time"

        return df

    @property
    def loops(self) -> tuple[Loop, ...]:
        """The feedback loops of this run, the most important first.

        Each loop has the polarity it showed in the run, and
        ``behavior_time_series``, its share of what all the loops of its cycle
        partition did at each step. The model's loops that never acted in this run
        come last, with a share of zero throughout; in a run in which no stock
        moves that is all of them.

        The loops that the elements of an array have alike are one loop, by the
        names of its variables without their elements, and its share is what those
        of all elements are together, or where the elements do not feed each other
        the mean of what each is. The loop of one element is read by
        :meth:`Sim.get_relative_loop_score` with an ``element``, and
        :meth:`Model.analyze` lists them one by one.

        A loop's id is the one it has in :attr:`Model.loops`, so it is the same
        loop in every run of a model. Only a model with more loops than can be
        listed (World3) numbers those of each run by how much they matter in it.

        The loops are worked out when they are first asked for, whether or not the
        run was made with ``analyze_loops``.

        Returns:
            Tuple of Loop objects with runtime polarity and behavioral data

        Example:
            >>> most_important = max(run.loops, key=lambda l: l.average_importance() or 0)
            >>> print(f"Most important: {most_important.id}")
        """
        return self._analysis.loops

    @property
    def loops_complete(self) -> bool:
        """Whether every loop that acted in this run was seen.

        ``False`` for a run with too many loops to look at them all, and
        :attr:`loops` then has the strongest that were found by following the
        strongest links at each step.
        """
        return self._analysis.complete

    @property
    def _analysis(self) -> RunLoops:
        if self._cached_analysis is None:
            self._cached_analysis = self._sim._run_loops()
        return self._cached_analysis

    @property
    def dominant_periods(self) -> tuple[DominantPeriod, ...]:
        """Time periods where specific loops dominate, per cycle partition.

        A loop's share is measured within its own cycle partition
        (:attr:`Loop.partition`), so the tuple carries one timeline per partition,
        in the order the partitions first come in :attr:`loops`.

        A partition where elements of an array meet in a total has none: each
        element's loop is then a small part of what limits them all, and no loop
        is said to lead.

        Returns:
            Tuple of DominantPeriod objects

        Example:
            >>> for period in run.dominant_periods:
            ...     print(
            ...         f"t=[{period.start_time}, {period.end_time}] "
            ...         f"p{period.partition}: {period.dominant_loops}"
            ...     )
        """
        return self._analysis.dominant_periods

    @property
    def overrides(self) -> dict[str, float]:
        """Variable overrides used for this run.

        Empty dict if no overrides were specified.

        Returns:
            Dictionary mapping variable names to override values
        """
        return dict(self._overrides)

    @property
    def ltm_mode(self) -> str:
        """Whether this run was asked for its loops, and they have scores.

        Returns:
            ``"exhaustive"``, or ``"disabled"`` for a run made with
            ``analyze_loops=False`` and for a model with a conveyor or a queue,
            whose loops have no scores. :attr:`loops` answers either way.
        """
        if self._cached_ltm_mode is None:
            self._cached_ltm_mode = str(self._sim.get_ltm_mode())
        return self._cached_ltm_mode

    @property
    def time_spec(self) -> TimeSpec:
        """Time specification used for this run.

        Returns:
            TimeSpec with start, stop, dt, and units

        Example:
            >>> print(f"Simulated from {run.time_spec.start} to {run.time_spec.stop}")
            >>> print(f"Time step: {run.time_spec.dt}")
        """
        if self._cached_time_spec is None:
            self._cached_time_spec = self._extract_time_spec()
        return self._cached_time_spec

    def _extract_time_spec(self) -> TimeSpec:
        """Extract time specification from simulation results.

        Returns:
            TimeSpec with start, stop, dt from results
        """
        time_index = self.results.index
        if len(time_index) < 2:
            start = float(time_index[0]) if len(time_index) > 0 else 0.0
            return TimeSpec(start=start, stop=start, dt=1.0, units=None)

        start = float(time_index[0])
        stop = float(time_index[-1])
        dt = float(time_index[1] - time_index[0])

        return TimeSpec(start=start, stop=stop, dt=dt, units=None)
