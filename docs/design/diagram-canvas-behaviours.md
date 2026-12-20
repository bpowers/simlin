# What a person can do on a diagram

What a person sees of a diagram in the web editor and can do on it, so that nothing of it is lost by accident.
The Editor paints the engine's scene on one canvas and edits a copy of the project through the engine: what is drawn, what a press is on, and what a drag or a drop makes of the diagram are `simlin-diagram`'s and `simlin-edit`'s, and the canvas is `src/diagram/scene-canvas/`.

`src/diagram/tests/diagram-behaviours.test.tsx` does the entries by a person's hands on the Editor with a real engine, each test named by its entry, and after every step holds what is drawn to what the engine draws afresh.
The journeys in `src/app/e2e/diagram-editor.spec.ts` do the most of it in Chromium, Firefox and WebKit, with a mouse and with fingers, and hold what is painted of real models to the engine's own picture of them.
Under an entry, "Tested: also" names what holds it besides, and "Tested" what does where that test does not, in `src/diagram/tests/` unless another directory is named.

The rules behind the entries are in [the editing core's design](/docs/design-plans/2026-09-10-diagram-editing-core.md) (invariants G1 to G8, M1 to M3, E1 to E6) and [the engine's](/docs/design-plans/2026-09-12-editing-core-in-rust.md); the geometry of every kind of drag is fuzzed in `src/simlin-edit`.

## Drawing

- **D1. Elements.** Groups, links, flows, stocks, clouds, modules, auxiliaries and aliases are drawn in the layers and with the shapes, sizes and label places of `docs/design/diagram-scene.md`.
  Tested: `scene-canvas-paint.test.ts`, every kind of shape; `src/simlin-diagram/src/scene_tests.rs`, where each is.
- **D2. Arrayed variables** are drawn as three copies, offset by 3.
  Tested: `scene-canvas-paint.test.ts`, `src/simlin-diagram/src/scene_tests.rs`.
- **D3. Labels** break where the name does, sit on a soft halo, and are in the light Roboto.
  Tested: `scene-canvas-paint.test.ts`; the breaks and places, `src/simlin-diagram`.
- **D4. Names** show underscores as spaces and leave out quotes around the whole name.
  Tested: `src/simlin-diagram/src/common.rs`, `editor-names-engine.test.ts`.
- **D5. Sparklines.** A stock, flow, auxiliary or alias with results of the last run draws them in its shape, an arrayed one a line for each element, in eight colours, on one scale that includes 0.
  A line is drawn at 0.
  Only the root model's variables have results.
  Tested: what reaches the canvas, `project-controller.test.ts`; where the lines are, `scene-canvas-sparkline.test.ts`; that they are drawn, `scene-canvas-paint.test.ts`.
- **D6. Warning dots.** An orange dot on a stock, flow or auxiliary with an equation error, a unit error, an advisory or a drawn link that its equation disagrees with, and on a module with one if any module of the model has inputs wired.
  Tested: which variables and modules have one, `project-controller-connector-sync.test.ts`, `connector-sync.test.ts`, `module-creation.test.ts`; that it is drawn, `diagram-behaviours.test.tsx`.
- **D7. Selected** elements and their labels are in the selection colour, a selected link is twice as thick, and a selected group's outline is.
  Tested: `scene-canvas-paint.test.ts`.
- **D8. A drop target** under a dragged flow end or link is outlined in green when the drop is allowed and in red when not, also when it is reached through its alias.
  Tested: `diagram-behaviours.test.tsx`, `scene-canvas-paint.test.ts`.
- **D9. The name being edited** is not drawn under its editor.
  Tested: `diagram-behaviours.test.tsx`, `scene-canvas-paint.test.ts`.
- **D10. Damaged data.** A flow or link with an end that is not in the view, or a cloud without its flow, is left out; the rest is drawn.
  Tested: `src/simlin-diagram/src/scene_tests.rs`.
- **D11. Colours** are the theme's tokens, so a dark host gets a dark diagram, and two editors on a page can have different themes.
  Tested: `src/app/e2e/diagram-editor.spec.ts`, `src/notebook-widget/e2e/widget.spec.ts`.
