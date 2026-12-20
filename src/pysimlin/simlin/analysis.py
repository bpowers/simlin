"""Analysis types for the simlin package."""

from __future__ import annotations

from collections.abc import Iterable  # noqa: TC003 -- see below
from dataclasses import dataclass
from enum import IntEnum
from typing import TYPE_CHECKING

import numpy as np

# `Iterable` is imported at RUNTIME (the noqa above suppresses ruff's TC003)
# because it annotates the PUBLIC `links_by_target` signature: with a
# TYPE_CHECKING-only import, `typing.get_type_hints(simlin.links_by_target)`
# -- and any doc generator or type-driven framework built on it -- raises
# NameError. (The `NDArray` annotations below stay TYPE_CHECKING-only; that
# is the ecosystem-wide numpy convention and predates this module.)

if TYPE_CHECKING:
    from numpy.typing import NDArray

    from .run import DominantPeriod


class LinkPolarity(IntEnum):
    """Polarity of a causal link."""

    POSITIVE = 0
    NEGATIVE = 1
    UNKNOWN = 2

    def __str__(self) -> str:
        if self == LinkPolarity.POSITIVE:
            return "+"
        elif self == LinkPolarity.NEGATIVE:
            return "-"
        else:
            return "?"


class LoopPolarity(IntEnum):
    """Polarity of a feedback loop.

    The polarity indicates how the loop affects the system:
    - REINFORCING (R): Loop amplifies changes (positive loop score)
    - BALANCING (B): Loop counteracts changes (negative loop score)
    - MOSTLY_REINFORCING (Rux): Mixed-sign runtime scores but predominantly
      reinforcing (polarity confidence at or above the engine's cutoff)
    - MOSTLY_BALANCING (Bux): Mixed-sign runtime scores but predominantly
      balancing (polarity confidence at or above the engine's cutoff)
    - UNDETERMINED (U): Loop polarity cannot be determined; mixed-sign
      runtime scores with neither polarity dominant

    Classification of a runtime score series -- including the confidence
    cutoff separating Rux/Bux from U -- happens engine-side (`sign` in
    `src/simlin-compiler/src/loops/report.rs`); Python only carries the label
    and the confidence the engine computed, so there is no second
    implementation to drift.

    All five integer values mirror the C FFI `SimlinLoopPolarity` 1:1
    (GH #495): the FFI does not coalesce MOSTLY_* down to R/B, and carries
    a polarity-confidence ratio alongside the polarity (see
    `Loop.polarity_confidence`). On the structural loop surface the FFI
    only emits R/B/U (it has no runtime scores); the MOSTLY_* variants and
    intermediate confidences arrive on the runtime surfaces (``Run.loops``,
    ``Sim.get_loops_runtime``, and discovery).
    """

    REINFORCING = 0
    BALANCING = 1
    UNDETERMINED = 2
    MOSTLY_REINFORCING = 3
    MOSTLY_BALANCING = 4

    def __str__(self) -> str:
        if self == LoopPolarity.REINFORCING:
            return "R"
        elif self == LoopPolarity.BALANCING:
            return "B"
        elif self == LoopPolarity.MOSTLY_REINFORCING:
            return "Rux"
        elif self == LoopPolarity.MOSTLY_BALANCING:
            return "Bux"
        else:
            return "U"


