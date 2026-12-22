"""A model file is opened with a word about what the model does not keep of it."""

from __future__ import annotations

import warnings
from typing import TYPE_CHECKING

import pytest

import simlin
from simlin import Project

if TYPE_CHECKING:
    from collections.abc import Callable
    from pathlib import Path

XMILE = """<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<header><name>t</name><vendor>v</vendor><product version="1">p</product></header>
<sim_specs method="{method}"><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
<model><variables><aux name="a"><eqn>1</eqn></aux></variables>
<views><view><aux x="1" y="1" name="a"/>{drawn}</view></views></model></xmile>
"""

MDL = (
    "a = 1 ~~|\nINITIAL TIME = 0 ~~|\nFINAL TIME = 1 ~~|\nTIME STEP = {step} ~~|\n"
    "SAVEPER = TIME STEP ~~|\n"
)

OPENERS: list[Callable[[Path], object]] = [
    simlin.load,
    lambda path: simlin.open(path, watch=False),
    lambda path: Project.open(path, watch=False),
]


@pytest.mark.parametrize("opener", OPENERS, ids=["load", "open", "Project.open"])
def test_a_file_the_model_does_not_keep_all_of_warns_the_caller(
    opener: Callable[[Path], object], tmp_path: Path
) -> None:
    """A model that is saved into its file keeps what it does not read, so it is
    told only of what it runs otherwise than; one that is only loaded is told of
    both, since whatever it is saved as is without the rest."""
    path = tmp_path / "model.stmx"
    path.write_text(XMILE.format(method="gear", drawn="<text_box>note</text_box>"))
    with pytest.warns(RuntimeWarning) as caught:
        opener(path)
    of_the_run = (
        "simlin: model.stmx: 1 integration method in the file is not one Simlin has, so the "
        "model runs by Euler's method: 'gear'"
    )
    left_out = ". 1 text box in this file is not kept" if opener is simlin.load else ""
    assert [str(warning.message) for warning in caught] == [of_the_run + left_out]
    assert caught[0].filename == __file__

    vensim = tmp_path / "model.mdl"
    vensim.write_text(MDL.format(step="a / RANDOM 0 1()"))
    with pytest.warns(RuntimeWarning, match="1 control equation in the model is not kept"):
        opener(vensim)


@pytest.mark.parametrize("opener", OPENERS, ids=["load", "open", "Project.open"])
def test_a_file_the_model_keeps_all_of_opens_quietly(
    opener: Callable[[Path], object], tmp_path: Path
) -> None:
    path = tmp_path / "model.stmx"
    path.write_text(XMILE.format(method="rk4", drawn=""))
    vensim = tmp_path / "model.mdl"
    vensim.write_text(MDL.format(step="1"))
    saved = tmp_path / "model.sd.json"
    simlin.load(path).project.save_as(saved)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        for file in (path, vensim, saved):
            opener(file)


def test_a_reload_does_not_say_it_again(tmp_path: Path) -> None:
    path = tmp_path / "model.stmx"
    path.write_text(XMILE.format(method="gear", drawn=""))
    with pytest.warns(RuntimeWarning, match="gear"):
        project = Project.open(path, watch=False)
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        project.reload()


def test_a_copy_in_another_format_says_what_it_leaves_behind(tmp_path: Path) -> None:
    path = tmp_path / "model.stmx"
    path.write_text(XMILE.format(method="rk4", drawn="<text_box>note</text_box>"))
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        project = Project.open(path, watch=False)
        # A copy of the file is the file.
        project.save_as(tmp_path / "copy.stmx")
        assert (tmp_path / "copy.stmx").read_bytes() == path.read_bytes()
    with pytest.warns(RuntimeWarning) as caught:
        project.save_as(tmp_path / "copy.sd.json")
    assert [str(warning.message) for warning in caught] == [
        "simlin: copy.stmx: 1 text box in this file is not kept"
    ]
    assert caught[0].filename == __file__
    # It is told once: what is saved from there on holds no more than the model.
    with warnings.catch_warnings():
        warnings.simplefilter("error")
        project.save_as(tmp_path / "copy.pb")
