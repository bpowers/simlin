"""What a run says of its analysis, and its links.

``Run.ltm_mode`` / ``Sim.get_ltm_mode()`` say whether loops were asked for and have
scores; the loops can be asked for either way. A link through a macro is one link,
from what goes in to the variable the macro is of.
"""

from __future__ import annotations

import warnings
from typing import TYPE_CHECKING

import pytest

import simlin
from simlin import LtmMode

if TYPE_CHECKING:
    from pathlib import Path


@pytest.fixture
def logistic_model(logistic_growth_ltm_path: Path) -> simlin.Model:
    """Load the small logistic-growth LTM model (a real XMILE fixture)."""
    return simlin.load(logistic_growth_ltm_path)


def _smooth_feedback_model() -> simlin.Model:
    """Build a model with a SMTH1 macro inside a feedback loop.

    Mirrors the engine's `smooth_polarity` fixture: a stock `level` is driven
    by an `adjustment` flow that closes a balancing loop through a smoothed
    reading of the stock. SMTH1 expands to a stdlib module, so the causal graph
    gains a synthetic `$:smoothed_level:0:smth1`-style module node (with `:` the
    reserved U+205A separator) and a synthetic arg helper.
    """
    project = simlin.Project.new(name="smooth_feedback", sim_start=0.0, sim_stop=10.0, dt=1.0)
    model = project.main_model
    with model.edit() as (_current, patch):
        from simlin.types import Aux, Flow, Stock

        patch.upsert(Aux(name="goal", equation="100"))
        patch.upsert(
            Stock(name="level", initial_equation="50", inflows=["adjustment"], outflows=[])
        )
        patch.upsert(Aux(name="smoothed_level", equation="SMTH1(level, 3)"))
        patch.upsert(Aux(name="gap", equation="goal - smoothed_level"))
        patch.upsert(Flow(name="adjustment", equation="gap / 5"))
    return model


def _large_scc_model(total_nodes: int) -> simlin.Model:
    """Build a single-SCC chain of `total_nodes` variables.

    A stock closes a chain of auxes through a flow: one loop through
    `total_nodes` variables.
    """
    assert total_nodes >= 3
    aux_count = total_nodes - 2
    project = simlin.Project.new(name="large_scc", sim_start=0.0, sim_stop=3.0, dt=1.0)
    model = project.main_model
    with model.edit() as (_current, patch):
        from simlin.types import Aux, Flow, Stock

        for i in range(aux_count):
            equation = "cap_stock" if i + 1 == aux_count else f"aux_{i + 1}"
            patch.upsert(Aux(name=f"aux_{i}", equation=equation))
        patch.upsert(Flow(name="cap_flow", equation="aux_0"))
        patch.upsert(
            Stock(name="cap_stock", initial_equation="0", inflows=["cap_flow"], outflows=[])
        )
    return model


class TestLtmMode:
    """Run.ltm_mode / Sim.get_ltm_mode() say whether loops were asked for."""

    def test_exhaustive_on_logistic_growth(self, logistic_model: simlin.Model) -> None:
        """A run that was asked for its loops says so."""
        run = logistic_model.run(analyze_loops=True)
        assert run.ltm_mode == "exhaustive"

    def test_sim_get_ltm_mode_returns_enum(self, logistic_model: simlin.Model) -> None:
        with logistic_model.simulate(enable_ltm=True) as sim:
            assert sim.get_ltm_mode() is LtmMode.EXHAUSTIVE

    def test_disabled_when_loops_not_analyzed(self, logistic_model: simlin.Model) -> None:
        """Without LTM the mode is `disabled`, distinguishing it from an empty
        loop set."""
        run = logistic_model.run(analyze_loops=False)
        assert run.ltm_mode == "disabled"

    def test_sim_disabled_without_ltm(self, logistic_model: simlin.Model) -> None:
        with logistic_model.simulate(enable_ltm=False) as sim:
            assert sim.get_ltm_mode() is LtmMode.DISABLED

    def test_a_long_loop_is_no_other_mode(self) -> None:
        """A loop through many variables is found like any other."""
        model = _large_scc_model(80)
        run = model.run(analyze_loops=True)
        assert run.ltm_mode == "exhaustive"
        assert run.loops_complete
        assert [len(loop) for loop in run.loops] == [80]

    def test_loops_can_be_asked_for_whether_or_not_they_were(
        self, logistic_model: simlin.Model
    ) -> None:
        asked = logistic_model.run(analyze_loops=True)
        not_asked = logistic_model.run(analyze_loops=False)
        assert [loop.id for loop in asked.loops] == ["b1", "r1"]
        for a, b in zip(asked.loops, not_asked.loops, strict=True):
            assert (a.id, a.polarity) == (b.id, b.polarity)
            assert a.behavior_time_series is not None
            assert (a.behavior_time_series == b.behavior_time_series).all()
        assert asked.dominant_periods == not_asked.dominant_periods != ()


