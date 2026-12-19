"""The polarity of a loop through an input of a function that has stocks inside.

A loop through what goes into a delay is of a sign that the equations settle. One
through the delay's time goes by ``stock / (delay_time / 3)``, which falls as the
time grows only while the stock inside is above zero: a run shows that, and no
equation says it.
"""

from __future__ import annotations

import simlin
from simlin import LoopPolarity
from simlin.types import Aux, Flow, Stock


def _delay_time_loop_model(flow_equation: str) -> simlin.Model:
    """``s -> tau -> module -> f -> s`` with the module's delay time closing
    the loop."""
    project = simlin.Project.new(name="delay_port", sim_start=0.0, sim_stop=30.0, dt=0.5)
    model = project.main_model
    with model.edit() as (_current, patch):
        patch.upsert(Stock(name="s", initial_equation="50", inflows=["f"], outflows=[]))
        patch.upsert(Aux(name="tau", equation="2 + 0.02 * s"))
        patch.upsert(Aux(name="inp", equation="10"))
        patch.upsert(Flow(name="f", equation=flow_equation))
    return model


class TestModuleInputPortPolarity:
    def test_a_delay_time_loop_is_balancing_in_a_run(self) -> None:
        model = _delay_time_loop_model("DELAY3(inp, tau)")
        structural = model.loops
        assert len(structural) == 1
        # What a longer delay does depends on whether what goes in is above zero, and
        # nothing in the equations says that a stock inside the delay is.
        assert structural[0].id == "u1"
        assert structural[0].polarity == LoopPolarity.UNDETERMINED
        assert structural[0].polarity_confidence == 0.0

        run = model.run(analyze_loops=True)
        assert run.ltm_mode == "exhaustive"
        assert len(run.loops) == 1
        assert run.loops[0].id == "b1"
        assert run.loops[0].polarity == LoopPolarity.BALANCING

    def test_smth1_input_port_loop_stays_reinforcing(self) -> None:
        project = simlin.Project.new(name="smth_input", sim_start=0.0, sim_stop=30.0, dt=0.5)
        model = project.main_model
        with model.edit() as (_current, patch):
            patch.upsert(Stock(name="s", initial_equation="50", inflows=["f"], outflows=[]))
            patch.upsert(Flow(name="f", equation="SMTH1(0.1 * s, 4)"))
        structural = model.loops
        assert [(lp.id, lp.polarity) for lp in structural] == [("r1", LoopPolarity.REINFORCING)]
        run = model.run(analyze_loops=True)
        assert [(lp.id, lp.polarity) for lp in run.loops] == [("r1", LoopPolarity.REINFORCING)]
