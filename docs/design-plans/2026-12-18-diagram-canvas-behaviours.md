# What the diagram canvas does

## Why

The web editor has two canvases behind one contract (`CanvasProps` in `src/diagram/drawing/Canvas.tsx`): the one everybody gets, painted from the engine's scene, whose geometry, hit testing and gestures are `simlin-diagram`'s and `simlin-edit`'s, and the SVG one, whose are TypeScript, for whoever goes back to it in the menu.
This is the list of what a person can see or do on the SVG canvas, so that nothing of it is lost by accident.
Each entry says what happens, then where the SVG canvas is tested for it.
The entries from P1 to R1 that `src/diagram/tests/diagram-behaviours.test.tsx` names are done there on both canvases, by the same hands; what only the painted one has is in `scene-canvas-editor.test.tsx`, what it paints in `scene-canvas-paint.test.ts`, and how it looks and feels in a browser in `src/app/e2e/diagram-editor.spec.ts`, in Chromium, Firefox and WebKit.
Test files are in `src/diagram/tests/` unless another directory is named; "no test" means that a search found none.
The last section lists where the engine's rules differ on purpose.

The rules behind the entries are in `2026-09-10-diagram-editing-core.md` (invariants G1 to G8, M1 to M3, E1 to E6) and `2026-09-12-editing-core-in-rust.md`.

## Drawing