class TestLinksThroughMacros:
    """A link through a macro is one link, whatever is asked for."""

    @staticmethod
    def _is_synthetic(name: str) -> bool:
        # Real model variables never start with `$`; every macro/module/LTM
        # internal carries the reserved synthetic prefix (`$` + U+205A).
        return name.startswith("$")

    def test_default_view_hides_synthetic_nodes(self) -> None:
        model = _smooth_feedback_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            links = sim.get_links()  # include_internal defaults to False

        for link in links:
            assert not self._is_synthetic(link.from_var), (
                f"collapsed view leaked synthetic source {link.from_var!r}"
            )
            assert not self._is_synthetic(link.to_var), (
                f"collapsed view leaked synthetic target {link.to_var!r}"
            )

    def test_collapse_preserves_through_edge(self) -> None:
        """The chain `level -> <synthetic smth1 module> -> smoothed_level`
        collapses to one composite edge `level -> smoothed_level` -- the macro's
        contribution is preserved, not deleted (LTM ref 6.4)."""
        model = _smooth_feedback_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            collapsed = sim.get_links()

        edges = {(lk.from_var, lk.to_var) for lk in collapsed}
        assert ("level", "smoothed_level") in edges, (
            f"composite level -> smoothed_level edge missing; got {sorted(edges)}"
        )

    def test_include_internal_has_no_effect(self) -> None:
        """What a macro is made of inside is nobody's variable."""
        model = _smooth_feedback_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            both = [sim.get_links(include_internal=internal) for internal in (False, True)]

        edges = [[(lk.from_var, lk.to_var) for lk in links] for links in both]
        assert edges[0] == edges[1]

    def test_collapsed_composite_carries_score(self) -> None:
        """The collapsed edge through the macro carries a composite score
        series (the product of its links' scores), not a dropped/None score."""
        model = _smooth_feedback_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            collapsed = sim.get_links()

        through = next(
            lk for lk in collapsed if (lk.from_var, lk.to_var) == ("level", "smoothed_level")
        )
        assert through.score is not None
        assert len(through.score) > 0


def _predator_prey_model() -> simlin.Model:
    """A Lotka-Volterra model whose stocks each have two scored inflows/outflows.

    Each stock (`prey`, `pred`) is fed by two links inside feedback loops, so
    the relative link score (per-target normalization) is exercised with more
    than one scored input per target.
    """
    project = simlin.Project.new(name="predator_prey", sim_start=0.0, sim_stop=5.0, dt=1.0)
    model = project.main_model
    with model.edit() as (_current, patch):
        from simlin.types import Flow, Stock

        patch.upsert(
            Stock(
                name="prey",
                initial_equation="100",
                inflows=["births"],
                outflows=["deaths"],
            )
        )
        patch.upsert(
            Stock(
                name="pred",
                initial_equation="20",
                inflows=["pred_births"],
                outflows=["pred_deaths"],
            )
        )
        patch.upsert(Flow(name="births", equation="prey * 0.5"))
        patch.upsert(Flow(name="deaths", equation="prey * pred * 0.01"))
        patch.upsert(Flow(name="pred_births", equation="prey * pred * 0.005"))
        patch.upsert(Flow(name="pred_deaths", equation="pred * 0.3"))
    return model


class TestScoredInputCount:
    """GH #998 (surface 2): each link reports the size of its relative-score
    normalization group, and links_by_target returns grouped (per-target)
    rankings so cross-group comparison is a deliberate act."""

    def test_scored_input_count_matches_group_size(self) -> None:
        model = _predator_prey_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            links = sim.get_links()

        # Recount scored links per target independently and check the field.
        scored_per_target: dict[str, int] = {}
        for lk in links:
            if lk.has_score():
                scored_per_target[lk.to_var] = scored_per_target.get(lk.to_var, 0) + 1

        saw_group_of_one = False
        saw_group_of_two = False
        for lk in links:
            if lk.has_score():
                expected = scored_per_target[lk.to_var]
                assert lk.scored_input_count == expected, (
                    f"{lk.from_var} -> {lk.to_var}: scored_input_count "
                    f"{lk.scored_input_count} != recounted group size {expected}"
                )
                if expected == 1:
                    saw_group_of_one = True
                    # The +/-1-by-construction signature of a group of one.
                    import numpy as np

                    rel = lk.relative_score
                    assert rel is not None
                    finite = rel[~np.isnan(rel)]
                    assert np.all(
                        (np.abs(finite) < 1e-12) | (np.abs(np.abs(finite) - 1.0) < 1e-12)
                    ), f"group-of-one link must read 0 or +/-1, got {finite[:5]}"
                elif expected == 2:
                    saw_group_of_two = True
            else:
                assert lk.scored_input_count == 0, (
                    f"unscored {lk.from_var} -> {lk.to_var} must report 0"
                )
        # The fixture must exercise both group sizes (prey/pred stocks have
        # two scored inputs; the flow targets have one).
        assert saw_group_of_one
        assert saw_group_of_two

    def test_links_by_target_groups_and_ranks(self) -> None:
        from simlin import links_by_target

        model = _predator_prey_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            links = sim.get_links()

        grouped = links_by_target(links)
        # Every link lands in exactly one group, keyed by its target.
        assert sum(len(g) for g in grouped.values()) == len(links)
        for target, group in grouped.items():
            assert all(lk.to_var == target for lk in group)
            # Ranked by |average_relative_score| descending, unscored last.
            keys = []
            for lk in group:
                avg = lk.average_relative_score()
                import numpy as np

                keys.append(-1.0 if avg is None or np.isnan(avg) else abs(avg))
            assert keys == sorted(keys, reverse=True), (
                f"group {target!r} must be sorted by |avg rel score| desc: {keys}"
            )


