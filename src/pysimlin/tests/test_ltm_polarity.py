"""Tests for LTM loop score polarity.

These tests verify that the loop score polarity matches the LTM papers:
- Reinforcing (R) loops have POSITIVE loop scores
- Balancing (B) loops have NEGATIVE loop scores
"""

import math

from simlin import Project
from simlin.analysis import LinkPolarity, LoopPolarity


class TestLtmReinforcingLoop:
    """Test that reinforcing loops produce positive loop scores."""

    def test_exponential_growth_loop_has_positive_score(self) -> None:
        """Test that a simple exponential growth model produces positive loop scores.

        Model: population -> births -> population (reinforcing)
        births = population * birth_rate
        """
        # Create a project with a reinforcing loop
        project = Project.new(
            name="test_reinforcing",
            sim_start=0.0,
            sim_stop=5.0,
            dt=0.25,
        )

        model = project.main_model

        # Add the reinforcing loop structure using the edit context
        with model.edit() as (_current, patch):
            from simlin.types import Aux, Flow, Stock

            patch.upsert(
                Stock(
                    name="population",
                    initial_equation="100",
                    inflows=["births"],
                    outflows=[],
                )
            )
            patch.upsert(
                Flow(
                    name="births",
                    equation="population * birth_rate",
                )
            )
            patch.upsert(
                Aux(
                    name="birth_rate",
                    equation="0.1",
                )
            )

        # Run simulation with LTM enabled
        run = model.run(analyze_loops=True)

        # Check that we have a reinforcing loop
        loops = run.loops
        assert len(loops) >= 1, "Should have at least one loop"

        r_loops = [lp for lp in loops if lp.polarity == LoopPolarity.REINFORCING]
        assert len(r_loops) >= 1, "Should have at least one reinforcing loop"

        # Get the absolute loop score for the reinforcing loop
        r_loop = r_loops[0]

        # Access the simulation to get the absolute loop score
        sim = model.simulate(enable_ltm=True)
        sim.run_to_end()

        loop_scores = sim.get_loop_score(r_loop.id)

        # Filter out NaN and zero values (initial timesteps and equilibrium)
        valid_scores = [s for s in loop_scores if not math.isnan(s) and s != 0.0]

        assert len(valid_scores) > 0, "Should have some valid loop score values"

        # ALL valid scores for a reinforcing loop should be POSITIVE
        for score in valid_scores:
            assert score > 0.0, (
                f"Reinforcing loop score should be positive, got {score}. "
                f"All scores: {valid_scores}"
            )


class TestLtmBalancingLoop:
    """Test that balancing loops produce negative loop scores."""

    def test_goal_seeking_loop_has_negative_score(self) -> None:
        """Test that a goal-seeking model produces negative loop scores.

        Model: level -> gap -> adjustment -> level (balancing)
        gap = goal - level (negative polarity: level up -> gap down)
        adjustment = gap / adjustment_time
        """
        # Create a project with a balancing loop
        project = Project.new(
            name="test_balancing",
            sim_start=0.0,
            sim_stop=5.0,
            dt=0.25,
        )

        model = project.main_model

        # Add the balancing loop structure
        with model.edit() as (_current, patch):
            from simlin.types import Aux, Flow, Stock

            patch.upsert(
                Aux(
                    name="goal",
                    equation="100",
                )
            )
            patch.upsert(
                Stock(
                    name="level",
                    initial_equation="50",
                    inflows=["adjustment"],
                    outflows=[],
                )
            )
            patch.upsert(
                Aux(
                    name="gap",
                    equation="goal - level",
                )
            )
            patch.upsert(
                Aux(
                    name="adjustment_time",
                    equation="5",
                )
            )
            patch.upsert(
                Flow(
                    name="adjustment",
                    equation="gap / adjustment_time",
                )
            )

        # Run simulation with LTM enabled
        run = model.run(analyze_loops=True)

        # Check that we have a balancing loop
        loops = run.loops
        assert len(loops) >= 1, "Should have at least one loop"

        b_loops = [lp for lp in loops if lp.polarity == LoopPolarity.BALANCING]
        assert len(b_loops) >= 1, "Should have at least one balancing loop"

        # Get the absolute loop score for the balancing loop
        b_loop = b_loops[0]

        # Access the simulation to get the absolute loop score
        sim = model.simulate(enable_ltm=True)
        sim.run_to_end()

        loop_scores = sim.get_loop_score(b_loop.id)

        # Filter out NaN and zero values (initial timesteps and equilibrium)
        valid_scores = [s for s in loop_scores if not math.isnan(s) and s != 0.0]

        assert len(valid_scores) > 0, "Should have some valid loop score values"

        # ALL valid scores for a balancing loop should be NEGATIVE
        for score in valid_scores:
            assert score < 0.0, (
                f"Balancing loop score should be negative, got {score}. All scores: {valid_scores}"
            )