- **D12. A drag redraws** only what changes, and unchanged elements keep their drawing.
  Tested: `scene-canvas-picture.test.ts`; how fast that is on the largest model, `src/notebook-widget/e2e/diagram-editing-perf.spec.ts`.
- **D13. A still picture** (`StaticDiagram`, and so the `sd-model` embed) draws the diagram to its own bounds, in the light theme's colours, and answers to nothing.
  On paper it is whole, as wide as there is room.
  In someone's page it stands on a line of text of its own, so its place is a little higher than it is, whatever the page's text; one with nothing in it is 150 pixels high.
  Tested: `static-diagram.test.tsx`, `src/app/e2e/embed.spec.ts`.
- **D14. The pointer** becomes a hand over an end of a flow or link that can be taken hold of.
  Tested: `diagram-behaviours.test.tsx`.
- **D15. A painted diagram is painted again** when the browser took back what was painted, when the page is seen again, and when it is on another screen, as fine as that is.
  Tested: `scene-canvas-editor.test.tsx`.
- **D16. On paper** there is the diagram alone, without the buttons and panels: what the window shows of it, in its own shape, as fine as the printer, with its results and warnings, in the light theme's colours.
  Tested: `scene-canvas-editor.test.tsx`; the paper itself, `src/app/e2e/diagram-editor.spec.ts`, in Chromium, which alone prints for a test.
- **D17. While it loads** for more than a second, the editor says so in the diagram's place.
  Tested: `scene-canvas-editor.test.tsx`, `src/app/e2e/diagram-editor.spec.ts`.

## Pressing

- **P1. The empty canvas** starts a selection box with a mouse or pen, and pans with one finger or with Shift held.
- **P2. A click on the empty canvas,** or a finger's tap, clears the selection, and so closes the details panel.
  Tested: also `editor-selection-invariant.test.ts`.
- **P3. The selection box** shows what it holds while it is dragged; an element is in it when its center is, an auxiliary also when its circle meets it; a group never is.
- **P4. A click on an element,** or on its name, selects it and opens its details; on one of several selected, it selects that one alone.
- **P5. Shift, Ctrl or Cmd** adds an element to the selection or takes it out; a drag that starts so on something selected moves the selection.
- **P6. A click is not a drag:** movement of up to 5 pixels on the screen previews and changes nothing.
- **P7. A label's double click** opens its name for editing, the second click within half a second of the first; a wobble between the clicks does not spoil it.
  On an alias it opens the name of the variable it stands for.
- **P8. A module's double click** opens its model, also while an undo is under way; a module without a model stays shut.
  Tested: also what opening does, `module-navigation-ui.test.tsx`.
- **P9. A second finger** drops what the first one was doing and starts a pinch; a third is ignored; any other second pointer drops the gesture.
- **P10. While an undo or redo is under way** presses do nothing.
  Tested: also `editor-keyboard.test.ts`.
- **P11. A click moves the keyboard's focus** onto the canvas, so a field that was being typed in is done, and keys go to this editor.
  Tested: also `editor-keyboard-scoping.test.ts`.
- **P12. A group** is drawn and is nothing to a press: it is not selected, dragged or deleted, and a press on its outline is one on what is under it.
- **P13. A right click** selects what it is on, or clears the selection, and opens the browser's menu.
- **P14. A press near** an element, or near a flow's or link's end, is on it: within 4 pixels with a mouse, 8 with a pen and 22 with a finger.
  Tested: `scene-canvas-editor.test.tsx`; the rule, `src/simlin-edit/src/editing/hit_tests.rs`.
- **P15. The wheel's button** pans, and a mouse's fourth and fifth do nothing.

## Dragging

