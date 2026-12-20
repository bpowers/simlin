"""What there is to say of a run's loops: Run.analysis, and Model.analyze(), which
is that of the base case with a limit on the time to look for them.
"""

from __future__ import annotations

import json
from typing import TYPE_CHECKING

import numpy as np
import pytest

import simlin
from simlin import Analysis, DominantPeriod, Loop, Partition

if TYPE_CHECKING:
    from pathlib import Path


@pytest.fixture
def logistic_model(logistic_growth_ltm_path: Path) -> simlin.Model:
    """Load the small logistic-growth LTM model."""
    return simlin.load(logistic_growth_ltm_path)


class TestAnalyzeDiscovery:
    """Model.analyze() returns the Analysis of the base case."""

    def test_is_the_analysis_of_the_base_case(self, logistic_model: simlin.Model) -> None:
        analysis = logistic_model.analyze()
        assert isinstance(analysis, Analysis)
        assert analysis is logistic_model.base_case.analysis
        run = logistic_model.base_case
        assert (run.loops, run.dominant_periods) == (analysis.loops, analysis.dominant_periods)
        assert run.loops_complete is analysis.complete

    def test_says_that_the_loops_are_all(self, logistic_model: simlin.Model) -> None:
        analysis = logistic_model.analyze()
        assert analysis.complete is True
        assert analysis.total == len(analysis.loops) == 2
        assert analysis.scored_every == 1

    def test_discovers_loops_with_importance(self, logistic_model: simlin.Model) -> None:
        analysis = logistic_model.analyze()

        assert len(analysis.loops) > 0, "discovery should find loops on logistic growth"

        for loop in analysis.loops:
            assert isinstance(loop, Loop)
            assert loop.id, "each discovered loop must have an id"
            assert len(loop.variables) >= 2, "loop chains contain at least two variables"
            # The importance series is populated from the FFI importance array.
            assert loop.behavior_time_series is not None, (
                f"discovered loop {loop.id} must carry an importance series"
            )
            assert len(loop.behavior_time_series) > 0
            assert np.all(np.isfinite(loop.behavior_time_series))
            # Importance is the SIGNED partition-relative loop score, so every
            # value lies in [-1, 1] (NOT a raw |loop score|, which is
            # partition-incomparable and can exceed 1).
            assert np.all(loop.behavior_time_series >= -1.0)
            assert np.all(loop.behavior_time_series <= 1.0)
            # average_importance() reads behavior_time_series; it must be a real
            # number for a discovered loop (not None, as it is for structural).
            avg = loop.average_importance()
            assert avg is not None

    def test_discovered_importance_is_partition_relative(
        self, logistic_model: simlin.Model
    ) -> None:
        # On the two-loop logistic-growth model both loops share one cycle
        # partition, so at any timestep where both are active their |importance|
        # values sum to ~1.0 -- the signature of a partition-relative score
        # (each loop's share of the partition total), not a raw magnitude.
        analysis = logistic_model.analyze()
        assert len(analysis.loops) == 2, "logistic growth has exactly two loops"
        series = [lp.behavior_time_series for lp in analysis.loops]
        assert all(s is not None for s in series)
        a, b = series[0], series[1]
        assert a is not None
        assert b is not None
        both_active = (a != 0.0) & (b != 0.0)
        assert np.any(both_active), "there must be steps where both loops are active"
        sums = np.abs(a[both_active]) + np.abs(b[both_active])
        assert np.allclose(sums, 1.0, atol=1e-6), (
            "where both loops are active their |importance| must sum to ~1.0"
        )
        # The balancing carrying-capacity loop reads negative somewhere; the
        # reinforcing growth loop reads positive somewhere.
        all_values = np.concatenate([a, b])
        assert np.any(all_values < 0.0), "a balancing loop must read negative"
        assert np.any(all_values > 0.0), "a reinforcing loop must read positive"

    def test_discovered_loop_variables_have_no_trailing_repeat(
        self, logistic_model: simlin.Model
    ) -> None:
        # Discovered loops must use the same bare-node-sequence convention as
        # structural loops (Model.loops): the closing node is implied, NOT stored
        # as a trailing repeat of the first variable. Loop.__str__ closes the
        # chain itself, so a stored repeat would double the closing node and
        # Loop.__len__ would overcount.
        analysis = logistic_model.analyze()
        assert analysis.loops

        structural_ids = {lp.id for lp in logistic_model.loops}

        for loop in analysis.loops:
            vars = loop.variables
            assert len(vars) >= 2
            assert vars[0] != vars[-1], (
                f"discovered loop {loop.id} stores a trailing repeat: {vars}"
            )
            assert len(loop) == len(vars)
            # __str__ closes the chain exactly once (no '... -> A -> A' tail).
            assert not str(loop).endswith(f"-> {vars[0]} -> {vars[0]}")

        # Same node count as the structural enumeration for loops present in both.
        for loop in analysis.loops:
            if loop.id in structural_ids:
                structural = next(lp for lp in logistic_model.loops if lp.id == loop.id)
                assert len(loop.variables) == len(structural.variables)

    def test_discovers_dominant_periods(self, logistic_model: simlin.Model) -> None:
        analysis = logistic_model.analyze()

        assert len(analysis.dominant_periods) > 0, "logistic growth should have dominant periods"
        for period in analysis.dominant_periods:
            assert isinstance(period, DominantPeriod)
            assert period.start_time <= period.end_time
            assert len(period.dominant_loops) > 0, "a period must name dominant loops"

    def test_dominant_periods_are_per_partition(self, logistic_model: simlin.Model) -> None:
        """GH #998 (surface 1): dominance is selected WITHIN a cycle
        partition, and every period says which partition it describes.

        An isolated decay stock adds a single-loop partition whose relative
        score is exactly -1 while active; under the old flat cross-partition
        ranking it smothered the competitive partition at every step (on
        C-LEARN the isolated trace-gas loops hid every climate loop)."""
        from simlin.types import Flow, Stock

        with logistic_model.edit() as (_current, patch):
            patch.upsert(Flow(name="iso_out", equation="iso * 0.1"))
            patch.upsert(Stock(name="iso", initial_equation="50", inflows=[], outflows=["iso_out"]))
        analysis = logistic_model.analyze()

        assert len(analysis.partitions) == 2, "two isolated stocks -> two partitions"
        competitive = next(i for i, p in enumerate(analysis.partitions) if p.loop_count > 1)
        lone_loop = next(loop for loop in analysis.loops if any("iso" in v for v in loop.variables))
        assert lone_loop.partition != competitive

        assert analysis.dominant_periods, "periods must exist"
        # The competitive partition keeps its own dominance timeline.
        assert any(p.partition == competitive for p in analysis.dominant_periods), (
            f"the competitive partition must have periods: {analysis.dominant_periods}"
        )
        for period in analysis.dominant_periods:
            assert period.partition is not None
            # The lone loop is confined to its own partition's periods.
            if lone_loop.id in period.dominant_loops:
                assert period.partition == lone_loop.partition

    def test_timeout_seconds_completes(self, logistic_model: simlin.Model) -> None:
        # A generous timeout on a tiny model completes without truncation.
        analysis = logistic_model.analyze(timeout=60.0)
        assert analysis.complete
        assert len(analysis.loops) > 0

    def test_partition_metadata(self, logistic_model: simlin.Model) -> None:
        # Logistic growth has one stock (population), so both discovered loops
        # share a single cycle partition: Analysis.partitions holds one entry
        # (with the stock name and a loop_count matching the returned loops),
        # and every loop's partition indexes it.
        analysis = logistic_model.analyze()
        assert len(analysis.loops) == 2

        assert len(analysis.partitions) == 1, "one stock means one cycle partition"
        partition = analysis.partitions[0]
        assert isinstance(partition, Partition)
        assert any("population" in s for s in partition.stocks), (
            f"the partition's stocks must name the model's stock: {partition.stocks}"
        )
        assert partition.loop_count == len(analysis.loops)
        for loop in analysis.loops:
            assert loop.partition == 0, (
                f"loop {loop.id} must index the single (dense index 0) partition"
            )

    def test_structural_loops_carry_partition(self, logistic_model: simlin.Model) -> None:
        # GH #685: the structural Model.loops surface now carries cycle-partition
        # metadata too. Each loop's partition (when present) indexes
        # Model.loop_partitions, and the partition stock sets agree with the
        # discovery surface (Analysis.partitions) for the same model -- since
        # GH #746 both surfaces partition at element granularity, so this
        # holds for scalar and arrayed models alike (this fixture is scalar).
        partitions = logistic_model.loop_partitions
        for loop in logistic_model.loops:
            assert loop.partition is None or 0 <= loop.partition < len(partitions)
        exhaustive_sets = {frozenset(p.stocks) for p in partitions}
        discovery_sets = {frozenset(p.stocks) for p in logistic_model.analyze().partitions}
        assert exhaustive_sets == discovery_sets