- **D1. Elements.** Groups, links, flows, stocks, clouds, modules, auxiliaries and aliases are drawn in the layers and with the shapes, sizes and label places of `docs/design/diagram-scene.md`.
  Tested: `svg-rendering.test.ts` (the same bytes as Rust's SVG, on the embedded canvas), `flow-render-geometry.test.ts`, `connector-routing.test.ts`, `module-interaction.test.ts`.
- **D2. Arrayed variables** are drawn as three copies, offset by 3.
  Tested: `svg-rendering.test.ts` (`arrays.stmx`).
- **D3. Labels** break where the name does, sit on a soft halo, and are in Roboto Light.
  Tested: `canvas-label-theme.test.tsx`, `svg-rendering.test.ts`.
- **D4. Names** show underscores as spaces and leave out quotes around the whole name.
  Tested: `common.test.ts`, `svg-rendering.test.ts`, `editor-names-engine.test.ts`.
- **D5. Sparklines.** A stock, flow, auxiliary or alias with results of the last run draws them in its shape, an arrayed one a line for each element, in eight colours, on one scale that includes 0.
  A stored axis line is drawn at 0.
  Only the root model's variables have results.
  Tested: what reaches the canvas, `project-controller.test.ts`; that an unchanged result redraws nothing, `src/notebook-widget/e2e/diagram-editing-perf.spec.ts`; that they are drawn, `diagram-behaviours.test.tsx`; where, `scene-canvas-sparkline.test.ts`.
- **D6. Warning dots.** An orange dot on a stock, flow or auxiliary with an equation error, a unit error, an advisory or a drawn link that its equation disagrees with, and on a module with one if any module of the model has inputs wired.
  Tested: which variables and modules have one, `project-controller-connector-sync.test.ts`, `connector-sync.test.ts`, `module-creation.test.ts`; that it is drawn, `diagram-behaviours.test.tsx`.
- **D7. Selected** elements and their labels are in the selection colour, a selected link is twice as thick, and a selected group's outline is.
  Tested: `canvas-gestures-selection.test.tsx`.
- **D8. A drop target** under a dragged flow end or link is outlined in green when the drop is allowed and in red when not, also when it is reached through its alias.
  Tested: `gesture-planner.test.ts`, `canvas-gestures-elements.test.tsx`.
- **D9. The name being edited** is not drawn under its editor.
  Tested: `canvas-gestures-elements.test.tsx`.
- **D10. Damaged data.** A flow or link with an end that is not in the view, or a cloud without its flow, is left out; the rest is drawn.
  Tested: `canvas-gestures-elements.test.tsx`, `canvas-gestures-flow-attach-failure.test.tsx`.
- **D11. Colours** are the theme's tokens, so a dark host gets a dark diagram, and two editors on a page can have different themes.
  Tested: `canvas-label-theme.test.tsx`, `src/notebook-widget/e2e/widget.spec.ts`.
- **D12. A drag redraws** only what changes, and unchanged elements keep their drawing.
  Tested: `canvas-render-stability.test.tsx`, `src/notebook-widget/e2e/diagram-editing-perf.spec.ts`.
- **D13. The embedded canvas** (`StaticDiagram`, the `sd-model` embed, SVG export) draws to the diagram's own bounds, in fixed light colours, and answers to nothing.
  Tested: `svg-rendering.test.ts`, `static-diagram.test.tsx`, `canvas-label-theme.test.tsx`, `canvas-gestures-offscreen.test.tsx`.
- **D14. The pointer** becomes a hand over the source end of a flow.
  Tested: no test.
- **D15. A painted diagram is painted again** when the browser took back what was painted, when the page is seen again, and when it is on another screen, as fine as that is; an SVG is the browser's to keep.
  Tested: `scene-canvas-editor.test.tsx`.
- **D16. On paper** there is the diagram alone, without the buttons and panels: what the window shows of it, in its own shape, as fine as the printer, with its results and warnings, in the light theme's colours.
  Tested: `scene-canvas-editor.test.tsx`; the paper itself, `src/app/e2e/diagram-editor.spec.ts`, in Chromium, which alone prints for a test.
- **D17. While it loads** for more than a second, the editor says so in the diagram's place.
  Tested: `scene-canvas-editor.test.tsx`, `src/app/e2e/diagram-editor.spec.ts`.

## Pressing

The press table is `classifyPress` (`gesture-planner/classify.ts`), and `gesture-planner-classify.test.ts` has a row for every arm of it.
The other files named below drive the real canvas.

- **P1. The empty canvas** starts a selection box with a mouse or pen, and pans with one finger or with Shift held.
  Tested: `canvas-gestures-selection.test.tsx`, `canvas-gestures-pan-zoom.test.tsx`.
- **P2. A click on the empty canvas** clears the selection, and so closes the details panel.
  Tested: `canvas-gestures-selection.test.tsx`, `editor-selection-invariant.test.ts`.
- **P3. The selection box** shows what it holds while it is dragged; an element is in it when its center is, an auxiliary also when its circle meets it; a group never is.
  Tested: `canvas-gestures-selection.test.tsx`, `gesture-planner-ported.test.ts`.
- **P4. A click on an element** selects it and opens its details; on one of several selected, it selects that one alone.
  Tested: `canvas-gestures-selection.test.tsx`.
- **P5. Shift, Ctrl or Cmd** adds an element to the selection or takes it out; taking out starts no drag.
  Tested: `canvas-gestures-selection.test.tsx`, `canvas-gestures-lifecycle.test.tsx`.
- **P6. A click is not a drag:** movement of up to 5 pixels on the screen previews and changes nothing.
  Tested: `gesture-planner.test.ts`, `canvas-gestures-selection.test.tsx`, `canvas-gestures-elements.test.tsx`.
- **P7. A label's double click** opens its name for editing; a wobble between the clicks does not spoil it.
  Tested: `canvas-gestures-elements.test.tsx`.
- **P8. A module's double click** opens its model, also while an undo is under way; a module without a model stays shut.
  Tested: the rule, `gesture-planner-classify.test.ts`, and what opening does, `module-navigation-ui.test.tsx`; the double click itself, `diagram-behaviours.test.tsx`.
- **P9. A second finger** drops what the first one was doing and starts a pinch; a third is ignored; any other second pointer drops the gesture.
  Tested: `canvas-gestures-lifecycle.test.tsx`.
- **P10. While an undo or redo is under way** presses do nothing.
  Tested: `canvas-host-affordances.test.tsx`, `editor-keyboard.test.ts`.
- **P11. A click moves the keyboard's focus** onto the canvas, so a field that was being typed in is done, and keys go to this editor.
  Tested: `canvas-gestures-selection.test.tsx`, `editor-keyboard-scoping.test.ts`.
- **P12. A group** is drawn and is nothing to a press: it is not selected, dragged or deleted, and a press on its outline is one on what is under it.
  Tested: `diagram-behaviours.test.tsx`.
- **P13. A right click** selects what it is on, or clears the selection, and opens the browser's menu.
  Tested: `diagram-behaviours.test.tsx`.

## Dragging

`gesture-planner.test.ts` has a row for every kind of gesture, `canvas-gestures-preview-commit.test.tsx` holds what was last shown to what is committed, and `editor-gestures-engine.test.ts` commits one of each through the real engine.

- **G1. The selection moves together,** flows between moved and unmoved elements are routed again, and links follow.
  Tested: also `canvas-gestures-selection.test.tsx`, `gesture-planner-fuzz.test.ts`, `gesture-planner-corpus.test.ts`, `src/notebook-widget/e2e/diagram-editing.spec.ts`.
- **G2. A flow's valve** slides along its pipe.
  Tested: also `canvas-gestures-elements.test.tsx`, `flow-geometry-valve.test.ts`.
- **G3. A flow's pipe** pushed across itself bends, and straightens when pushed back; which of G2 and G3 it is, the first 5 pixels decide.
  Tested: also `canvas-gestures-elements.test.tsx`, `flow-geometry-offset.test.ts`, `src/notebook-widget/e2e/diagram-editing.spec.ts`.
- **G4. Either end of a flow** (by its arrowhead, its source end or its cloud) is let go on a stock, which joins them, or on nothing, which makes a cloud.
  Tested: also `canvas-gestures-elements.test.tsx`, `flow-geometry-terminal.test.ts`, `src/notebook-widget/e2e/diagram-editing.spec.ts`.
- **G5. A cloud** in a larger selection moves with it.
  Tested: `gesture-planner-classify.test.ts`, `gesture-planner-ported.test.ts`.
- **G6. A link's arrowhead** is let go on another variable; let go on nothing or on its own source it goes back.
  Tested: also `canvas-gestures-elements.test.tsx`.
- **G7. A selected link** is bent by its line, and becomes straight near the straight line.
  Tested: also `gesture-planner-ported.test.ts`.
- **G8. A label** goes to the side of its element that the pointer is on.
  Tested: also `canvas-gestures-elements.test.tsx`.
- **G9. A drop that is not allowed** changes nothing: a flow back into its own stock, a second link between the same two, an end on a stock without a variable, a move that no pipe can follow.
  Tested: `gesture-planner.test.ts`.
- **G10. Escape** gives up a drag, and so does a lost release, a cancelled pointer, an undo that lands, or a change to the diagram from elsewhere; a refresh that changes nothing in the diagram does not.
  Tested: `canvas-gestures-lifecycle.test.tsx`, `gesture-planner-base.test.ts`, `src/notebook-widget/e2e/diagram-editing.spec.ts`.
- **G11. A drag goes on outside the canvas,** and scrolling during it keeps the element under the pointer.
  Tested: `canvas-gestures-lifecycle.test.tsx`.
- **G12. What a person dragged is kept** while the edit is on its way to the engine, and goes back if the engine refuses it, with one message that says how many later edits went with it.
  Tested: `editor-engine-races.test.ts`, `project-controller.test.ts`.

## Making and naming

- **N1. The stock, variable and module tools** make an element where the canvas is pressed, or where the press is dragged to, and ask for its name.
  A tool stays in hand after what it made, for the next one.
  Tested: `canvas-gestures-elements.test.tsx`, `gesture-planner.test.ts`.
- **N2. The flow tool** draws from a stock or from nothing, to a stock or to nothing, and asks for a name.
  Tested: `canvas-gestures-elements.test.tsx`, `gesture-planner.test.ts`, `src/notebook-widget/e2e/diagram-editing.spec.ts`.
- **N3. The link tool** draws from a variable, a module or an alias to a variable, a flow or a module, and stays in hand after a press on nothing, from where a mouse draws a selection box and a finger pans.
  Tested: `canvas-gestures-elements.test.tsx`, `gesture-planner-classify.test.ts`, `gesture-planner.test.ts`.
- **N4. A tool pressed where it means nothing** is put down, and the press is an ordinary one.
  Tested: `gesture-planner-classify.test.ts`.
- **N5. The first name** offered is "New Variable", "New Stock", "New Module" or "New Flow", with a number when taken, counting names of edits still on their way.
  Tested: `variable-names.test.ts`, `canvas-host-affordances.test.tsx`, `editor-engine-races.test.ts`.
- **N6. The name editor** opens over the label at the canvas's zoom with all of the name selected.
  Enter is done, Shift and Enter breaks the line, Escape gives up, a press elsewhere or another tool is done.
  Tested: `editable-label.test.tsx`, `canvas-gestures-name-edit-lifecycle.test.tsx`, `canvas-gestures-elements.test.tsx`.
- **N7. Giving up a new element's first name** leaves no element.
  Tested: `canvas-gestures-name-edit-lifecycle.test.tsx`, `canvas-gestures-elements.test.tsx`.
- **N8. A name that is taken** is refused in the editor, which stays open and has the keyboard after a press on the canvas.
  Tested: `canvas-host-affordances.test.tsx`, `editor-engine-races.test.ts`, and the keyboard, `src/app/e2e/new-diagram-editor.spec.ts`.
- **N9. Names are kept as typed,** trimmed, without blank lines; an empty one gives up; one closed as it was opened renames nothing; one with a period is stored in quotes.
  Tested: `common.test.ts`, `rename-ops.test.ts`, `editor-names-engine.test.ts`.
- **N10. A name editor whose element is gone** closes quietly.
  Tested: `canvas-gestures-lifecycle.test.tsx`, `canvas-gestures-flow-attach-failure.test.tsx`.

## Looking around

The arithmetic is `drawing/viewport.ts`, and `viewport.test.ts` tests each function.

- **V1. The wheel** pans, by pixels, lines or pages; with Ctrl or Cmd, and by a trackpad's pinch, it zooms about the pointer, doubling every 100.
  Tested: `canvas-gestures-wheel.test.tsx`, `canvas-gestures-lifecycle.test.tsx`.
- **V2. Safari's own pinch gesture** is kept from zooming the page.
  Tested: `diagram-behaviours.test.tsx`; no test runs in Safari.
- **V3. Two fingers** zoom and move what is under them.
  Tested: `canvas-gestures-pan-zoom.test.tsx`.
- **V4. A pan let go in motion** runs on and slows down; a press or a wheel takes over from where it is.
  Tested: `canvas-gestures-pan-zoom.test.tsx`, `canvas-gestures-wheel.test.tsx`.
- **V5. Zoom** stays between 0.2 and 5; a stored value outside that is read as 1 and stored so.
  Tested: `canvas-zoom-validity.test.tsx`.
- **V6. The host is told once,** when a pan, coast, pinch or burst of wheel events has settled, never for each frame, and it is not an edit.
  Tested: `canvas-gestures-pan-zoom.test.tsx`, `canvas-gestures-wheel.test.tsx`, `editor-viewport.test.ts`, `project-controller.test.ts`.
- **V7. A window moved by the host** (a search result, a module opened or closed, the zoom buttons) is taken at once and ends a pan or pinch under way.
  Tested: `canvas-gestures-pan-zoom.test.tsx`, `canvas-gestures-wheel.test.tsx`, and the Editor's centring on a search result beside the panel, `diagram-behaviours.test.tsx`.
- **V8. Opening** puts the diagram's middle at the part of the window it was at when stored, or in the center when nothing is stored.
  Tested: `canvas-zoom-validity.test.tsx`, `canvas-gestures-offscreen.test.tsx`.
- **V9. A diagram that would be almost out of sight** when opened is centered, once, and not when the host carried the window over.
  Tested: `canvas-gestures-offscreen.test.tsx`, `editor-viewport.test.ts`.
- **V10. A resize** moves the diagram by a quarter of the change, or leaves it to the pan under way; a canvas that is hidden or taken off the page has not been resized.
  Tested: `canvas-gestures-pan-zoom.test.tsx`, `diagram-behaviours.test.tsx`.
- **V11. Undo and redo** leave the window where it is.
  Tested: `project-controller.test.ts`.

## Keys

The Editor owns the keys; the canvas owns those of its name editor and Escape during a drag.

- **K1. Delete and Backspace** delete the selection, and what cannot be without it: links and aliases of what went, clouds of a deleted flow; a flow that lost its stock gets a cloud.
  Tested: `editor-keyboard.test.ts`, `plan-delete.test.ts`.
- **K2. Escape** puts down the tool, and with none in hand clears the selection.
  Tested: `editor-keyboard.test.ts`.
- **K3. Undo and redo** by Ctrl or Cmd with Z, with Shift and Z, or by Ctrl with Y; refused while a press is held.
  Tested: `keyboard-shortcuts.test.ts`, `editor-keyboard-scoping.test.ts`.
- **K4. With several editors on a page** a key belongs to the one that has the focus, or was last touched.
  Tested: `editor-key-scope.test.ts`, `editor-keyboard-scoping.test.ts`.

## Read only

- **R1. A viewer, an embed and a library model** can select, look around, open modules and read details; nothing drags, no name opens, no tool is offered, no key deletes.
  Tested: `canvas-gestures-readonly.test.tsx`, `editor-readonly-gating.test.ts`, `gesture-planner.test.ts`.
- **R2. The Editor turning read only** in the middle of anything leaves nothing that could still edit.
  Tested: `editor-readonly-gating.test.ts`.

## What the host is told

- **H1.** The selection, each time it changes; a gesture's edit, once, with the view it was planned on; a name, and whether it is refused; the window, once it settles; a request for the details panel; a tool put down; a module opened.
  Tested: the callbacks of `CanvasProps`, in every `canvas-*` file.
- **H2. It mounts, unmounts and mounts again** (React's strict mode) without leaving a listener, a timer or an animation.
  Tested: the Editor, `editor-unmount.test.ts`; the canvas itself, no test.
- **H3. It fits any box,** and nothing in it is placed by the browser's window.
  Tested: `editor-embeddable-css.test.ts`, `src/notebook-widget/e2e/widget.spec.ts`.

## Not drawn or not done today

A link's polarity and a link of several points are stored and not drawn; arrow keys do not move the selection; a screen reader is told nothing of the diagram.

## Where the engine's rules differ

`2026-09-12-editing-core-in-rust.md` gives the reasons.

- A new element is in the diagram, under its default name, as soon as it is placed; giving up the first name (N7) takes it out again.
- A press near an element, or near a flow's or link's end, is on it: within 4 pixels with a mouse, 8 with a pen and 22 with a finger.
  On the SVG canvas it has to be on what is drawn.
- An end that touches what it is attached to can be grabbed there.
- A click on a name selects its element and opens its details; on the SVG canvas it does nothing.
- A finger's tap on nothing clears the selection; on the SVG canvas it leaves it.
- A drag that starts with Shift or Command on something selected moves the selection; on the SVG canvas it takes that out of the selection and starts no drag.
- A name being typed is finished by a click on anything beside the canvas, which also does what it does; on the SVG canvas the first click there only finishes the name.
- A refused name does not hold the keyboard: a click beside the canvas goes where it went, and an undo, a delete, the menu or another model lets the name go, with a new element kept under the name it was drawn with.
  On the SVG canvas the field keeps the keyboard until the name is put right or given up.
- An undo while a name is typed takes that name back, and with it an element that was being given its first one; on the SVG canvas it takes back the edit before and leaves the name open.
- Making an element and naming it is one step of undo, also for a flow, and an element whose first name is given up was never sent.
- A double click on an alias's name renames the variable it stands for; on the SVG canvas it changes nothing.
- The wheel's button pans; on the SVG canvas it does what the first button does.
- The engine would have a group selected, dragged and deleted by its outline, without what is in it.
  Neither canvas does (P12), and what a group should do is for the owner to decide.

## Open for a decision, on both canvases

- A link let go a few pixels off the middle of its target is bent through the point where it was let go, and so close to the target that is nearly a half circle.
  Letting go on a target could give a straight link instead, to be bent afterwards by its line.