@dataclass
class Link:
    """Represents a causal link between two variables."""

    from_var: str
    to_var: str
    polarity: LinkPolarity
    score: NDArray[np.float64] | None = None
    relative_score: NDArray[np.float64] | None = None
    """Relative LTM link-score series (GH #652).

    The raw :attr:`score` normalized, per target and per timestep, against
    the sum of ``|score|`` over **all** of :attr:`to_var`'s scored inputs --
    a value in ``[-1, 1]`` comparable between the inputs of ONE target.
    ``None`` exactly when :attr:`score` is ``None``; otherwise the same
    shape as :attr:`score`.  For ranking see :func:`links_by_target` and
    :attr:`scored_input_count` (GH #998): a target with a single scored
    input reads ``±1`` by construction.
    """

    scored_input_count: int = 0
    """How many of the links to this link's :attr:`to_var` target ever acted
    (GH #998); ``0`` where there is no run.

    A group of ONE reads exactly ``±1`` at every step **by construction**
    (there is nothing else to normalize against), so ranking links globally
    by ``abs(average_relative_score())`` floats such no-competition links to
    the top -- on C-LEARN, 58 of the global top 100 were single-input
    targets.  Group links by target (:func:`links_by_target`) and rank
    within a group; use this field to detect the trivial groups.  Per-step
    residual: a link that is NaN at only SOME steps counts here yet leaves
    its siblings momentarily unopposed at those steps."""

    scored_every: int = 1
    """Which steps :attr:`score` is of: the first and every so many after it, where to
    score each step of a long run would be too much. A step between two of them has
    the score of the first."""

    def __str__(self) -> str:
        """Return a human-readable string representation."""
        pol_str = str(self.polarity)
        return f"{self.from_var} --{pol_str}--> {self.to_var}"

    def has_score(self) -> bool:
        """Check if this link has LTM score data."""
        return self.score is not None and len(self.score) > 0

    def average_score(self) -> float | None:
        """Calculate the average RAW score across all time steps.

        .. warning::

            Raw link scores are **not comparable across different target
            variables** and are unusable for ranking links globally. The raw
            score divides by the change in the *target* variable, so a link
            into a near-constant target (a parameter, an equilibrium) produces
            an astronomically large score even when the link is unimportant
            (GH #652). Ranking links by ``|average_score()|`` surfaces these
            numerically degenerate links instead of the meaningful ones.

            To rank links by importance, use :meth:`average_relative_score`
            (or the :attr:`relative_score` series), which normalizes per
            target into a comparable ``[-1, 1]`` value.

        Returns ``None`` when there is no score series, and ``NaN``
        when every step is ``NaN`` (a link that never produced a
        defined score). The reduction runs over the finite subset so
        the all-``NaN`` case does not leak numpy's "Mean of empty
        slice" RuntimeWarning -- on large models a majority of causal
        links can have all-``NaN`` scores.
        """
        return self._average(self.score)

    def average_relative_score(self) -> float | None:
        """Average the **relative** link score across all time steps.

        Unlike :meth:`average_score`, the relative score is normalized per
        target into ``[-1, 1]``: the fraction of the target's change
        attributable to this input (GH #652). That makes it meaningful for
        comparing the inputs *of one target* against each other.

        .. warning::

            **It is not a global importance ranking.** The normalization is
            per target, so a link into a target with only ONE scored input
            (:attr:`scored_input_count` == 1) reads exactly ``±1`` at every
            step **by construction**, regardless of whether that target
            matters. Sorting all links by ``abs(average_relative_score())``
            therefore floats the links with no competition to the top.
            Observed on C-LEARN: 143 of 949 scored links have a single-input
            target, and 58 of the global top 100 by this metric were such
            links.

            To rank links, group by target with :func:`links_by_target`
            (which sorts within each group) and read the groups; a genuinely
            global ranking would need to weight each target by its own
            importance, which the relative score deliberately divides out.

        Returns ``None`` when there is no relative-score series, and ``NaN``
        when every step is ``NaN``; the reduction runs over the finite subset
        so the all-``NaN`` case stays warning-free.
        """
        return self._average(self.relative_score)

    @staticmethod
    def _average(series: NDArray[np.float64] | None) -> float | None:
        """Mean of a score series over its finite (non-NaN) entries.

        Returns ``None`` for an absent/empty series and ``NaN`` when every
        entry is ``NaN``, avoiding numpy's empty-slice RuntimeWarning.
        """
        if series is None or len(series) == 0:
            return None
        valid = series[~np.isnan(series)]
        if valid.size == 0:
            return float("nan")
        return float(valid.mean())

    def max_score(self) -> float | None:
        """Get the maximum RAW score across all time steps.

        See :meth:`average_score` for why raw scores are not comparable
        across targets; for ranking use the relative score.

        Returns ``None`` when there is no score series, and ``NaN``
        when every step is ``NaN``; the reduction runs over the finite
        subset so the all-``NaN`` case stays warning-free.
        """
        if self.score is None or len(self.score) == 0:
            return None
        valid = self.score[~np.isnan(self.score)]
        if valid.size == 0:
            return float("nan")
        # Not `valid.max()`: numpy's types for the method need Python 3.12, and
        # mypy checks for 3.11.
        return float(np.max(valid))


def links_by_target(links: Iterable[Link]) -> dict[str, tuple[Link, ...]]:
    """Group links by target, ranked within each group (GH #998).

    The relative link score is a share of its TARGET's change, so links are
    comparable only against the other inputs of the same target -- ranking
    the whole model's links by ``abs(average_relative_score())`` is
    dominated by targets with a single scored input, whose share is ``±1``
    by construction.  This helper makes the grouping structural: it returns
    ``{target: (links sorted by |average_relative_score()| descending)}``,
    so a cross-target comparison is something the caller has to build
    deliberately rather than fall into.

    Unscored links (``relative_score is None``) sort last within their
    group.  Iterate targets and read each group's top links; a group of one
    (see :attr:`Link.scored_input_count`) carries no ranking information.

    Example:
        >>> by_target = links_by_target(sim.get_links())
        >>> for target, group in by_target.items():
        ...     if len(group) > 1:
        ...         print(target, group[0])
    """
    grouped: dict[str, list[Link]] = {}
    for link in links:
        grouped.setdefault(link.to_var, []).append(link)

    def sort_key(link: Link) -> float:
        avg = link.average_relative_score()
        if avg is None or np.isnan(avg):
            return -1.0
        return abs(avg)

    return {
        target: tuple(sorted(group, key=sort_key, reverse=True))
        for target, group in grouped.items()
    }


