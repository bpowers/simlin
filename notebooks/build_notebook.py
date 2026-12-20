#!/usr/bin/env python3
"""Build the C-LEARN LTM experience notebook.

Constructs notebooks/clearn_ltm_experience.ipynb cell-by-cell via nbformat,
then executes it (populating outputs) with nbclient. The executed .ipynb and
its HTML render are generated artifacts (gitignored); this script is the
source of truth, so the notebook can be regenerated against any engine build.

Run from the pysimlin venv, synced with the `notebooks` extra
(`cd src/pysimlin && uv sync --extra dev --extra notebooks`):

    src/pysimlin/.venv/bin/python notebooks/build_notebook.py
    src/pysimlin/.venv/bin/jupyter nbconvert --to html notebooks/clearn_ltm_experience.ipynb
"""

from pathlib import Path

import nbformat as nbf

NOTEBOOKS_DIR = Path(__file__).resolve().parent

nb = nbf.v4.new_notebook()
nb.metadata["kernelspec"] = {
    "display_name": "Python 3",
    "language": "python",
    "name": "python3",
}

cells = []


def md(source: str) -> None:
    cells.append(nbf.v4.new_markdown_cell(source.strip()))


def code(source: str) -> None:
    cells.append(nbf.v4.new_code_cell(source.strip()))


# ============================================================================
# Title and introduction
# ============================================================================

md("""
# Loops That Matter on C-LEARN

**Feedback-loop dominance analysis of Climate Interactive's C-LEARN climate model, through `pysimlin`.**

[C-LEARN](https://www.climateinteractive.org/) (v77, 2010) is the simulation core that became
C-ROADS: a globally-aggregated climate-policy model built in Vensim. It couples a carbon cycle, an
energy-balance temperature model, other greenhouse gases, permafrost feedbacks, and sea-level rise
to regional emissions-policy levers, and it runs from 1850 to 2100. Importantly for us, it is a
*real* practitioner model: 911 variables, two dozen stocks, arrayed equations, Vensim macros,
lookup tables -- all the things that make production models hard for analysis tooling.

**Loops That Matter** (LTM; Schoenberg, Davidsen & Eberlein 2020; Eberlein & Schoenberg 2020;
Schoenberg, Hayward & Eberlein 2023) is a method for *loop dominance analysis*: it measures, at
every instant of a simulation, how much each feedback loop contributes to the model's behavior.
Where a modeler's intuition says "warming is accelerating because the carbon sinks are weakening",
LTM aims to make that statement quantitative and checkable.

This notebook follows the path a practitioner would actually take:

1. **Load and explore** the model: structure, diagram, baseline behavior.
2. **Discover** the feedback loops that drive that behavior (`model.analyze()`).
3. **Name and track** the nine textbook climate feedback loops, and watch dominance shift
   from the planet's balancing machinery to the reinforcing carbon-climate feedbacks over the
   21st century.
4. **Interrogate the jagged parts** of that story -- the dominance chart has abrupt transitions,
   and we run them to ground: are they sampling artifacts, model structure, or an LTM bug?
5. **Test dominance against leverage** with a counterfactual run -- and find the two are very
   different things, exactly as the LTM papers warn.
6. Close with **what to take from it** to a model of your own.
""")

# ============================================================================
# 1. Loading C-LEARN
# ============================================================================

md("""
## 1. Loading C-LEARN

`simlin.load` reads the original 53,000-line Vensim `.mdl` directly -- no conversion step.
""")

code("""
import warnings
from pathlib import Path

import matplotlib.pyplot as plt
import numpy as np
import pandas as pd

import simlin

plt.rcParams["figure.figsize"] = (9.5, 4.5)
plt.rcParams["axes.grid"] = True
plt.rcParams["grid.alpha"] = 0.3

REPO = Path.cwd().parent if Path.cwd().name == "notebooks" else Path.cwd()
MDL = REPO / "test" / "xmutil_test_models" / "C-LEARN v77 for Vensim.mdl"

model = simlin.load(MDL)
model
""")

code("""
from simlin import VARTYPE_AUX, VARTYPE_FLOW, VARTYPE_STOCK

stocks = model.get_var_names(VARTYPE_STOCK)
flows = model.get_var_names(VARTYPE_FLOW)
auxes = model.get_var_names(VARTYPE_AUX)

print(f"variables: {len(model.get_var_names())} total "
      f"({len(stocks)} stocks, {len(flows)} flows, {len(auxes)} auxiliaries)")
print(f"time: {model.time_spec.start:.0f} to {model.time_spec.stop:.0f} "
      f"(dt={model.time_spec.dt}, save every 1 {model.time_spec.units})")
print("\\nstocks:")
for s in stocks:
    print(f"  {s}")
""")