class TestElements:
    """The loops that the elements of an array have alike are one, with each in it."""

    def test_each_elements_loop_is_in_that_of_all(self, two_regions: simlin.Model) -> None:
        run = two_regions.run()
        births = next(loop for loop in run.loops if "births" in loop.variables)
        assert births.variables == ("births", "people")
        assert births.loop_count == 2
        assert [e.id for e in births.elements] == [f"{births.id}[{r}]" for r in ("north", "south")]
        for element, region in zip(births.elements, ("north", "south"), strict=True):
            assert element.variables == (f"births[{region}]", f"people[{region}]")
            assert (element.loop_count, element.elements) == (1, ())
            assert element.partition == births.partition
        # Each region goes its own way, so what they are together is the mean.
        shares = [e.behavior_time_series for e in births.elements]
        assert births.behavior_time_series == pytest.approx((shares[0] + shares[1]) / 2)
        # What is said of one is what is to be had by its name.
        with two_regions.simulate() as sim:
            sim.run_to_end()
            for element, region in zip(births.elements, ("north", "south"), strict=True):
                share = sim.get_relative_loop_score(births.id, element=region)
                assert np.array_equal(element.behavior_time_series, share)
                assert np.array_equal(element.score, sim.get_loop_score(births.id, element=region))

    def test_it_is_said_where_the_regions_have_other_leaders(
        self, two_regions: simlin.Model
    ) -> None:
        run = two_regions.run()
        assert run.dominant_periods
        assert all(p.elements_differ is None for p in run.dominant_periods)
        # One that begins above its limit is led there by what holds it back.
        run = two_regions.run(overrides={"start[south]": 500})
        births, deaths = (
            next(loop.id for loop in run.loops if flow in loop.variables)
            for flow in ("births", "deaths")
        )
        said = run.dominant_periods[0].elements_differ
        assert said in (
            f"{births} in north; {deaths} in south",
            f"{deaths} in south; {births} in north",
        )

    def test_the_models_loops_have_their_elements_too(self, two_regions: simlin.Model) -> None:
        loops = two_regions.loops
        assert [(loop.loop_count, len(loop.elements)) for loop in loops] == [(2, 2), (2, 2)]
        for loop in loops:
            assert loop.score is None
            assert loop.behavior_time_series is None
            assert all(e.id.startswith(f"{loop.id}[") for e in loop.elements)

    def test_a_run_stopped_half_way_has_its_shares(self, two_regions: simlin.Model) -> None:
        with two_regions.simulate() as sim:
            sim.run_to(5.0)
            run = sim.get_run()
        assert len(run.results) == 6
        assert run.loops
        for loop in run.loops:
            for one in (loop, *loop.elements):
                assert one.behavior_time_series is not None
                assert len(one.behavior_time_series) == 6
                assert np.any(one.behavior_time_series != 0.0)