class TestALoopThroughAFunction:
    """A loop through ``SMTH1`` and a parabola, which rises where the run is: the run
    says so, and the equations do not, of one loop by one number."""

    def test_it_is_reinforcing_where_the_parabola_rises(self) -> None:
        project = Project.new(name="module_parabola", sim_start=0.0, sim_stop=8.0, dt=1.0)
        model = project.main_model
        with model.edit() as (_current, patch):
            from simlin.types import Aux, Flow, Stock

            patch.upsert(Stock(name="s", initial_equation="100", inflows=["growth"], outflows=[]))
            patch.upsert(Aux(name="smoothed", equation="SMTH1(s, 3)"))
            patch.upsert(Aux(name="effect", equation="smoothed * (1000 - smoothed) / 100000"))
            patch.upsert(Flow(name="growth", equation="effect"))

        run = model.run(analyze_loops=True)
        of = [[(loop.id, loop.polarity) for loop in loops] for loops in (model.loops, run.loops)]
        assert of == [
            [("u1", LoopPolarity.UNDETERMINED)],
            [("r1", LoopPolarity.REINFORCING)],
        ]


class TestRuntimeLoopsFfiAgreesWithPython:
    """`Run.loops` has the loops of `Sim.get_loops_runtime`, with the share of each
    at every step."""

    def _sign_flipping_logistic(self) -> Project:
        """A logistic loop whose score straddles zero: it is reinforcing while
        `stock < K/2`, and balancing once it saturates."""
        project = Project.new(
            name="logistic_flip",
            sim_start=0.0,
            sim_stop=20.0,
            dt=0.125,
        )
        model = project.main_model
        with model.edit() as (_current, patch):
            from simlin.types import Aux, Flow, Stock

            patch.upsert(Aux(name="r", equation="0.8"))
            patch.upsert(Aux(name="k", equation="1000"))
            patch.upsert(Stock(name="stock", initial_equation="100", inflows=["net"], outflows=[]))
            patch.upsert(Flow(name="net", equation="r * stock * (1 - stock / k)"))
        return project

    def test_run_loops_match_sim_primitive_on_scalar_loop(self) -> None:
        """For a scalar sign-flipping loop, `Run.loops` must report the same
        polarity / confidence / id as the engine primitive it is built on
        (`Sim.get_loops_runtime`); `Run.loops` adds only the behavior series."""
        project = self._sign_flipping_logistic()
        model = project.main_model

        run = model.run(analyze_loops=True)
        assert run.ltm_mode == "exhaustive"

        run_loops = run.loops
        primitive_loops = run._sim.get_loops_runtime()
        assert len(run_loops) == 1, "logistic model has one feedback loop"
        assert len(primitive_loops) == 1, "primitive returns the same single loop"

        run_loop = run_loops[0]
        prim_loop = primitive_loops[0]

        assert run_loop.id == prim_loop.id, (
            "loop id must be stable between Run.loops and the engine primitive "
            f"(run {run_loop.id} vs primitive {prim_loop.id})"
        )
        # Run.loops sources polarity straight from the engine primitive, so the
        # label and confidence must match it exactly.
        assert run_loop.polarity == prim_loop.polarity, (
            "Run.loops polarity must equal the engine primitive's "
            f"({run_loop.polarity} vs {prim_loop.polarity})"
        )
        assert run_loop.polarity_confidence == prim_loop.polarity_confidence
        # ...and unlike the primitive, Run.loops carries the behavior series.
        assert run_loop.behavior_time_series is not None

    def test_run_loops_differs_from_structural(self) -> None:
        """Nothing in the equations settles the loop's sign, and the run says how far
        it was of each."""
        project = self._sign_flipping_logistic()
        model = project.main_model

        structural = model.loops
        assert len(structural) == 1
        assert structural[0].polarity == LoopPolarity.UNDETERMINED
        assert structural[0].polarity_confidence == 0.0

        run = model.run(analyze_loops=True)
        run_loop = run.loops[0]
        assert run_loop.polarity == LoopPolarity.UNDETERMINED
        assert 0.0 < run_loop.polarity_confidence < 1.0, (
            "the sign-straddling loop must reclassify to a strictly intermediate "
            f"confidence, got {run_loop.polarity_confidence}"
        )

    def test_runtime_loops_are_there_without_being_asked_for(self) -> None:
        """A simulation that was not made for its loops has them all the same."""
        project = self._sign_flipping_logistic()
        sim = project.main_model.simulate(enable_ltm=False)
        sim.run_to_end()
        loops = sim.get_loops_runtime()
        assert [loop.polarity for loop in loops] == [LoopPolarity.UNDETERMINED]

    def test_run_loops_of_an_array_are_those_of_the_sim(self) -> None:
        """On a model with arrays too, where a loop is of all elements."""
        import os
        from pathlib import Path

        import simlin

        repo_root = (
            Path(os.environ["SIMLIN_REPO_ROOT"])
            if "SIMLIN_REPO_ROOT" in os.environ
            else Path(__file__).parent.parent.parent.parent
        )
        fixture_path = repo_root / "test" / "arrayed_population_ltm" / "arrayed_population.stmx"
        if not fixture_path.exists():
            import pytest

            pytest.skip(f"arrayed fixture missing at {fixture_path}")

        model = simlin.load(fixture_path)
        run = model.run(analyze_loops=True)

        run_loops = run.loops
        assert run_loops, "arrayed_population should expose runtime loops"

        # The engine all-slots primitive is the source of truth; Run.loops must
        # match it loop-for-loop on polarity / confidence / partition, adding
        # only the behavior series on top.
        primitive_by_id = {lp.id: lp for lp in run._sim.get_loops_runtime()}
        assert primitive_by_id, "engine primitive should return the same loops"

        arrayed_seen = False
        for loop in run_loops:
            assert loop.id in primitive_by_id, (
                f"Run.loops id {loop.id} not present in the engine primitive set"
            )
            prim = primitive_by_id[loop.id]
            assert loop.polarity == prim.polarity, (
                f"Run.loops polarity for {loop.id} must equal the engine all-slots "
                f"classification ({loop.polarity} vs {prim.polarity})"
            )
            assert loop.polarity_confidence == prim.polarity_confidence
            assert loop.partition == prim.partition
            # The behavior series is attached on top of the engine polarity.
            assert loop.behavior_time_series is not None
            if run._sim.get_loop_element_count(loop.id) > 1:
                arrayed_seen = True

        assert arrayed_seen, "expected at least one arrayed (multi-slot) loop"