md("""
The stocks tell you what kind of model this is. The physical climate core is the handful that
matter for this analysis:

* **carbon cycle**: `c_in_atmosphere`, `c_in_biomass`, `c_in_humus`, `c_in_mixed_ocean` plus a
  4-layer deep ocean -- carbon moving between air, plants, soil, and sea;
* **energy balance**: `heat_in_atmosphere_and_upper_ocean` and `heat_in_deep_ocean` -- the
  planet's heat content, which (divided by heat capacity) is the temperature anomaly;
* the rest are bookkeeping for the other greenhouse gases (CH4, N2O, the HFC/PFC/SF6 families),
  sea-level rise, and cumulative-emissions accounting.

Equations read back as authored. Three from the core:
""")

code("""
for name in ["atm_conc_co2", "temperature_change_from_preindustrial", "flux_atm_to_ocean"]:
    print(model.explain(name))
    print()
""")

# ============================================================================
# 2. The model diagram
# ============================================================================

md("""
## 2. The model diagram

The Vensim sketch comes through the importer as one tall canvas of sector views.
`project.render_png` renders it, and the view metadata (group names with bounding boxes) lets us
crop out the two sectors this notebook is about -- the **carbon cycle** and the **climate**
(energy balance) -- rather than hardcoding pixel offsets.
""")

code("""
import io
import json
import re

from IPython.display import Image, display
from PIL import Image as PILImage

project_json = json.loads(model.project.serialize_json().decode("utf-8"))
view = project_json["models"][0]["views"][0]
groups = {e["name"]: e for e in view["elements"] if e.get("type") == "group"}

# The SVG render declares the exact model-coordinate viewBox (content bounds
# plus padding); use it to map sector-group coordinates onto canvas pixels.
svg_head = model.project.render_svg("main")[:600].decode("utf-8")
vb_left, vb_top, vb_w, vb_h = map(
    float, re.search(r'viewBox="(-?[\\d.]+) (-?[\\d.]+) ([\\d.]+) ([\\d.]+)"', svg_head).groups()
)

RENDER_W = 2000
png = model.project.render_png("main", width=RENDER_W)
PILImage.MAX_IMAGE_PIXELS = None  # one tall trusted canvas, not a decompression bomb
canvas = PILImage.open(io.BytesIO(png))
scale = canvas.width / vb_w
print(f"rendered canvas: {canvas.width} x {canvas.height} px, {len(groups)} sector views; "
      "showing two:")


def show_sector(name: str, pad: float = 25.0) -> None:
    g = groups[name]
    box = (
        int((g["x"] - pad - vb_left) * scale),
        int((g["y"] - pad - vb_top) * scale),
        int((g["x"] + g["width"] + pad - vb_left) * scale),
        int((g["y"] + g["height"] + pad - vb_top) * scale),
    )
    crop = canvas.crop(box)
    buf = io.BytesIO()
    crop.save(buf, format="PNG")
    print(f"\\n{name}:")
    display(Image(data=buf.getvalue(), width=940))


show_sector("Carbon Cycle")
show_sector("Climate")
""")

md("""
Both sectors are textbook stock-and-flow chains. In the carbon cycle, atmospheric carbon exchanges
with biomass, humus (soil), and a stack of ocean layers; in the climate sector, net radiative
forcing accumulates as heat, whose ratio to heat capacity is the temperature anomaly that feeds
back everywhere else. Every feedback loop we analyze below is visible in these two diagrams.
""")

# ============================================================================
# 3. The baseline run
# ============================================================================

md("""
## 3. The baseline run

`model.run()` simulates. A run has its feedback loops when you ask for them, and one that you
never ask costs no more than its time series:
""")

code("""
run = model.run()

print(f"results: {run.results.shape[0]} timesteps x {run.results.shape[1]} series")
print(f"loops: {len(run.loops)} of {run.analysis.total}")
""")

md("""
Loops That Matter works from the run itself: each link of the model is scored by working its
equation out again with that one input moved, and a loop's score is the product of its links'. So
the loops are the ones that did something in *this* run, however many the diagram could have --
which for a graph as connected as C-LEARN's is more than anyone could list (Urban Dynamics has 43
*million*). `run.analysis` says how many there are and whether any was left out.

What does business-as-usual project? The `scenario` dimension runs three climate sensitivities in
parallel; `deterministic` is the central case (3°C per CO2 doubling).
""")

