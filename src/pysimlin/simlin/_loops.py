"""Reads the engine's loops out of the structure that it gives them in."""

from __future__ import annotations

from typing import Any

import numpy as np

from ._ffi import c_to_string, ffi, lib
from .analysis import Analysis, Loop, LoopPolarity, Partition
from .run import DominantPeriod


def take_loops(c_loops: Any) -> Analysis:
    """The loops of a ``SimlinLoops``, which is freed."""
    try:
        total = int(c_loops.total)
        elements = tuple(_loop(c_loops.elements[i]) for i in range(c_loops.element_count))
        return Analysis(
            loops=tuple(_loop(c_loops.loops[i], elements) for i in range(c_loops.count)),
            dominant_periods=tuple(
                DominantPeriod(
                    dominant_loops=_strings(p.dominant_loops, p.dominant_loop_count),
                    start_time=float(p.start),
                    end_time=float(p.end),
                    partition=_index(p.partition),
                    elements_differ=c_to_string(p.elements_differ),
                )
                for p in (c_loops.periods[i] for i in range(c_loops.period_count))
            ),
            partitions=tuple(
                Partition(stocks=_strings(p.stocks, p.stock_count), loop_count=int(p.loop_count))
                for p in (c_loops.partitions[i] for i in range(c_loops.partition_count))
            ),
            complete=bool(c_loops.complete),
            total=None if total < 0 else total,
            scored_every=int(c_loops.scored_every),
            note=c_to_string(c_loops.note),
        )
    finally:
        lib.simlin_free_loops(c_loops)


def _loop(c_loop: Any, elements: tuple[Loop, ...] = ()) -> Loop:
    """A loop, with those of its elements out of all the list's."""
    first = int(c_loop.first_element)
    return Loop(
        id=c_to_string(c_loop.id) or "",
        variables=_strings(c_loop.variables, c_loop.var_count),
        polarity=LoopPolarity(c_loop.polarity),
        polarity_confidence=float(c_loop.polarity_confidence),
        behavior_time_series=series(c_loop.relative_score, c_loop.relative_score_len),
        name=c_to_string(c_loop.name),
        partition=_index(c_loop.partition),
        score=series(c_loop.score, c_loop.score_len),
        loop_count=int(c_loop.loop_count),
        elements=elements[first : first + int(c_loop.element_count)],
        not_scored=c_to_string(c_loop.not_scored),
    )


def _strings(c_strings: Any, count: int) -> tuple[str, ...]:
    return tuple(c_to_string(c_strings[i]) or "" for i in range(count))


def _index(partition: int) -> int | None:
    """A place in the partitions of the same list, or ``None`` for the -1 of a loop that
    is in none."""
    return None if partition < 0 else int(partition)


def series(c_numbers: Any, count: int) -> np.ndarray[Any, np.dtype[np.float64]] | None:
    """A copy of numbers of the engine's, or ``None`` where there are none."""
    if count == 0 or c_numbers == ffi.NULL:
        return None
    return np.frombuffer(ffi.buffer(c_numbers, count * 8), dtype=np.float64).copy()