class TestPolarityEnumsMatchFfi:
    """The Python polarity enums are the C enums, variant for variant.

    Production reconstructs both by calling the Python enum on a raw C
    integer (``LoopPolarity(c_loop.polarity)`` /
    ``LinkPolarity(c_link.polarity)``), so a renumbering on either side
    silently mislabels loops rather than failing. Asserting against
    ``lib.SIMLIN_*`` -- the values cbindgen emitted from the Rust enums --
    makes that a cross-language contract instead of a copy of the Python
    literals. Every variant of both enums is listed.
    """

    def test_loop_polarity_values_match_ffi(self) -> None:
        from simlin._ffi import lib

        assert LoopPolarity.REINFORCING == lib.SIMLIN_LOOP_POLARITY_REINFORCING
        assert LoopPolarity.BALANCING == lib.SIMLIN_LOOP_POLARITY_BALANCING
        assert LoopPolarity.UNDETERMINED == lib.SIMLIN_LOOP_POLARITY_UNDETERMINED
        assert LoopPolarity.MOSTLY_REINFORCING == lib.SIMLIN_LOOP_POLARITY_MOSTLY_REINFORCING
        assert LoopPolarity.MOSTLY_BALANCING == lib.SIMLIN_LOOP_POLARITY_MOSTLY_BALANCING

    def test_link_polarity_values_match_ffi(self) -> None:
        from simlin._ffi import lib

        assert LinkPolarity.POSITIVE == lib.SIMLIN_LINK_POLARITY_POSITIVE
        assert LinkPolarity.NEGATIVE == lib.SIMLIN_LINK_POLARITY_NEGATIVE
        assert LinkPolarity.UNKNOWN == lib.SIMLIN_LINK_POLARITY_UNKNOWN

    def test_polarity_string_representation(self) -> None:
        """Test that polarity string representation is correct."""
        assert str(LoopPolarity.REINFORCING) == "R"
        assert str(LoopPolarity.BALANCING) == "B"
        assert str(LoopPolarity.UNDETERMINED) == "U"
        assert str(LoopPolarity.MOSTLY_REINFORCING) == "Rux"
        assert str(LoopPolarity.MOSTLY_BALANCING) == "Bux"


