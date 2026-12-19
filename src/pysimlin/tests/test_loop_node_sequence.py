"""A loop's ``variables`` is its circuit, each variable once.

The fixture is a per-element growth loop closed through ``total = SUM(pop)``. The
loops of all elements are one, by the names of the variables without elements, and
the elements meet in the total, so ``Model.analyze`` has them as one too.
"""

from __future__ import annotations

import json
from typing import TYPE_CHECKING, Any

import simlin

if TYPE_CHECKING:
    from pathlib import Path


def _bare_reducer_json() -> dict[str, Any]:
    return {
        "name": "bare_reducer",
        "simSpecs": {"startTime": 0.0, "endTime": 20.0, "dt": "1", "method": "euler"},
        "models": [
            {
                "name": "main",
                "stocks": [
                    {
                        "name": "pop",
                        "inflows": ["growth"],
                        "outflows": [],
                        "arrayedEquation": {
                            "dimensions": ["Region"],
                            "elements": [
                                {"subscript": "nyc", "equation": "100"},
                                {"subscript": "boston", "equation": "200"},
                                {"subscript": "la", "equation": "300"},
                            ],
                        },
                    }
                ],
                "flows": [
                    {
                        "name": "growth",
                        "arrayedEquation": {
                            "dimensions": ["Region"],
                            "equation": "pop * 0.02 * (1 - total / 1000)",
                        },
                    }
                ],
                "auxiliaries": [{"name": "total", "equation": "SUM(pop)"}],
                "views": [],
            }
        ],
        "dimensions": [{"name": "Region", "elements": ["nyc", "boston", "la"]}],
        "units": [],
    }


def test_loops_through_a_total_report_their_circuit_once(tmp_path: Path) -> None:
    path = tmp_path / "bare_reducer.sd.json"
    path.write_text(json.dumps(_bare_reducer_json()))
    model = simlin.load(path)
    circuits = {("growth", "pop"), ("growth", "pop", "total")}
    assert {loop.variables for loop in model.loops} == circuits
    run = model.run(analyze_loops=True)
    analysis = model.analyze()
    for loops in (run.loops, analysis.loops):
        assert {loop.variables for loop in loops} == circuits
    # No loop leads where elements meet in a total.
    assert run.dominant_periods == analysis.dominant_periods == ()
    with model.simulate() as sim:
        sim.run_to_end()
        for loop in run.loops:
            assert sim.get_loop_element_count(loop.id) == 3