@dataclass(frozen=True)
class Partition:
    """One cycle partition referenced by the loops of an :class:`Analysis`.

    A cycle partition is a group of stocks connected by feedback (a strongly
    connected component of the stock-to-stock reachability graph). Relative
    loop scores are normalized *within* a partition, so loop importance is
    only comparable between partition-mates -- group loops by
    :attr:`Loop.partition` to present them partition-by-partition (e.g. lead
    with the model's giant component).
    """

    stocks: tuple[str, ...]
    """The partition's stock names (element-level for arrayed models, e.g.
    ``population[nyc]``), sorted lexicographically."""

    loop_count: int
    """Number of loops in the returned loop list that belong to this
    partition."""


@dataclass(frozen=True)
class Loop:
    """
    Represents a feedback loop, or those that the elements of an array have alike.

    When obtained from Model.loops (structural), behavior_time_series is None.
    When obtained from a run (Run.loops, Model.analyze), it is the loop's share of
    what all the loops of its partition did at each time step, or None for a loop
    that has no score (:attr:`not_scored`).

    Immutable - modifying attributes will not change the model.
    """

    id: str
    """Loop identifier (e.g., 'r1', 'b2', 'u3', and 'r1[north]' for the loop of one
    element of an array). The letter is what the loop was in this run, and the
    number is the loop's own in every run of the model, so 'r1' of one run and 'b1'
    of another are one loop. Only where all of a model's loops can be listed do they
    have numbers of their own: a model with more has them numbered anew in each run,
    by how much they mattered in it."""

    variables: tuple[str, ...]
    """Variables in this loop, in order. A loop that stands for those of all
    elements of an array has their names without elements."""

    polarity: LoopPolarity
    """Loop polarity: REINFORCING (R), BALANCING (B), MOSTLY_REINFORCING (Rux),
    MOSTLY_BALANCING (Bux), or UNDETERMINED (U). The MOSTLY_* ones are of a run
    alone: the loop showed both signs, and one of them for at least 0.99 of what it
    did. See :attr:`polarity_confidence`."""

    polarity_confidence: float = 1.0
    """Polarity-confidence ratio in ``[0.0, 1.0]`` behind :attr:`polarity`
    (GH #495): how much more of one sign than of the other the loop was in the run,
    ``1.0`` for a loop of one sign. Of a loop that did not act, and on
    ``Model.loops``, it is ``1.0`` where its equations give it a sign and ``0.0``
    where they do not."""

    behavior_time_series: NDArray[np.float64] | None = None
    """
    Loop's contribution to model behavior over time, as the SIGNED relative
    loop score in ``[-1, 1]``: the loop's share of its cycle partition's total
    absolute loop score, with sign preserved (a balancing loop reads negative).
    Comparable across loops, so ``abs(...)`` ranks loops by dominance.
    None for structural loops; populated for loops from ``Run`` objects and
    ``Model.analyze()``, but for one that has no score.
    """

    name: str | None = None
    """The name the modeler gave the loop via ``set_loop_name``, or ``None``."""

    partition: int | None = None
    """RESULT-SCOPED index naming this loop's cycle partition
    (:attr:`Model.loop_partitions`, :attr:`Analysis.partitions`), or ``None`` for a
    loop that is in none. Indices are dense, assigned in first-appearance order
    over the loop list; they identify partitions within ONE result only and are not
    stable across runs or model edits -- key on :attr:`Partition.stocks` for a
    durable identity."""

    score: NDArray[np.float64] | None = None
    """The loop's score at each step, the product of the scores of its links, before
    it is made a share of its partition: what says something of a loop that is alone
    in its partition, whose share is 1 whatever it does. None for structural loops, and
    for one that has no score."""

    loop_count: int = 1
    """How many loops it is: more than one for those that the elements of an array
    have alike."""

    elements: tuple[Loop, ...] = ()
    """Those by themselves, the most important first and last those that never acted:
    empty for one loop. There are fewer than :attr:`loop_count` where some did too
    little to speak of or were too many. The share of each is of what went on among
    the stocks that it feeds, and where those are its own that of all of them
    together is the mean of theirs."""

    not_scored: str | None = None
    """Why the loop has no score in any run, such as ``"passes a leak"``, or ``None`` for
    one that has. The method has no rule for what leaks from a conveyor, nor for what
    changes how one carries, such as its transit time: what the loop did is not known,
    and no other loop's share counts it."""

    def __str__(self) -> str:
        """Return a human-readable string representation."""
        var_chain = " -> ".join(self.variables)
        if self.variables:
            var_chain += f" -> {self.variables[0]}"
        name_part = f' "{self.name}"' if self.name else ""
        return f"Loop {self.id}{name_part} ({self.polarity}): {var_chain}"

    def __len__(self) -> int:
        """Return the number of variables in the loop."""
        return len(self.variables)

    def contains_variable(self, var_name: str) -> bool:
        """Check if a variable is part of this loop."""
        return var_name in self.variables

    def average_importance(self) -> float | None:
        """
        Average importance across simulation.

        Computes the mean of the absolute value of the behavior time series
        (the signed relative loop score in ``[-1, 1]``), so the result is in
        ``[0, 1]`` and comparable across loops -- a higher value means the loop
        is more dominant on average.
        Returns None if behavior_time_series is not available (structural loops, and
        one that has no score).

        Returns:
            Average importance score, or None if no behavioral data

        Example:
            >>> important_loops = [
            ...     l for l in run.loops if l.average_importance() and l.average_importance() > 0.1
            ... ]
        """
        if self.behavior_time_series is None or len(self.behavior_time_series) == 0:
            return None
        abs_series = np.abs(self.behavior_time_series)
        valid = abs_series[~np.isnan(abs_series)]
        if valid.size == 0:
            return float("nan")
        return float(valid.mean())

    def max_importance(self) -> float | None:
        """
        Maximum importance during simulation.

        Computes the maximum of the absolute value of the behavior time series
        (the signed relative loop score in ``[-1, 1]``), so the result is in
        ``[0, 1]``: the peak share of partition activity this loop ever drives.
        Returns None if behavior_time_series is not available (structural loops, and
        one that has no score).

        Returns:
            Maximum importance score, or None if no behavioral data

        Example:
            >>> peak_importance = max(l.max_importance() for l in run.loops if l.max_importance())
        """
        if self.behavior_time_series is None or len(self.behavior_time_series) == 0:
            return None
        abs_series = np.abs(self.behavior_time_series)
        valid = abs_series[~np.isnan(abs_series)]
        if valid.size == 0:
            return float("nan")
        return float(valid.max())