code("""
results = run.results
years = results.index

fig, ax1 = plt.subplots()
ax1.plot(years, results["temperature_change_from_preindustrial[deterministic]"],
         color="#c62828", lw=2)
ax1.set_ylabel("temperature change from preindustrial (°C)", color="#c62828")
ax1.set_xlabel("year")
ax2 = ax1.twinx()
ax2.plot(years, results["atm_conc_co2[deterministic]"], color="#1976d2", lw=2)
ax2.set_ylabel("atmospheric CO2 (ppm)", color="#1976d2")
ax2.grid(False)
ax1.set_title("C-LEARN business as usual")
fig.tight_layout()

print(f"2100: {results['temperature_change_from_preindustrial[deterministic]'].iloc[-1]:.2f} °C, "
      f"{results['atm_conc_co2[deterministic]'].iloc[-1]:.0f} ppm CO2")
""")

# ============================================================================
# 4. Discovery: which loops matter?
# ============================================================================

md("""
## 4. Which loops matter? Ask the engine

`model.analyze()` is `run.analysis` of the base case, with a limit on the time to look for loops if
you want one. Two things come back: the loops, and the **cycle partitions** they live in -- groups
of stocks connected by feedback, the unit within which loop shares are normalized and therefore
comparable. Start with the partitions, because they are the map of the model's feedback anatomy:
""")

code("""
analysis = model.analyze(timeout=120.0)

print(f"{len(analysis.loops)} of {analysis.total} loops in {len(analysis.partitions)} cycle "
      f"partitions\\n")

print(f"{'part':>4} {'loops':>6} {'stocks':>7}   members")
for idx, part in enumerate(analysis.partitions):
    members = ", ".join(part.stocks[:3])
    if len(part.stocks) > 3:
        members += f", ... ({len(part.stocks)} total)"
    print(f"{idx:>4} {part.loop_count:>6} {len(part.stocks):>7}   {members}")
""")

md("""
C-LEARN runs three climate sensitivities in parallel, its `scenario` dimension, so every loop of its
climate is there three times over. Loops that the elements of an array have alike are **one entry**
here, and its `elements` has each by itself, with a score of its own. So the table is short: one
partition holds the coupled carbon-cycle and energy-balance core, 15 stocks for each scenario with
all the loops that compete there, and the rest are **isolated stocks**, one for each minor
greenhouse gas, draining through its own uptake and connected to nothing.

That split matters for reading the loop ranking. A loop *alone* among its stocks always scores
exactly ±1 while it acts -- it trivially explains 100% of whatever its one-stock subsystem does,
which carries zero information. The engine therefore ranks **competitive loops first** (ordered by
their mean share of partition activity) and sends the trivially-isolated loops to the bottom of the
list:
""")

code("""
print(f"{'rank':>4} {'id':>5} {'pol':>4} {'part':>5} {'of':>3} {'mean |rel score|':>17}   path")


def show(rank, loop):
    path = " -> ".join(loop.variables[:3]) + (" -> ..." if len(loop.variables) > 3 else "")
    print(f"{rank:>4} {loop.id:>5} {str(loop.polarity):>4} {str(loop.partition):>5} "
          f"{loop.loop_count:>3} {loop.average_importance():>17.3f}   {path}")


ranked = list(enumerate(analysis.loops, 1))
for rank, loop in ranked[:12]:
    show(rank, loop)
print("    ...")
for rank, loop in ranked[-4:]:
    show(rank, loop)

print("\\nthe first of them, scenario by scenario:")
for loop in analysis.loops[0].elements:
    print(f"  {loop.id}: {loop.average_importance():.3f}")
""")

md("""
A loop's **relative loop score** at an instant is its share of all loop activity in its cycle
partition, signed by polarity: `+` reinforcing, `-` balancing. The ranking above is mean
|relative score| among loops that face competition; the `part` column says which subsystem each
loop belongs to (`loop.partition` indexes `analysis.partitions`), and `of` how many loops, one for
each element, the entry stands for. The scenarios do not feed each other, so the share of an entry
is the mean of theirs.

The top of the list is the **coupled carbon-climate core**: ocean carbon buffering
(`c_in_mixed_layer -> flux_atm_to_ocean`), the CO2-forcing-temperature loops through
`c_in_atmosphere`, the biomass revolving door. A 20% share among some fifty loops is a loop that
genuinely matters. The engine found that core without being told anything about climate.

The bottom of the list is the parade of two-variable gas-uptake loops (`pfc -> pfc_uptake`,
`sf6 -> sf6_uptake`): each has all of its own isolated partition, which is precisely why they are
ranked last -- a 100% share with no competitors is a tautology, not a finding. (They remain in the
list because an isolated subsystem can still be worth *tracking* -- just not at the top of a
dominance ranking.)
""")