class TestAnalyzeTruncation:
    """A tiny timeout stops the search for loops without hanging."""

    def test_tiny_timeout_tells_what_was_seen(self) -> None:
        # Eleven stocks that all feed each other have five million loops. What was
        # seen in a millisecond is told, and that it is not all: `total` is None,
        # since nobody counted them, which is not the claim that the model has none.
        analysis = dense_model(11).analyze(timeout=0.001)
        assert analysis.complete is False
        assert analysis.total is None
        assert analysis.loops

    def test_more_loops_than_are_listed_are_counted(self) -> None:
        run = dense_model(9).run()
        analysis = run.analysis
        assert len(analysis.loops) == 200
        assert analysis.total is not None
        assert analysis.total > 200
        assert analysis.complete is False
        assert run.loops_complete is False

    def test_negative_timeout_rejected(self, logistic_model: simlin.Model) -> None:
        with pytest.raises(ValueError, match="non-negative"):
            logistic_model.analyze(timeout=-1.0)


class TestAnalyzeAnalysisError:
    """`analysis_error` tells a model that does not run from one with more loops than
    could be looked at: `complete` is False and `total` None for both, so this is the
    field to check first."""

    def test_unanalyzable_model_reports_analysis_error(
        self, unanalyzable_model: simlin.Model
    ) -> None:
        # A flow reading a variable that does not exist cannot be compiled, so
        # LTM analysis never starts. `Model.analyze()` itself must not raise:
        # this is a fact about the model, surfaced as data on the result.
        analysis = unanalyzable_model.analyze()
        assert analysis.analysis_error is not None
        # The message names the variable that failed to compile, never the
        # reference it could not resolve.
        assert "births" in analysis.analysis_error, "names the failing variable (births)"
        assert analysis.loops == ()
        assert analysis.dominant_periods == ()
        assert analysis.partitions == ()
        assert analysis.complete is False
        assert analysis.total is None

    def test_healthy_model_has_no_analysis_error(self, logistic_model: simlin.Model) -> None:
        analysis = logistic_model.analyze()
        assert analysis.analysis_error is None

    def test_rk4_model_is_analyzed(self, rk4_feedback_model: simlin.Model) -> None:
        # LTM runs under RK4 (its scores dt-step ratios reported at the saved
        # steps), so a feedback loop on an RK4 model is analyzed like any other.
        analysis = rk4_feedback_model.analyze()
        assert analysis.analysis_error is None
        assert [loop.id for loop in analysis.loops] == ["r1"]

    def test_a_model_at_rest_says_why_nothing_led(self) -> None:
        from simlin.types import Flow, Stock

        model = simlin.Project.new(name="seeks", sim_start=0.0, sim_stop=5.0, dt=1.0).main_model
        with model.edit() as (_current, patch):
            patch.upsert(Stock(name="level", initial_equation="100", inflows=["inflow"]))
            patch.upsert(Flow(name="inflow", equation="(100 - level) / 5"))
        analysis = model.analyze()
        assert analysis.analysis_error is None
        assert analysis.note is not None
        assert "No loop was active" in analysis.note
        assert [loop.id for loop in analysis.loops] == ["b1"]
        with model.edit() as (_current, patch):
            patch.upsert(Stock(name="level", initial_equation="50", inflows=["inflow"]))
        assert model.analyze().note is None