class TestRelativeLinkScore:
    """get_links() exposes the relative link score (GH #652): a per-target
    normalized, cross-target-comparable importance series alongside the raw
    score."""

    def test_relative_score_roundtrips_and_is_bounded(self) -> None:
        model = _predator_prey_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            links = sim.get_links()

        scored = [lk for lk in links if lk.has_score()]
        assert scored, "the predator-prey model must produce scored links"

        import numpy as np

        for lk in scored:
            # A scored link always carries a relative-score series of the same
            # shape as its raw score.
            assert lk.relative_score is not None, (
                f"{lk.from_var} -> {lk.to_var} has a raw score but no relative score"
            )
            assert lk.relative_score.shape == lk.score.shape  # type: ignore[union-attr]
            finite = lk.relative_score[~np.isnan(lk.relative_score)]
            assert np.all(np.abs(finite) <= 1.0 + 1e-9), (
                f"{lk.from_var} -> {lk.to_var} relative score out of [-1, 1]"
            )
            # average_relative_score reduces the same series.
            avg = lk.average_relative_score()
            assert avg is not None

        # An unscored link (a structural edge with no LTM column, e.g. a
        # self-referential or out-of-loop edge) has neither series.
        for lk in links:
            if lk.score is None:
                assert lk.relative_score is None

    def test_relative_normalizes_per_target(self) -> None:
        """At each step, the relative magnitudes of a target's scored inputs
        sum to 1 (when the target moves) or 0 (when it is frozen)."""
        import numpy as np

        model = _predator_prey_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            links = sim.get_links()

        by_target: dict[str, list[np.ndarray]] = {}
        for lk in links:
            if lk.relative_score is None:
                continue
            by_target.setdefault(lk.to_var, []).append(lk.relative_score)

        assert by_target, "expected at least one target with scored inputs"
        for target, series_list in by_target.items():
            stacked = np.vstack([np.abs(s) for s in series_list])
            sums = np.nansum(stacked, axis=0)
            for t, total in enumerate(sums):
                assert abs(total) < 1e-9 or abs(total - 1.0) < 1e-9, (
                    f"target {target!r} step {t}: |relative| sum = {total}, expected 0 or 1"
                )

    def test_relative_ranking_beats_raw_for_cross_target_comparison(self) -> None:
        """Ranking links by mean |relative| yields a different (correct) order
        than ranking by mean |raw|, because raw scores are incomparable across
        targets (some exceed 1)."""
        model = _predator_prey_model()
        with model.simulate(enable_ltm=True) as sim:
            sim.run_to_end()
            links = [lk for lk in sim.get_links() if lk.has_score()]

        # Raw scores are not bounded by 1: at least one exceeds it, proving the
        # cross-target incomparability the relative score fixes.
        max_raw = max(abs(lk.max_score() or 0.0) for lk in links)
        assert max_raw > 1.0

        # Relative scores are all bounded, so they are comparable across
        # targets.  Ranking by relative is therefore meaningful; ranking by raw
        # is not.  Confirm the two orderings differ (the degeneracy is real).
        raw_order = sorted(links, key=lambda lk: abs(lk.average_score() or 0.0), reverse=True)
        rel_order = sorted(
            links,
            key=lambda lk: abs(lk.average_relative_score() or 0.0),
            reverse=True,
        )
        raw_keys = [(lk.from_var, lk.to_var) for lk in raw_order]
        rel_keys = [(lk.from_var, lk.to_var) for lk in rel_order]
        assert raw_keys != rel_keys, "raw and relative rankings should differ on this model"