# ============================================================================
# 5. Naming the climate loops
# ============================================================================

md("""
## 5. Naming the loops that matter

A list of loops is of one run (run a different scenario, and others act), and ids like `b23` or
`r16` say nothing. The LTM papers' answer is the `LOOPSCORE` builtin: let the modeler *name a loop*
and ask for its score. Here that is `set_loop_name`, which takes the loop's member variables in any
order and a human name. A loop with a name is listed by it wherever loops are, however little it
did.

Here are C-LEARN's nine textbook climate feedbacks. To be clear about provenance: this list is
**curated from domain knowledge, not copied from the discovery output** -- it is what a climate
modeler would write down after reading the carbon-cycle and climate sector diagrams in section 2
(each loop below traces a visible cycle there). Whether the structure-blind discovery search
agrees with the domain expert is checked, not assumed, right after we name them.
""")

code("""
HEAT, NETFLOW = "heat_in_atmosphere_and_upper_ocean", "heat_in_atmosphere_and_upper_ocean_net_flow"
TEMP, CATM = "temperature_change_from_preindustrial", "c_in_atmosphere"

CLIMATE_LOOPS = {
    # the planet's balancing machinery
    "Feedback cooling": [HEAT, TEMP, "feedback_cooling", NETFLOW],
    "Deep ocean heat uptake": [HEAT, TEMP, "heat_transfer", NETFLOW],
    "Ocean carbon uptake": [CATM, "equil_c_in_mixed_layer", "flux_atm_to_ocean"],
    "CO2 fertilization": [CATM, "flux_atm_to_biomass"],
    # the land carbon revolving door
    "Biomass carbon recycling": [CATM, "flux_atm_to_biomass", "c_in_biomass",
                                 "flux_biomass_to_atmosphere"],
    "Soil carbon recycling": [CATM, "flux_atm_to_biomass", "c_in_biomass",
                              "flux_biomass_to_humus", "c_in_humus", "flux_humus_to_atmosphere"],
    # the reinforcing carbon-climate feedbacks
    "Warming weakens ocean uptake": [HEAT, TEMP, "effect_of_temp_on_dic_pco2",
                                     "equil_c_in_mixed_layer", "flux_atm_to_ocean", CATM,
                                     "co2_radiative_forcing", "total_radiative_forcing", NETFLOW],
    "Warming weakens land uptake": [HEAT, TEMP, "effect_of_warming_on_c_flux_to_biomass",
                                    "flux_atm_to_biomass", CATM, "co2_radiative_forcing",
                                    "total_radiative_forcing", NETFLOW],
    "Permafrost carbon release": [CATM, "co2_radiative_forcing", "total_radiative_forcing",
                                  NETFLOW, HEAT, TEMP, "flux_c_from_permafrost_release"],
}

with model.edit() as (current, patch):
    for name, variables in CLIMATE_LOOPS.items():
        patch.set_loop_name(name, variables)

run = model.run()
named = {loop.name: loop for loop in run.loops if loop.name}
for name, loop in named.items():
    print(f'  {loop.id} "{name}": ' + " -> ".join(loop.variables))
    print()
""")

md("""
A name is of a loop by its variables as a set; the engine has the order from the equations, and
because every one of these variables is arrayed over `scenario`, each named entry has a loop for
each scenario in it.

### Does the expert's list agree with the machine's?

Cross-reference each named variable set against section 4's loops, which were found before anything
had a name:
""")

code("""
for name, variables in CLIMATE_LOOPS.items():
    matches = [(rank, loop) for rank, loop in enumerate(analysis.loops, 1)
               if frozenset(loop.variables) == frozenset(variables)]
    if matches:
        found = ", ".join(f"#{rank} {loop.id}, for {loop.loop_count} scenarios"
                          for rank, loop in matches)
        print(f"  {name}:\\n      {found}")
    else:
        print(f"  {name}:\\n      did nothing in this run")
""")

md("""
Two findings, both worth dwelling on:

* **Every active loop on the expert's list was found exactly** -- same variable set, in every
  scenario. The domain expert and the structure-blind search converge on the same eight cycles,
  which is about as strong a cross-validation as an analysis method can offer. (The converse does
  not hold: the search also surfaced loops the curated list ignores -- the per-gas uptake loops,
  deep-ocean carbon chains, sub-loops of the core -- which is what it is *for*.)
* **Permafrost carbon release did nothing, and that is structural truth.** C-LEARN v77 ships with
  the permafrost module switched off: `sensitivity_of_methane_emissions_to_permafrost_and_clathrate`
  is the literal constant `0`, and it multiplies `flux_c_from_permafrost_release`, so the flux is
  identically 0.0 and every link score through it is exactly 0 at every timestep. LTM cleanly
  distinguishes "structurally present but inactive" from "active but small"; a dominance method that
  couldn't represent *zero* would have you chasing ghosts. Under a scenario that enables the module
  the loop will be there, under the name it has now.

From here on we follow one scenario, the central one:
""")