- **G1. The selection moves together,** flows between moved and unmoved elements are routed again, and links follow.
- **G2. A flow's valve** slides along its pipe.
- **G3. A flow's pipe** pushed across itself bends, and straightens when pushed back; which of G2 and G3 it is, the first 5 pixels decide.
- **G4. Either end of a flow** (by its arrowhead, its source end or its cloud) is let go on a stock, which joins them, or on nothing, which makes a cloud.
- **G5. A cloud** in a larger selection moves with it.
- **G6. A link's arrowhead** is let go on another variable; let go on nothing or on its own source it goes back.
- **G7. A selected link** is bent by its line, and becomes straight near the straight line.
- **G8. A label** goes to the side of its element that the pointer is on.
- **G9. A drop that is not allowed** changes nothing: a flow back into its own stock, a second link between the same two, an end on a stock without a variable, a move that no pipe can follow.
- **G10. Escape** gives up a drag, and so does a lost release, a cancelled pointer, an undo that lands, or a change to the diagram from elsewhere; a refresh that changes nothing in the diagram does not.
  Tested: also a change from elsewhere, `scene-canvas-session.test.ts`.
- **G11. A drag goes on outside the canvas,** and scrolling during it keeps the element under the pointer.
- **G12. What a person dragged is kept** while the edit is on its way to the engine, and goes back if the engine refuses it, with one message that says how many later edits went with it.
  Tested: also `editor-engine-races.test.tsx`, `scene-canvas-session.test.ts`, `project-controller.test.ts`.

## Making and naming

- **N1. The stock, variable and module tools** make an element where the canvas is pressed, or where the press is dragged to, and ask for its name.
  A tool stays in hand after what it made, for the next one.
  The element is in the diagram, under its default name, as soon as it is placed.
- **N2. The flow tool** draws from a stock or from nothing, to a stock or to nothing, and asks for a name.
- **N3. The link tool** draws from a variable, a module or an alias to a variable, a flow or a module, and stays in hand after a press on nothing, from where a mouse draws a selection box and a finger pans.
- **N4. A tool pressed where it means nothing** is put down, and the press is an ordinary one.
- **N5. The first name** offered is "New Variable", "New Stock", "New Module" or "New Flow", with a number when taken, counting names of edits still on their way.
  Tested: also `editor-engine-races.test.tsx`.
- **N6. The name editor** opens over the label at the canvas's zoom with all of the name selected.
  Enter is done, Shift and Enter breaks the line, Escape gives up, a press elsewhere or another tool is done.
  Tested: also how it opens and fits, `scene-canvas-editor.test.tsx`, `src/app/e2e/diagram-editor.spec.ts`.
- **N7. Giving up a new element's first name** leaves no element: making one and naming it is one step of undo, and one whose first name is given up was never sent.
- **N8. A name that is taken** is refused in the editor, which stays open and has the keyboard after a press on the canvas.
  Tested: also the keyboard, `src/app/e2e/diagram-editor.spec.ts`.
- **N9. Names are kept as typed,** trimmed, without blank lines; an empty one gives up; one closed as it was opened renames nothing; one with a period is stored in quotes.
  Tested: also `names.test.ts`, `editor-names-engine.test.ts`.
- **N10. A name editor whose element is gone** closes quietly.
- **N11. Whatever comes next finishes a name:** a click beside the canvas does so and does what it does; an undo takes the name back, and with it an element that was being given its first one.
  A refused name does not hold the keyboard: an undo, a delete, the menu or another model lets it go, with a new element kept under the name it was drawn with.
  Tested: `scene-canvas-editor.test.tsx`, `src/app/e2e/leaving.spec.ts`.

## Looking around

The arithmetic is `scene-canvas/viewport.ts`, and `viewport.test.ts` tests each function.

- **V1. The wheel** pans, by pixels, lines or pages; with Ctrl or Cmd, and by a trackpad's pinch, it zooms about the pointer, doubling every 100.
- **V2. Safari's own pinch gesture** is kept from zooming the page.
  No test runs in Safari itself.
- **V3. Two fingers** zoom and move what is under them.
- **V4. A pan let go in motion** runs on and slows down; a press or a wheel takes over from where it is.
- **V5. Zoom** stays between 0.2 and 5; a stored value outside that is read as 1 and stored so.
  Tested: also `scene-canvas-editor.test.tsx`.