class TestRun:
    """Model.run() says what is wrong, and nothing where nothing is."""

    def test_run_raises_what_simulate_raises(
        self, logistic_model: simlin.Model, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """There is no second try: a model that cannot run raises."""
        from simlin.errors import SimlinRuntimeError

        def always_failing_simulate(
            self: simlin.Model,
            overrides: dict[str, float] | None = None,
            enable_ltm: bool = False,
        ) -> simlin.Sim:
            raise SimlinRuntimeError("model is broken")

        monkeypatch.setattr(simlin.Model, "simulate", always_failing_simulate)

        with pytest.raises(SimlinRuntimeError, match="model is broken"):
            logistic_model.run(analyze_loops=True)

    def test_run_does_not_warn(self, logistic_model: simlin.Model) -> None:
        import warnings as warnings_module

        with warnings_module.catch_warnings():
            warnings_module.simplefilter("error")  # any warning -> test failure
            run = logistic_model.run(analyze_loops=True)
        assert run.ltm_mode == "exhaustive"

    def test_run_does_not_warn_when_loops_disabled(self) -> None:
        import warnings as warnings_module

        model = _large_scc_model(51)
        with warnings_module.catch_warnings():
            warnings_module.simplefilter("error")
            run = model.run(analyze_loops=False)
        assert run.ltm_mode == "disabled"

    def test_run_rejects_removed_time_range_params(self, logistic_model: simlin.Model) -> None:
        """run() no longer accepts time_range/dt: they were silently ignored
        (accepted but never applied), which is worse than a loud TypeError.
        Use project.set_sim_specs() to change simulation time bounds."""
        with pytest.raises(TypeError):
            logistic_model.run(time_range=(0.0, 5.0))  # type: ignore[call-arg]
        with pytest.raises(TypeError):
            logistic_model.run(dt=0.5)  # type: ignore[call-arg]


class TestDiagnosticsOfLoops:
    """That loops were asked for adds nothing to what is wrong with a model whose
    loops have scores, and says of a model with a conveyor that its have none."""

    def test_a_long_loop_is_nothing_to_report(self) -> None:
        model = _large_scc_model(51)
        project = model.project
        assert project is not None
        model.run(analyze_loops=True)
        assert project.get_errors() == []

    def test_a_conveyors_loops_have_no_scores(self, logistic_growth_ltm_path: Path) -> None:
        corpus = logistic_growth_ltm_path.parents[1]
        model = simlin.load(corpus / "conveyors" / "minimal_conveyor.xmile")
        project = model.project
        assert project is not None

        def degraded() -> list[simlin.ErrorDetail]:
            return [d for d in project.get_errors() if "is degraded" in (d.message or "")]

        run = model.run(analyze_loops=False)
        assert degraded() == []
        run = model.run(analyze_loops=True)
        assert [d.severity for d in degraded()] == [simlin.ErrorSeverity.WARNING]
        assert run.ltm_mode == "disabled"
        assert (run.loops, run.dominant_periods, run.loops_complete) == ((), (), False)


def _rk4_feedback_model() -> simlin.Model:
    """Build a single-stock feedback-loop model that uses RK4 integration."""
    project = simlin.Project.new(name="rk4_feedback", sim_start=0.0, sim_stop=10.0, dt=1.0)
    project.set_sim_specs(sim_method="rk4")
    model = project.main_model
    with model.edit() as (_current, patch):
        from simlin.types import Aux, Flow, Stock

        patch.upsert(Aux(name="birth_rate", equation="0.02"))
        patch.upsert(
            Stock(name="population", initial_equation="100", inflows=["births"], outflows=[])
        )
        patch.upsert(Flow(name="births", equation="population * birth_rate"))
    return model


class TestLtmUnderRk4:
    """LTM runs under RK4 like under Euler: the scores are dt-step ratios
    reported at the saved steps (the engine's `ltm_integration_method` tests
    pin them equal to Euler's for a flow proportional to its stock, as this
    one is), so `run()` does not warn, and the project reports no errors
    afterwards (GH #466).
    """

    def test_rk4_run_analyzes_loops_without_warning(self) -> None:
        model = _rk4_feedback_model()
        project = model.project
        assert project is not None
        assert project.get_errors() == []

        with warnings.catch_warnings():
            warnings.simplefilter("error")
            run = model.run()
        assert not run.results.empty
        assert run.ltm_mode == "exhaustive"
        assert [loop.id for loop in run.loops] == ["r1"], "the births loop is scored"

        assert project.get_errors() == []

    def test_rk4_run_then_check_reports_no_errors(self) -> None:
        model = _rk4_feedback_model()

        with warnings.catch_warnings():
            warnings.simplefilter("error")
            model.run()

        issues = model.check()
        error_issues = [i for i in issues if i.severity == "error"]
        assert error_issues == [], (
            f"check() must report no error-severity issues on a fine RK4 model "
            f"after an LTM run; got {error_issues}"
        )