code("""
def of_scenario(loop, scenario="deterministic"):
    return next(one for one in loop.elements if scenario in one.id)


tracked = {name: of_scenario(loop) for name, loop in named.items()}
for name, loop in tracked.items():
    print(f"  {name} ({loop.polarity}): mean |share| {loop.average_importance():.1%}, "
          f"peak {loop.max_importance():.1%}")
""")

md("""
**Polarity comes from the run.** Most of these loops pass through lookup tables and products whose
sign nothing in the equations settles, so without a run (`model.loops`) they are `U`,
undetermined. The polarity above is what each loop's score showed: the heat-radiation and
carbon-uptake loops come out balancing (`B`), the recycling and sink-weakening loops reinforcing
(`R`), exactly as the physics says.
""")

# ============================================================================
# 6. The dominance story
# ============================================================================

md("""
## 6. A century of shifting dominance

A loop's relative score is its share of what *all* the loops of its partition do, and there are some
fifty in each scenario: the eight named ones are a part of that. To see how they trade places we
measure them against each other, each one's score over the sum of the sizes of all eight. We plot
the deterministic scenario -- the behavior being explained on top, the loops below.
""")

code("""
time_years = run.results.index.to_numpy()


def shares_of(loops, years):
    series = {name: loop.behavior_time_series for name, loop in loops.items()}
    of_all = pd.DataFrame(series, index=pd.Index(years, name="year"))
    return of_all.div(of_all.abs().sum(axis=1), axis=0).fillna(0.0), of_all.abs().sum(axis=1)


shares, together = shares_of(tracked, time_years)
print(f"together they are {together.loc[1950:2090].median():.0%} of their partition's activity "
      "in the median year from 1950 to 2090")
balancing = [name for name in shares if shares[name].mean() < 0]
reinforcing = [name for name in shares if shares[name].mean() >= 0]

fig, (ax1, ax2) = plt.subplots(2, 1, figsize=(10.5, 8), sharex=True,
                               gridspec_kw={"height_ratios": [1, 1.6]})

ax1.plot(time_years, run.results["temperature_change_from_preindustrial[deterministic]"],
         color="#c62828", lw=2)
ax1b = ax1.twinx()
ax1b.plot(time_years, run.results["atm_conc_co2[deterministic]"], color="#1976d2", lw=2)
ax1.set_ylabel("temp change (°C)", color="#c62828")
ax1b.set_ylabel("CO2 (ppm)", color="#1976d2")
ax1b.grid(False)
ax1.set_title("the behavior ...")

blues = plt.cm.Blues(np.linspace(0.45, 0.85, len(balancing)))
reds = plt.cm.Reds(np.linspace(0.45, 0.85, len(reinforcing)))
# Stop at 2090: the last decade is dominated by a score singularity (the
# soil-carbon stock approaches constant-rate growth) explained in section 7.
mask = (time_years >= 1900) & (time_years <= 2090)
ax2.stackplot(
    time_years[mask],
    [shares[p].abs().values[mask] for p in balancing + reinforcing],
    labels=[f"{name} (B)" for name in balancing] + [f"{name} (R)" for name in reinforcing],
    colors=list(blues) + list(reds), alpha=0.9,
)
ax2.set_xlim(1900, 2090)
ax2.set_ylim(0, 1)
ax2.set_xlabel("year")
ax2.set_ylabel("share of what the named loops do")
ax2.set_title("... and the loops driving it: balancing (blue) loses ground to reinforcing (red)")
ax2.legend(loc="upper left", fontsize=7.5, ncol=2, framealpha=0.95)
fig.tight_layout()
""")