@dataclass(frozen=True)
class Analysis:
    """The feedback loops of a run (:attr:`Run.analysis`, :meth:`Model.analyze`) or of
    a model that was not run, with what each did and when each led."""

    loops: tuple[Loop, ...]
    """The loops, at most some 200: those that acted, first those that share their
    cycle partition with another, by mean ``abs`` share (descending), and then those
    ALONE in their partition, whose share is exactly ``±1`` at every step at which they
    act *by construction*; and last those of the model that never acted in the run,
    with a share of zero. The loops that the elements of an array have alike are one,
    with each by itself in its :attr:`Loop.elements`."""

    dominant_periods: tuple[DominantPeriod, ...] = ()
    """Intervals where a specific set of loops dominates behavior, computed
    PER CYCLE PARTITION: the tuple carries one timeline per partition, in the order
    of :attr:`partitions`. The periods of a loop alone in its partition are reported
    too -- filter on partitions whose :attr:`Partition.loop_count` is above 1 to
    drop them. A partition where elements of an array meet in a total has none,
    since no loop is said to lead there."""

    partitions: tuple[Partition, ...] = ()
    """The cycle partitions referenced by ``loops`` (each loop's
    ``partition`` indexes this tuple). Dense, in first-appearance order over
    the ranked loop list; result-scoped."""

    complete: bool = False
    """True when no loop was left out but those that never held a thousandth of what
    went on in their partition. Check this before reading an absent loop as evidence
    the model has none.

    Also False when :attr:`analysis_error` is set, so check that first."""

    total: int | None = None
    """How many loops there would be with none left out. More than ``loops`` has where
    there are too many to list: ``loops`` then has the leading loops of each partition
    and each step, and the most important of the others. None where nobody counted
    them, since there were too many to look at or the ``timeout`` elapsed: ``loops``
    then has the strongest that were found, and shares are of the loops that were
    seen. None and 0 are different claims: 0 means that the model has no loop."""

    scored_every: int = 1
    """Which steps the scores are of: the first and every so many after it, where to
    score each step of a long run would be too much. A step between two of them has
    the score of the first, so a lead changes hands no nearer than that."""

    note: str | None = None
    """What there is to say of the scores of a run: why no loop has one, where none was
    active, as in a model at rest, and ``loops`` has those of the model's equations; and
    that each share is of the loops that have a score, where others have none
    (:attr:`Loop.not_scored`). None otherwise."""

    analysis_error: str | None = None
    """Why there is no analysis, when the model does not compile or run. Every
    other field is then empty."""