@pytest.fixture
def rk4_feedback_model() -> simlin.Model:
    """A single-stock feedback-loop model using RK4 integration."""
    from simlin.types import Aux, Flow, Stock

    project = simlin.Project.new(name="rk4_feedback", sim_start=0.0, sim_stop=10.0, dt=1.0)
    project.set_sim_specs(sim_method="rk4")
    model = project.main_model
    with model.edit() as (_current, patch):
        patch.upsert(Aux(name="birth_rate", equation="0.02"))
        patch.upsert(
            Stock(name="population", initial_equation="100", inflows=["births"], outflows=[])
        )
        patch.upsert(Flow(name="births", equation="population * birth_rate"))
    return model


@pytest.fixture
def unanalyzable_model(tmp_path: Path) -> simlin.Model:
    """A feedback-loop model whose flow reads a variable that does not exist,
    so nothing compiles and `Model.analyze()` reports `analysis_error`. Loaded from
    XMILE, because the edit API refuses a patch that introduces a compile error."""
    xmile = b"""<?xml version='1.0' encoding='utf-8'?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
    <header><vendor>test</vendor><product lang="en">test</product></header>
    <sim_specs method="euler"><start>0</start><stop>10</stop><dt>1</dt></sim_specs>
    <model name="main">
        <variables>
            <stock name="population"><eqn>100</eqn><inflow>births</inflow></stock>
            <flow name="births"><eqn>population * nonexistent_variable</eqn></flow>
        </variables>
    </model>
</xmile>"""
    path = tmp_path / "unanalyzable.stmx"
    path.write_bytes(xmile)
    return simlin.load(path)


@pytest.fixture
def two_regions(tmp_path: Path) -> simlin.Model:
    """Two regions that each grow to a limit of their own."""
    regions = {"name": "region", "elements": ["north", "south"]}

    def arrayed(name: str, equation: str, **more: object) -> dict[str, object]:
        over = {"dimensions": ["region"], "equation": equation}
        return {"name": name, "arrayedEquation": over, **more}

    main = {
        "name": "main",
        "stocks": [arrayed("people", "start", inflows=["births"], outflows=["deaths"])],
        "auxiliaries": [arrayed("start", "10")],
        "flows": [
            arrayed("births", "people * 0.4"),
            arrayed("deaths", "people * people * 0.004"),
        ],
    }
    specs = {"startTime": 0, "endTime": 20, "dt": "1"}
    project = {"name": "regions", "simSpecs": specs, "dimensions": [regions], "models": [main]}
    path = tmp_path / "regions.sd.json"
    path.write_text(json.dumps(project))
    return simlin.load(path)


def dense_model(n: int) -> simlin.Model:
    """``n`` stocks that all feed each other or hold each other back."""
    from simlin.types import Flow, Stock

    project = simlin.Project.new(name="dense", sim_start=0.0, sim_stop=5.0, dt=1.0)
    model = project.main_model
    with model.edit() as (_current, patch):
        for i in range(n):
            others = " + ".join(
                f"s{j} * {'-' if j % 2 else ''}0.0{2 + (i + 2 * j) % 3}" for j in range(n) if j != i
            )
            patch.upsert(Flow(name=f"f{i}", equation=others))
            patch.upsert(Stock(name=f"s{i}", initial_equation="10", inflows=[f"f{i}"], outflows=[]))
    return model
