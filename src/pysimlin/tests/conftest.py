"""Pytest configuration and shared fixtures."""

import os
from pathlib import Path

import pytest

from simlin import Aux, Project


def get_repo_root() -> Path:
    """Get the simlin repo root directory.

    Uses SIMLIN_REPO_ROOT env var if set (for CI), otherwise walks up from
    this file to find the repo root.
    """
    if env_root := os.environ.get("SIMLIN_REPO_ROOT"):
        return Path(env_root)
    # Path from tests/conftest.py to simlin repo root is 4 levels up
    return Path(__file__).parent.parent.parent.parent


@pytest.fixture
def fixtures_dir() -> Path:
    """Return the path to the test fixtures directory."""
    return Path(__file__).parent / "fixtures"


@pytest.fixture
def xmile_model_path(fixtures_dir: Path) -> Path:
    """Return path to a test XMILE model."""
    return fixtures_dir / "eval_order.stmx"


@pytest.fixture
def mdl_model_path(fixtures_dir: Path) -> Path:
    """Return path to a test MDL model."""
    return fixtures_dir / "teacup.mdl"


@pytest.fixture
def xmile_model_data(xmile_model_path: Path) -> bytes:
    """Load XMILE model data."""
    return xmile_model_path.read_bytes()


@pytest.fixture
def mdl_model_data(mdl_model_path: Path) -> bytes:
    """Load MDL model data."""
    return mdl_model_path.read_bytes()


@pytest.fixture
def json_model_path(fixtures_dir: Path) -> Path:
    """Return path to a test JSON model."""
    return fixtures_dir / "simple.json"


@pytest.fixture
def json_model_data(json_model_path: Path) -> bytes:
    """Load JSON model data."""
    return json_model_path.read_bytes()


@pytest.fixture
def teacup_stmx_path(fixtures_dir: Path) -> Path:
    """Return path to teacup STMX model."""
    return fixtures_dir / "teacup.stmx"


@pytest.fixture
def teacup_xmile_path(fixtures_dir: Path) -> Path:
    """Return path to teacup XMILE model."""
    return fixtures_dir / "teacup.xmile"


@pytest.fixture
def logistic_growth_json_path() -> Path:
    """Return path to logistic growth JSON model."""
    return Path(__file__).parent / "logistic-growth.sd.json"


@pytest.fixture
def logistic_growth_ltm_path() -> Path:
    """Return path to the small logistic-growth LTM model (XMILE)."""
    return get_repo_root() / "test" / "logistic_growth_ltm" / "logistic_growth.stmx"


@pytest.fixture
def subscripted_model_path() -> Path:
    """Return path to a model with subscripted (arrayed) variables."""
    # This model has flows with apply-to-all equations
    return (
        get_repo_root()
        / "test"
        / "test-models"
        / "tests"
        / "subscript_multiples"
        / "test_multiple_subscripts.stmx"
    )


@pytest.fixture
def cross_element_ltm_path() -> Path:
    """Return path to a model whose arrayed variables use per-element equations."""
    return get_repo_root() / "test" / "cross_element_ltm" / "cross_element.stmx"


@pytest.fixture
def arrayed_population_ltm_path() -> Path:
    """Return path to the arrayed (apply-to-all) population LTM model."""
    return get_repo_root() / "test" / "arrayed_population_ltm" / "arrayed_population.stmx"


@pytest.fixture
def modules_model_path() -> Path:
    """Return path to a multi-model project wired together with modules."""
    return get_repo_root() / "test" / "modules_hares_and_foxes" / "modules_hares_and_foxes.stmx"


@pytest.fixture
def conveyor_model_path() -> Path:
    """Return path to a minimal XMILE conveyor model."""
    return get_repo_root() / "test" / "conveyors" / "minimal_conveyor.xmile"


@pytest.fixture
def covid_conveyor_model_path() -> Path:
    """Return path to a real Stella model with leak and spreadflow flows."""
    return get_repo_root() / "test" / "conveyors" / "covid19_severity.stmx"


# A file that an edit makes a save write anew: its macro is one expression, and
# one that has variables is written as a model is.
WITH_A_MACRO = """<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
<macro name="twice"><parm>x</parm><eqn>x * 2</eqn></macro>
<sim_specs><start>0</start><stop>5</stop><dt>1</dt></sim_specs>
<model><variables><aux name="a"><eqn>twice(4)</eqn></aux></variables>
</model>
</xmile>
"""


def give_the_macro_a_variable(project: Project) -> None:
    with project.get_model("twice").edit() as (_, patch):
        patch.upsert(Aux(name="more", equation="x"))