class TestStructuralPolarityClassification:
    """Test structural polarity classification via the engine.

    These tests verify that the conservative polarity classification works:
    all links must have known polarity for the loop to be classified as
    Reinforcing or Balancing.
    """

    def test_all_known_polarities_reinforcing(self) -> None:
        """Test that a loop with all known positive polarities is Reinforcing.

        Model: population -> births -> population (reinforcing)
        All links have known positive polarity.
        """
        project = Project.new(
            name="test_all_known_reinforcing",
            sim_start=0.0,
            sim_stop=5.0,
            dt=0.25,
        )

        model = project.main_model

        with model.edit() as (_current, patch):
            from simlin.types import Aux, Flow, Stock

            patch.upsert(
                Stock(
                    name="population",
                    initial_equation="100",
                    inflows=["births"],
                    outflows=[],
                )
            )
            patch.upsert(
                Flow(
                    name="births",
                    equation="population * birth_rate",
                )
            )
            patch.upsert(
                Aux(
                    name="birth_rate",
                    equation="0.1",
                )
            )

        run = model.run(analyze_loops=True)
        loops = run.loops

        assert len(loops) >= 1, "Should have at least one loop"
        r_loops = [lp for lp in loops if lp.polarity == LoopPolarity.REINFORCING]
        assert len(r_loops) >= 1, "Simple exponential growth should have a Reinforcing loop"

    def test_all_known_polarities_balancing(self) -> None:
        """Test that a goal-seeking model has a Balancing loop.

        Model: level -> gap -> adjustment -> level (balancing)
        The gap equation (goal - level) introduces negative polarity.
        """
        project = Project.new(
            name="test_all_known_balancing",
            sim_start=0.0,
            sim_stop=5.0,
            dt=0.25,
        )

        model = project.main_model

        with model.edit() as (_current, patch):
            from simlin.types import Aux, Flow, Stock

            patch.upsert(
                Aux(
                    name="goal",
                    equation="100",
                )
            )
            patch.upsert(
                Stock(
                    name="level",
                    initial_equation="50",
                    inflows=["adjustment"],
                    outflows=[],
                )
            )
            patch.upsert(
                Aux(
                    name="gap",
                    equation="goal - level",
                )
            )
            patch.upsert(
                Aux(
                    name="adjustment_time",
                    equation="5",
                )
            )
            patch.upsert(
                Flow(
                    name="adjustment",
                    equation="gap / adjustment_time",
                )
            )

        run = model.run(analyze_loops=True)
        loops = run.loops

        assert len(loops) >= 1, "Should have at least one loop"
        b_loops = [lp for lp in loops if lp.polarity == LoopPolarity.BALANCING]
        assert len(b_loops) >= 1, "Goal-seeking model should have a Balancing loop"


class TestPolarityConfidence:
    """GH #495: every loop carries a `polarity_confidence` ratio in [0, 1]
    threaded from the FFI, and a clean single-signed loop reports 1.0."""

    def _reinforcing_model(self) -> Project:
        project = Project.new(
            name="test_confidence",
            sim_start=0.0,
            sim_stop=5.0,
            dt=0.25,
        )
        model = project.main_model
        with model.edit() as (_current, patch):
            from simlin.types import Aux, Flow, Stock

            patch.upsert(
                Stock(
                    name="population",
                    initial_equation="100",
                    inflows=["births"],
                    outflows=[],
                )
            )
            patch.upsert(Flow(name="births", equation="population * birth_rate"))
            patch.upsert(Aux(name="birth_rate", equation="0.1"))
        return project

    def test_structural_loops_carry_confidence_in_range(self) -> None:
        """Structural `Model.loops` populate `polarity_confidence` in [0, 1];
        a fully-signed loop reports 1.0 (the structural convention)."""
        project = self._reinforcing_model()
        loops = project.main_model.loops
        assert len(loops) >= 1
        for loop in loops:
            assert isinstance(loop.polarity_confidence, float)
            assert 0.0 <= loop.polarity_confidence <= 1.0
        r_loops = [lp for lp in loops if lp.polarity == LoopPolarity.REINFORCING]
        assert len(r_loops) >= 1
        assert r_loops[0].polarity_confidence == 1.0, (
            "a fully-signed reinforcing loop has structural confidence 1.0"
        )

    def test_discovery_loops_carry_confidence_in_range(self) -> None:
        """Behavioral `Run.loops` populate `polarity_confidence` in [0, 1];
        a single-signed reinforcing loop reports full confidence."""
        project = self._reinforcing_model()
        run = project.main_model.run(analyze_loops=True)
        loops = run.loops
        assert len(loops) >= 1
        for loop in loops:
            assert isinstance(loop.polarity_confidence, float)
            assert 0.0 <= loop.polarity_confidence <= 1.0
        r_loops = [lp for lp in loops if lp.polarity == LoopPolarity.REINFORCING]
        assert len(r_loops) >= 1
        assert r_loops[0].polarity_confidence == 1.0, (
            "a single-signed reinforcing loop scores confidence 1.0"
        )