- **V6. The host is told once,** when a pan, coast, pinch or burst of wheel events has settled, never for each frame, and it is not an edit.
  Tested: also `editor-viewport.test.ts`, `project-controller.test.ts`.
- **V7. A window moved by the host** (a search result, a module opened or closed, the zoom buttons) is taken at once and ends a pan or pinch under way.
- **V8. Opening** puts the diagram's middle at the part of the window it was at when stored, or in the center when nothing is stored.
  Tested: also `scene-canvas-editor.test.tsx`.
- **V9. A diagram that would be almost out of sight** when opened is centered, once, and not when the host carried the window over.
  Tested: also `scene-canvas-editor.test.tsx`, `editor-viewport.test.ts`.
- **V10. A resize** moves the diagram by a quarter of the change, or leaves it to the pan under way; a canvas that is hidden or taken off the page has not been resized.
- **V11. Undo and redo** leave the window where it is.
  Tested: also `project-controller.test.ts`.

## Keys

The Editor owns the keys; the canvas owns those of its name editor and Escape during a drag.

- **K1. Delete and Backspace** delete the selection, and what cannot be without it: links and aliases of what went, clouds of a deleted flow; a flow that lost its stock gets a cloud.
  Tested: also `editor-keyboard.test.ts`.
- **K2. Escape** puts down the tool, and with none in hand clears the selection.
  Tested: also `editor-keyboard.test.ts`.
- **K3. Undo and redo** by Ctrl or Cmd with Z, with Shift and Z, or by Ctrl with Y; refused while a press is held.
  Tested: also `keyboard-shortcuts.test.ts`, `editor-keyboard-scoping.test.ts`.
- **K4. With several editors on a page** a key belongs to the one that has the focus, or was last touched.
  Tested: `editor-key-scope.test.ts`, `editor-keyboard-scoping.test.ts`.

## Read only

- **R1. A viewer, and anyone in a library model,** can select, look around, open modules and read details; nothing drags, no name opens, no tool is offered, no key deletes.
  Tested: also `editor-readonly-gating.test.ts`.
- **R2. The Editor turning read only** in the middle of anything leaves nothing that could still edit.
  Tested: `editor-readonly-gating.test.ts`.

## What the host is told

- **H1.** The selection, each time it changes; the window, once it settles; a request for the details panel; a tool put down; a module opened.
  An edit goes to the controller, once, as the engine planned it.
- **H2. It mounts, unmounts and mounts again** (React's strict mode) without leaving a listener, a timer or an animation.
  Tested: `scene-canvas-editor.test.tsx`, `editor-unmount.test.ts`.
- **H3. It fits any box,** and nothing in it is placed by the browser's window.
  Tested: `editor-embeddable-css.test.ts`, `src/notebook-widget/e2e/widget.spec.ts`.

## Not drawn or not done today

A link's polarity and a link of several points are stored and not drawn; arrow keys do not move the selection; a screen reader is told what is in the diagram, and nothing of how it hangs together.

## When it cannot be shown

- **B1. When the engine on the page's thread breaks down,** what was drawn stays, and answers to nothing, until the project can be opened again.
  A press that comes to nothing by it is told of, once.
  A name being typed is not lost: the change is made then, with the new element if it was the first name of one.
- **B2. When that fails too, or it breaks down a few times with nothing done in between,** a notice says so where the diagram was, with a Reload once everything is saved.
  It says that all the work is saved, or that all of it is but for the last thing done, which was not.
  The rest of the editor goes on, and an undo of what could not be drawn, or another model, brings the diagram back.
  Tested: B1 and B2, `scene-canvas-session.test.ts`, `scene-canvas-editor.test.tsx`, `src/app/e2e/diagram-editor.spec.ts`.

## Open for a decision

- A link let go a few pixels off the middle of its target is bent through the point where it was let go, and so close to the target that is nearly a half circle.
  Letting go on a target could give a straight link instead, to be bent afterwards by its line.
- The engine would have a group selected, dragged and deleted by its outline, without what is in it.
  The canvas does not (P12), and what a group should do is not decided.