code("""
# Decade MEDIANS: robust to the score spikes investigated in section 7.
def decade_median(start: int) -> pd.Series:
    return shares.abs().loc[start:start + 9].median()

decades = pd.DataFrame({f"{y}s": decade_median(y) for y in (1950, 2000, 2050, 2080)})
decades = decades.sort_values("2080s", ascending=False)

print("decade-median share of what the named loops do:\\n")
print(decades.round(3).to_string())

GROUPS = {
    "carbon sinks (B)": ["Ocean carbon uptake", "CO2 fertilization"],
    "heat balance (B)": ["Feedback cooling", "Deep ocean heat uptake"],
    "land carbon churn (R)": ["Biomass carbon recycling", "Soil carbon recycling"],
    "sink weakening (R)": ["Warming weakens ocean uptake", "Warming weakens land uptake"],
}
print("\\nby mechanism:")
for label, members in GROUPS.items():
    row = decades.loc[members].sum()
    print(f"  {label:22s} " + "  ".join(f"{row[c]:5.0%}" for c in decades.columns))
""")

md("""
**This is the loop-dominance story of C-LEARN's century**, and it is sharper than a single
balancing-vs-reinforcing split:

* The **carbon-sink balancing loops** (ocean carbon uptake, CO2 fertilization) erode relentlessly:
  roughly half of what the named loops do in the 1950s, ~5% by mid-century, ~1% by the 2080s. The
  sinks never stop absorbing carbon -- but their grip on the system's *dynamics* collapses.
* Their mirror image, the **sink-weakening reinforcing loops** ("warming weakens ocean uptake" /
  "... land uptake"), climb from ~1% to ~30%: the textbook carbon-climate feedback -- a warmer
  ocean holds less dissolved carbon, stressed ecosystems fix less of it -- emerging from the
  equations, quantified decade by decade.
* The **land carbon churn** (biomass and soil recycling carbon back to the atmosphere) carries a
  large share throughout: the land carbon system is a fast revolving door, not a one-way sink.
  High activity, though -- as section 8 shows -- little net consequence.
* The **heat-balance loops** (feedback cooling, deep-ocean heat uptake) wax and wane with how hard
  radiative forcing is *accelerating*: prominent mid-century when emissions growth is steepest,
  receding later. Balancing strength tracks the push it must answer.

A modeler who suspected "the carbon sinks weaken as the planet warms" can now point at a
quantified, time-resolved decomposition instead of an intuition. That is what *debug your
intuition* means.
""")

# ============================================================================
# 7. Why so jagged?
# ============================================================================

md("""
## 7. Why so jagged? Running the abrupt transitions to ground

A careful reader will have flinched at the dominance chart: the shares **lurch**. Before ~2010
they thrash year to year; after 2010 they move in eerily regular steps, with spike-shaped
reshuffles around 2020, 2030, 2040, 2050. Real loop-dominance transitions in a smooth physical
model should not look like a staircase.

Three hypotheses, in increasing order of alarm:

1. **Sampling artifact** -- the model integrates at dt=0.25yr but saves yearly; maybe we are
   aliasing sub-annual score dynamics.
2. **Model structure** -- something in C-LEARN itself genuinely changes at those years.
3. **An LTM implementation bug.**

### Hypothesis 1: sampling

Rerun the identical analysis saving every dt step instead of every year:
""")

code("""
model_dt = simlin.load(MDL)
model_dt.project.set_sim_specs(save_step=0.25)
with model_dt.edit() as (current, patch):
    for name, variables in CLIMATE_LOOPS.items():
        patch.set_loop_name(name, variables)

run_dt = model_dt.run()
t_dt = run_dt.results.index.to_numpy()

tracked_dt = {loop.name: of_scenario(loop) for loop in run_dt.loops if loop.name}
shares_dt, _ = shares_of(tracked_dt, t_dt)

fig, axes = plt.subplots(2, 1, figsize=(10.5, 6.5), sharex=True)
for ax, (df, t, label) in zip(axes, [
    (shares, time_years, "saved yearly"),
    (shares_dt, t_dt, "saved every dt (0.25 yr)"),
]):
    m = (t >= 2010) & (t <= 2060)
    ax.stackplot(t[m], [df[p].abs().values[m] for p in balancing + reinforcing],
                 colors=list(blues) + list(reds), alpha=0.9)
    ax.set_ylim(0, 1)
    ax.set_ylabel("share")
    ax.set_title(f"loop shares 2010-2060, {label}")
axes[1].set_xlabel("year")
fig.tight_layout()
""")

md("""
Same steps, same spikes, at 4x the sampling rate. **Not a sampling artifact.**

### Hypothesis 2: model structure

Look at the *raw* (un-normalized) scores of the named loops around the steps. The LTM flow-to-stock link
score divides the change in each flow by the **acceleration** of the stock it feeds (the corrected
formula in Schoenberg, Hayward & Eberlein 2023) -- so if something kinks the second derivative of
the major stocks, every loop score through them will jump in unison.
""")

