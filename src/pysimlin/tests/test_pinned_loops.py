"""End-to-end tests of naming a feedback loop.

A loop is named by its variable set via the edit/patch API
(``patch.set_loop_name``), and has the name wherever it is listed.
"""

from __future__ import annotations

import numpy as np
import pytest

import simlin
from simlin.errors import SimlinRuntimeError
from simlin.types import Flow, Stock


def _named_loop_beside_a_ring_model() -> simlin.Model:
    """A ring of sixty stocks, and beside it a two-stock loop with a name."""
    project = simlin.Project.new(name="named_loop", sim_start=0.0, sim_stop=5.0, dt=0.25)
    model = project.main_model
    with model.edit() as (_current, patch):
        ring = 60
        for i in range(ring):
            nxt = (i + 1) % ring
            patch.upsert(Flow(name=f"f{i}", equation=f"stock_{nxt} * 0.001"))
            patch.upsert(
                Stock(name=f"stock_{i}", initial_equation="10", inflows=[f"f{i}"], outflows=[])
            )
        # Small two-stock reinforcing loop: a -> to_b -> b -> to_a -> a.
        patch.upsert(Stock(name="a", initial_equation="100", inflows=["to_a"], outflows=[]))
        patch.upsert(Stock(name="b", initial_equation="100", inflows=["to_b"], outflows=[]))
        patch.upsert(Flow(name="to_b", equation="a * 0.05"))
        patch.upsert(Flow(name="to_a", equation="b * 0.05"))
        # In the same patch: upserts run first, assigning the UIDs SetLoopName
        # resolves against.
        patch.set_loop_name("ab loop", ["a", "to_b", "b", "to_a"])
    return model


def _small_two_loop_model() -> simlin.Model:
    """A small two-loop population model."""
    project = simlin.Project.new(name="two_loop", sim_start=0.0, sim_stop=20.0, dt=0.25)
    model = project.main_model
    with model.edit() as (_current, patch):
        patch.upsert(
            Stock(
                name="population",
                initial_equation="100",
                inflows=["births"],
                outflows=["deaths"],
            )
        )
        patch.upsert(Flow(name="births", equation="population * 0.08"))
        from simlin.types import Aux

        patch.upsert(Aux(name="crowding", equation="population / 1000"))
        patch.upsert(Flow(name="deaths", equation="population * crowding"))
    return model


class TestNameViaEditApi:
    """The edit/patch API can name a loop."""

    def test_set_loop_name_op_round_trips(self) -> None:
        model = _small_two_loop_model()
        with model.edit() as (_current, patch):
            patch.set_loop_name("growth", ["population", "births"])
        # Re-fetch via a fresh run to confirm the model is still simulatable.
        run = model.run(analyze_loops=True)
        assert run.ltm_mode == "exhaustive"

    def test_loop_name_recoverable_from_model_loops(self) -> None:
        model = _small_two_loop_model()

        before = model.loops
        assert before, "the two-loop model has structural loops"
        assert all(loop.name is None for loop in before)

        with model.edit() as (_current, patch):
            patch.set_loop_name("Ocean carbon uptake", ["population", "births"])

        named = [loop for loop in model.loops if loop.name is not None]
        assert [(loop.id, loop.name) for loop in named] == [("r2", "Ocean carbon uptake")]


class TestNamedLoop:
    """A named loop has its name and its scores wherever it is listed."""

    def test_a_named_loop_is_listed_with_its_name(self) -> None:
        model = _named_loop_beside_a_ring_model()
        run = model.run(analyze_loops=True)
        analysis = model.analyze()
        assert run.loops_complete
        for loops in (model.loops, run.loops, analysis.loops):
            assert sorted((len(loop), loop.name) for loop in loops) == [
                (4, "ab loop"),
                (120, None),
            ]
        by_name = {loop.name: loop for loop in run.loops}
        named = by_name["ab loop"]
        assert '"ab loop"' in str(named)
        assert named.id == next(loop.id for loop in model.loops if loop.name == "ab loop")
        # It is alone in its partition, so its share is one once it acts.
        shares = named.behavior_time_series
        assert shares is not None
        assert shares[0] == 0.0
        assert np.all(shares[1:] == 1.0)


def _named_loop_of_an_array_model(arrayed_population_ltm_path) -> simlin.Model:
    """`population[Region]` with births and deaths over NYC, Boston and LA, the
    births loop named."""
    model = simlin.load(arrayed_population_ltm_path)
    with model.edit() as (_current, patch):
        patch.set_loop_name("regional growth", ["population", "births"])
    return model


class TestNamedLoopOfAnArray:
    """A name is of the loops of all elements (GH #653), and each element's loop
    is read by it."""

    def test_the_name_is_of_every_elements_loop(self, arrayed_population_ltm_path) -> None:
        model = _named_loop_of_an_array_model(arrayed_population_ltm_path)
        run = model.run(analyze_loops=True)
        named = [loop for loop in run.loops if loop.name == "regional growth"]
        assert [loop.variables for loop in named] == [("births", "population")]
        elements = named[0].elements
        assert {loop.name for loop in elements} == {"regional growth"}
        # LA is at equilibrium (births == deaths), so its loops never act.
        acts = {loop.id: bool(np.any(loop.behavior_time_series != 0.0)) for loop in elements}
        of = {region: f"{named[0].id}[{region}]" for region in ("nyc", "boston", "la")}
        assert acts == {of["nyc"]: True, of["boston"]: True, of["la"]: False}
        assert elements[-1].id == of["la"]

    def test_each_elements_loop_is_read_by_it(self, arrayed_population_ltm_path) -> None:
        model = _named_loop_of_an_array_model(arrayed_population_ltm_path)
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            loop_id = next(lp.id for lp in model.loops if lp.name == "regional growth")
            assert sim.get_loop_element_count(loop_id) == 3
            regions = ("NYC", "Boston", "LA")
            share = {r: sim.get_relative_loop_score(loop_id, element=r) for r in regions}
            raw = {r: sim.get_loop_score(loop_id, element=r) for r in regions}
            assert np.all(share["LA"] == 0.0)
            assert np.all(raw["LA"] == 0.0)

            # Births of 0.03 against deaths of 0.01 in NYC, and of 0.02 against as
            # much in Boston: of what each does, and of its net change.
            assert np.allclose(share["NYC"][1:], 3 / 4)
            assert np.allclose(share["Boston"][1:], 2 / 3)
            assert np.allclose(raw["NYC"][1:], 3 / 2)
            assert np.allclose(raw["Boston"][1:], 2)

            # The regions do not feed each other, so the loop of all is the mean of
            # those that act.
            mean = (share["NYC"] + share["Boston"]) / 2
            assert np.allclose(sim.get_relative_loop_score(loop_id), mean)
            mean = (raw["NYC"] + raw["Boston"]) / 2
            assert np.allclose(sim.get_loop_score(loop_id), mean)

            with pytest.raises(SimlinRuntimeError, match="no element 'Tokyo'"):
                sim.get_loop_score(loop_id, element="Tokyo")