code("""
fig, ax = plt.subplots(figsize=(10.5, 4.5))
m = (t_dt >= 2012) & (t_dt <= 2060)
for name, loop in tracked_dt.items():
    ax.plot(t_dt[m], loop.score[m], label=name, lw=1.2)
ax.set_yscale("symlog", linthresh=0.01)
for knee in (2020, 2025, 2030, 2040, 2050):
    ax.axvline(knee, color="gray", lw=0.7, ls=":")
ax.legend(fontsize=7, ncol=2, loc="lower right")
ax.set_title("raw loop scores, dt sampling: every loop jumps at the same years")
ax.set_xlabel("year")
fig.tight_layout()
""")

md("""
Every loop's raw score steps at the *same* times (dotted lines): 2020, 2025, 2030, 2040, 2050 --
one step after a half-decade or decade boundary. That is not loop dynamics; that is an input.

C-LEARN's business-as-usual emissions are exogenous **reference-scenario lookup tables over time**
(`RS CO2 FF[region]`: yearly points, 1850-2100). Second-difference the global emissions input and
the smoking gun appears:
""")

code("""
em = run_dt.results["global_co2_ff_emissions"].to_numpy()
d2_em = np.diff(em, n=2)
catm_dt = run_dt.results["c_in_atmosphere[deterministic]"].to_numpy()
d2_catm = np.diff(catm_dt, n=2)

fig, (ax1, ax2) = plt.subplots(2, 1, figsize=(10.5, 6), sharex=True)
m = (t_dt[2:] >= 2012) & (t_dt[2:] <= 2060)
ax1.plot(t_dt[2:][m], d2_em[m], lw=1, color="#37474f")
ax1.set_ylabel("d²(emissions)/dt²")
ax1.set_title("the input: fossil CO2 emissions follow piecewise growth segments ...")
ax2.plot(t_dt[2:][m], d2_catm[m], lw=1, color="#1976d2")
ax2.set_ylabel("d²(C in atmosphere)/dt²")
ax2.set_title("... so stock accelerations are near-constant within a segment and jump at the knees")
ax2.set_xlabel("year")
for ax in (ax1, ax2):
    for knee in (2020, 2025, 2030, 2040, 2050):
        ax.axvline(knee, color="gray", lw=0.7, ls=":")
fig.tight_layout()
""")

md("""
The projection data was authored as growth-rate segments anchored at half-decades: between anchors
emissions follow one smooth ramp; at each anchor the growth rate snaps to the next segment's
value. The emissions' second derivative is a spike train at the anchor years, the stocks'
accelerations inherit the staircase -- and since **every flow-to-stock link score has a stock
acceleration in its denominator**, the entire loop-score field reshuffles at each knee. The
pre-2010 thrash is the same mechanism at yearly resolution: historical emissions are yearly
*observations* (wars, recessions, oil shocks), so the accelerations flip constantly and the
shares churn with them.

### Verdict

**Model structure -- hypothesis 2.** The abrupt transitions are LTM faithfully reporting that, in
the second-derivative sense loop scores measure, this model's behavior is paced by the *knees of
its exogenous input data*. No bug; instead, a lesson:

> For heavily data-driven models, instantaneous loop dominance inherits the data's roughness.
> Read dominance as **trends over windows** (the decade-median table in section 6), not as
> point-in-time verdicts. The LTM papers make the matching caveat from the other side: the method
> is designed for *endogenous* behavior, and the more a model is exogenously forced, the less of
> its behavior its loops explain (Schoenberg et al. 2020, sec. on limitations).

The same denominator explains the occasional towering spike (~2019, ~2050): when a stock's
acceleration passes through zero while its flows still change, raw scores diverge -- LTM's
documented inflection-point behavior. The *relative* scores stay bounded through those moments,
which is exactly why the method tells you to interpret relative, not raw, scores.
""")

# ============================================================================
# 8. Dominance is not leverage
# ============================================================================

md("""
## 8. Dominance is not leverage

By the 2080s the two sink-weakening loops are roughly a third of what the named loops do. Does that
mean they cause a third of the warming? Easy to check -- the model has a master gain on
exactly that feedback (`sensitivity_of_c_uptake_to_temperature`, default 1). Zero it and the
loops are severed:
""")

code("""
base = model.base_case
no_feedback = model.run(overrides={"sensitivity_of_c_uptake_to_temperature": 0.0})

tvar = "temperature_change_from_preindustrial[deterministic]"
fig, ax = plt.subplots()
ax.plot(base.results.index, base.results[tvar], color="#c62828", lw=2, label="BAU")
ax.plot(no_feedback.results.index, no_feedback.results[tvar], color="#2e7d32", lw=2,
        label="carbon-climate feedback severed")
ax.legend()
ax.set_xlim(1950, 2100)
ax.set_ylabel("temperature change (°C)")
ax.set_title("severing the loops that 'dominate' late-century feedback activity")

for year in (2050, 2100):
    b = base.results[tvar].loc[year]
    c = no_feedback.results[tvar].loc[year]
    print(f"{year}: {b:.2f} °C -> {c:.2f} °C  (the feedback contributes {b - c:+.2f} °C)")
""")

md("""
Severing loops that loom so large late in the century changes 2100 warming by only ~0.15 °C of
~4.5 °C. No contradiction -- two different questions:

* **Dominance** asks: *of the change that is happening, which loops transmit it?* In a model where
  exogenous emissions do most of the pushing, even the dominant loops are passing along an
  externally-driven signal -- and the two big recycling loops carry lots of activity while largely
  canceling each other's net carbon effect.
* **Leverage** asks: *where does intervening change the outcome?* That is a counterfactual
  question, and the LTM papers are explicit that the method does not answer it ("identifies which
  loops dominate, but not where to intervene").

LTM told us where to *look*; the override run told us what it was *worth*. The pairing -- name,
analyze, then perturb -- is the real workflow, and having both two lines apart in one API is what
makes it usable.
""")

# ============================================================================
# 9. Link-level view
# ============================================================================

md("""
## 9. Bonus: the link-level view

Loop scores are products of **link scores**, and those are queryable too: `sim.get_links()`
returns every causal link with its score series. Raw link scores are not comparable across target
variables (each divides by the change in its own target), so the API also carries a **relative**
link score in [-1, 1] -- the fraction of the target's change attributable to that input. Ranking
by it, restricted to targets fed by more than one scored input (single-input links are trivially
~1), surfaces the model's competitive junctions:
""")

code("""
with model.simulate() as sim:
    sim.run_to_end()
    links = sim.get_links()
acting = [ln for ln in links if ln.average_relative_score()]
competitive = [ln for ln in acting if ln.scored_input_count > 1]
ranked = sorted(competitive, key=lambda ln: -abs(ln.average_relative_score() or 0.0))

print(f"{len(links)} links, {len(acting)} that did something, {len(competitive)} of them into a "
      "variable that several act on\\n")
print("strongest competitive links (mean relative score):")
for ln in ranked[:10]:
    print(f"  {ln.average_relative_score():+.2f}  {ln}")
""")

md("""
The polarity column (`+`/`-`/`?`) is what each link showed in this run, `?` for one that went both
ways or whose elements disagree. `model.get_links()` has the same links without a run, with a sign
only where the target's equation settles it.
""")

# ============================================================================
# 10. What to take from it
# ============================================================================

md("""
## 10. What to take from it

* **Start from the partitions.** A share is of one cycle partition, so loops of two partitions do
  not compare, and a loop alone in its own says nothing by its share.
* **Look first, then name.** The ranking finds the loops of a run without being told anything about
  the subject; names are for the questions you bring ("track *ocean carbon uptake*"), and stay with
  a loop from run to run.
* **Read trends, not instants.** On a model that data drives, instantaneous shares are as rough as
  the data (section 7). Medians over a decade tell the story; `run.dominant_periods` has the change
  of leaders step by step, and follows the data as closely.
* **Zero means nothing happened.** A loop that is switched off scores exactly 0, and is not a small
  one.
* **Dominance is not leverage.** LTM says where to look; a run with the loop cut says what it was
  worth (section 8).
* **Ask whether the list is whole.** Of C-LEARN's loops all are listed. A denser model (World3 has
  150,000 that act) lists some 200, and `run.analysis.total` says of how many.

The promise of LTM -- *which feedback structure is driving behavior, when, and by how much* -- holds
up on a real climate-policy model: the engine found the carbon-climate core unprompted, tracked the
named loops through 250 years, exposed dominance shifting from the planet's balancing machinery to
the reinforcing sink-weakening feedbacks, and explained its own jagged edges down to the knees in
the input data.
""")

nb["cells"] = cells

out_path = NOTEBOOKS_DIR / "clearn_ltm_experience.ipynb"
with open(out_path, "w") as f:
    nbf.write(nb, f)
print(f"wrote {out_path} ({len(cells)} cells)")

# Execute in-place so output cells are populated.
from nbclient import NotebookClient

client = NotebookClient(
    nb,
    timeout=600,
    kernel_name="python3",
    resources={"metadata": {"path": str(NOTEBOOKS_DIR)}},
)
client.execute()

with open(out_path, "w") as f:
    nbf.write(nb, f)
print("executed and saved with outputs")
