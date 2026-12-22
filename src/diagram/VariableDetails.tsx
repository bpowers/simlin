// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import * as React from 'react';
import { flushSync } from 'react-dom';

import { LineChart, ChartSeries } from './LineChart';
import { createEditor, Descendant, Editor, NodeEntry, Range, Text, Transforms } from 'slate';
import { withHistory } from 'slate-history';
import { Editable, ReactEditor, RenderLeafProps, Slate, withReact } from 'slate-react';
import Button from './components/Button';
import { Tabs, Tab } from './components/Tabs';
import katex from 'katex';
import { Dark2 } from './colors';

import {
  ViewElement,
  Variable,
  GraphicalFunction,
  EquationError,
  UnitError,
  variableEquation,
  variableGf,
} from '@simlin/core/datamodel';

import { defined, Series } from '@simlin/core/common';
import {
  plainDeserialize,
  plainSerialize,
  type CustomEditor,
  type CustomElement,
  type FormattedText,
} from './slate-text';
import {
  caretOffsetForClick,
  caretOffsetWithinSpan,
  chooseSpanForClick,
  RenderedGlyph,
  SpanBox,
} from './equation-caret';
import {
  byteOffsetToUtf16,
  highlightRangeForField,
  highlightSpansForLines,
  slatePointForOffset,
} from './equation-highlight';
import { LookupEditor } from './LookupEditor';
import { elementEquations, equationFieldText, equationNote, variableDetailsView } from './variable-details-display';
import { isNewlineChord } from './keyboard-shortcuts';
import { errorCodeDescription } from '@simlin/engine';

import styles from './VariableDetails.module.css';

interface VariableDetailsProps {
  variable: Variable;
  viewElement: ViewElement;
  getLatexEquation?: (ident: string) => Promise<string | undefined>;
  onDelete: (ident: string) => void;
  // May resolve whether the submission landed; a submission that did not land
  // is no longer the field's base (see draftText).
  onEquationChange: (
    ident: string,
    newEquation: string | undefined,
    newUnits: string | undefined,
    newDoc: string | undefined,
  ) => Promise<boolean> | void;
  onTableChange: (ident: string, newTable: GraphicalFunction | null) => void;
  activeTab: number;
  onActiveTabChange: (newActiveTab: number) => void;
  // Inspection-only mode (issue #935): the panel still shows the equation
  // preview, chart, units, docs, and lookup shape, but every editing
  // affordance is inert -- the Slate fields are non-editable, the preview
  // click does not open the raw editor, and the Delete/Cancel/Save row and
  // lookup editing are hidden. The Editor keys this panel on the flag, so a
  // mid-session flip remounts (re-seeds) it rather than toggling in place.
  readOnly?: boolean;
  // Registers this panel's draft commit with the host; returns the
  // unregistration. A canvas press does not blur the panel (the canvas prevents
  // the default focus change), so the host flushes the draft through this
  // before the press starts a gesture, putting the draft's edit ahead of the
  // gesture's. The flush returns true when it submitted a changed draft.
  registerDraftFlush?: (flush: () => boolean) => () => void;
  // Reports whether a field holds a draft (see draftText), and false on unmount.
  // The host holds the panel's key while it does, so a landed edit does not
  // remount the panel over text the user has not submitted, or has submitted
  // but that has not landed yet.
  onDraftStateChange?: (hasDraft: boolean) => void;
  // The host's latest pending submission for this element, by field, read at
  // mount. A panel reopened while its own submission is in flight seeds those
  // fields from it (so it never shows the text the submission replaced) and
  // takes it as their base, falling back as for its own submissions if it does
  // not land.
  pendingSubmission?: PendingSubmission;
}

/** A submitted field's text and whether its edit landed. */
export type PendingSubmission = Partial<
  Record<keyof DraftFields<string>, { readonly text: string; readonly landed: Promise<boolean> }>
>;

// A field's DRAFT: its text when that differs from the field's BASE, else
// undefined. The base is what this panel last submitted for the field, or the
// text the field was seeded with when nothing was submitted.
//
// Measuring against the base, not against the seeded or committed text, is
// what keeps two things apart:
//  - a field the user never touched equals its base, so it is never echoed --
//    even when the held panel fell behind committed content (a rename rewrote
//    a name the equation references) and submitting it would revert that;
//  - a field changed back after a submission (typed, flushed, then cleared
//    while the edit is in flight) differs from its base, so it is a draft and
//    holds the key, even though it equals the seeded or pre-landing committed
//    text -- otherwise the in-flight edit would land over it with no notice.
// A submission that does not land stops being the base: the field's base
// becomes its committed text then, so the text is a draft again to retry.
export function draftText(text: string, baseText: string): string | undefined {
  return text !== baseText ? text : undefined;
}

/** The texts of a pending submission, as bases. */
export function pendingTexts(
  pending: PendingSubmission | undefined,
): Partial<Record<keyof DraftFields<string>, string>> {
  const texts: Partial<Record<keyof DraftFields<string>, string>> = {};
  for (const field of ['equation', 'units', 'docs'] as const) {
    const entry = pending?.[field];
    if (entry !== undefined) {
      texts[field] = entry.text;
    }
  }
  return texts;
}

/**
 * Subscribe a panel that seeded from a pending submission to that submission's
 * outcome: each field whose edit does not land falls back as for the panel's
 * own submissions (basesAfterFailedSubmission). A panel effect.
 */
export function fallBackOnFailedPending(
  pending: PendingSubmission | undefined,
  alive: { readonly current: boolean },
  committed: { readonly current: DraftFields<string> },
  setBases: (
    update: (
      prev: Partial<Record<keyof DraftFields<string>, string>>,
    ) => Partial<Record<keyof DraftFields<string>, string>>,
  ) => void,
): void {
  for (const field of ['equation', 'units', 'docs'] as const) {
    const entry = pending?.[field];
    void entry?.landed.then((ok) => {
      if (!ok && alive.current) {
        setBases((prev) => basesAfterFailedSubmission(prev, { [field]: entry.text }, committed.current));
      }
    });
  }
}

/** The panel fields a draft can live in. */
export type DraftFields<T> = { readonly equation: T; readonly units: T; readonly docs: T };

/**
 * The bases after a submission settles as not landed: each field the
 * submission set, and whose base is still that submission's text, falls back to
 * its committed text.
 */
export function basesAfterFailedSubmission(
  bases: Partial<Record<keyof DraftFields<string>, string>>,
  submission: Partial<Record<keyof DraftFields<string>, string>>,
  committed: DraftFields<string>,
): Partial<Record<keyof DraftFields<string>, string>> {
  const next = { ...bases };
  for (const field of ['equation', 'units', 'docs'] as const) {
    const submitted = submission[field];
    if (submitted !== undefined && next[field] === submitted) {
      next[field] = committed[field];
    }
  }
  return next;
}

function stringFromDescendants(children: Descendant[]): string {
  return plainSerialize(children);
}

function descendantsFromString(equation: string): CustomElement[] {
  return plainDeserialize('equation', equation);
}

// Replace a Slate editor's entire document. `<Slate initialValue>` is
// uncontrolled after mount, so resetting the React state that seeded it does
// NOT revert the visible content -- the editor must be mutated directly. Used
// by the discard (Cancel/Escape) path so the on-screen text snaps back to the
// original. Deselect first so a caret sitting at a now-out-of-range path cannot
// throw while the old nodes are removed, then swap the document wholesale inside
// a single non-normalizing batch.
//
// Then clear the undo/redo history. The editors are `withHistory`, so the
// discard's own transforms -- and the keystrokes they undo -- are otherwise
// recorded as ordinary history; a single Cmd+Z would invert the revert and
// resurrect the abandoned text (which a later blur would then commit).
// `withoutSaving` is not enough: it would keep the discard out of history but
// leave the original keystrokes in `undos`, so undo would still bring the text
// partway back. Resetting `history` wholesale is safe -- after a discard the
// document equals the original, so there is nothing meaningful left to undo.
function resetEditorDocument(editor: CustomEditor, nodes: CustomElement[]): void {
  Editor.withoutNormalizing(editor, () => {
    Transforms.deselect(editor);
    for (let i = editor.children.length - 1; i >= 0; i--) {
      Transforms.removeNodes(editor, { at: [i] });
    }
    Transforms.insertNodes(editor, nodes, { at: [0] });
  });
  editor.history = { undos: [], redos: [] };
}

// The error/warning underline of one field as a Slate `decorate` function over
// the field's live document. Decorated from props at render rather than
// seeded into the document as marks: the panel keeps its editors across edits
// that change only the variable's errors (the Editor's panel key excludes
// errors, so a landing edit that breaks this variable's equation does not
// discard a draft), and the highlight follows the props when they change. The
// engine's offsets describe the committed text, so the underline applies only
// while the field shows exactly that text; a dirty draft is not underlined.
function fieldDecorate(
  committedText: string,
  currentText: string,
  errors: readonly EquationError[] | undefined,
  unitErrors: readonly UnitError[] | undefined,
  isUnits: boolean,
): (entry: NodeEntry) => Range[] {
  if (currentText !== committedText) {
    return () => [];
  }
  const range = highlightRangeForField(committedText, errors, unitErrors, isUnits);
  if (range === undefined) {
    return () => [];
  }
  // One Slate element per line, each holding one text node: path [line, 0].
  const lines = highlightSpansForLines(committedText, range);
  return ([node, path]) => {
    if (!Text.isText(node) || path.length !== 2 || path[1] !== 0) {
      return [];
    }
    const spans = lines[path[0]];
    if (spans === undefined) {
      return [];
    }
    const out: Range[] = [];
    let offset = 0;
    for (const span of spans) {
      const end = offset + span.text.length;
      if (span.error || span.warning) {
        out.push({
          anchor: { path, offset },
          focus: { path, offset: end },
          ...(span.error ? { error: true } : { warning: true }),
        } as Range);
      }
      offset = end;
    }
    return out;
  };
}

// KaTeX needs `trust` enabled to honor `\htmlData`. Scope it to that one
// command so a user identifier that smuggled in a `\href`/`\url`/etc. is still
// rejected; `\htmlData` only emits inert `data-*` attributes.
const katexTrust = (context: { command: string }): boolean => context.command === '\\htmlData';

// KaTeX warns on the console of each `\htmlData`, as LaTeX has no such command.
const katexStrict = (code: string): 'ignore' | 'warn' => (code === 'htmlExtension' ? 'ignore' : 'warn');

// Walk the rendered KaTeX subtree under `root` and return each visible glyph
// with its on-screen box. KaTeX often packs several characters into one span,
// so each character is measured with a one-character Range. Text inside the
// MathML accessibility mirror (`.katex-mathml`, clipped to a 1px box) is
// skipped -- it would yield bogus rects. This is the imperative-shell
// counterpart to the pure caret-mapping logic in equation-caret.ts. `root` is
// either the whole preview <div> (fallback path) or a single
// `\htmlData{eqnloc=…}` span (annotation path).
function collectRenderedGlyphs(root: Element): RenderedGlyph[] {
  const glyphs: RenderedGlyph[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    if (node.parentElement?.closest('.katex-mathml')) {
      continue;
    }
    const text = node.nodeValue ?? '';
    for (let i = 0; i < text.length; i++) {
      const range = document.createRange();
      range.setStart(node, i);
      range.setEnd(node, i + 1);
      const r = range.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) {
        continue;
      }
      glyphs.push({ char: text[i], left: r.left, right: r.right, top: r.top, bottom: r.bottom });
    }
  }
  return glyphs;
}

// Parse a `data-eqnloc`/`data-oploc` attribute value ("START_END", emitted by
// the engine's annotated LaTeX) into a `[start, end)` byte range.
function parseLocAttr(value: string | undefined): readonly [number, number] | undefined {
  if (value === undefined) {
    return undefined;
  }
  const m = /^(\d+)_(\d+)$/.exec(value);
  return m ? [Number(m[1]), Number(m[2])] : undefined;
}

// Map a click on the equation preview to a caret offset in `equationStr`.
// Primary path: gather every source-annotated span under the preview
// (`data-eqnloc` for a syntax node, `data-oploc` for an operator gap) and pick
// the one the click belongs to by geometry (`chooseSpanForClick` -- the
// smallest box containing the point), then resolve within it. Geometry rather
// than DOM ancestry (`Element.closest`) is deliberate: a click on KaTeX layout
// chrome that carries no annotation of its own -- a fraction bar, or the
// `\frac` v-list wrapper that overlays the denominator row -- has only the
// whole composite (`a/b`) as an annotated ancestor, so ancestry-based lookup
// would map the click by a coarse interpolation across the entire equation
// instead of into the operand the pixel sits in. Note the consequence: when
// any annotation exists, every click -- even one in padding outside all
// annotated boxes -- resolves via the nearest annotated span, so the
// glyph-box fallback below only runs for annotation-free renders (the engine
// produced no LaTeX; the preview shows raw text) -- or, if KaTeX rendered
// nothing measurable, a coarse proportional mapping over the preview's
// content box.
function caretOffsetForPreviewClick(host: HTMLElement, clientX: number, clientY: number, equationStr: string): number {
  // eqnloc/oploc carry byte offsets into the equation; convert to UTF-16
  // indices before mapping the click.
  const candidates: Array<{
    el: HTMLElement;
    spanStart: number;
    spanEnd: number;
    isOperatorGap: boolean;
    box: SpanBox;
  }> = [];
  for (const el of host.querySelectorAll<HTMLElement>('[data-eqnloc],[data-oploc]')) {
    const isOperatorGap = el.dataset.oploc !== undefined;
    const range = parseLocAttr(isOperatorGap ? el.dataset.oploc : el.dataset.eqnloc);
    if (!range) {
      continue;
    }
    const r = el.getBoundingClientRect();
    candidates.push({
      el,
      spanStart: byteOffsetToUtf16(equationStr, range[0]),
      spanEnd: byteOffsetToUtf16(equationStr, range[1]),
      isOperatorGap,
      box: { left: r.left, right: r.right, top: r.top, bottom: r.bottom },
    });
  }
  if (candidates.length > 0) {
    const idx = chooseSpanForClick(
      candidates.map((c) => c.box),
      clientX,
      clientY,
    );
    if (idx >= 0) {
      const chosen = candidates[idx];
      const glyphs = collectRenderedGlyphs(chosen.el);
      return caretOffsetWithinSpan(
        glyphs,
        clientX,
        clientY,
        equationStr,
        chosen.spanStart,
        chosen.spanEnd,
        chosen.isOperatorGap,
      );
    }
  }
  const glyphs = collectRenderedGlyphs(host);
  if (glyphs.length > 0) {
    return caretOffsetForClick(glyphs, clientX, clientY, equationStr);
  }
  const rect = host.getBoundingClientRect();
  const style = window.getComputedStyle(host);
  const padLeft = parseFloat(style.paddingLeft || '0');
  const padRight = parseFloat(style.paddingRight || '0');
  const usableWidth = Math.max(1, rect.width - padLeft - padRight);
  const clickX = Math.max(0, Math.min(usableWidth, clientX - rect.left - padLeft));
  return Math.max(0, Math.min(equationStr.length, Math.round((clickX / usableWidth) * equationStr.length)));
}

export function VariableDetails(props: VariableDetailsProps): React.ReactElement {
  const { variable, viewElement, onDelete, onEquationChange, onTableChange, activeTab } = props;
  const readOnly = !!props.readOnly;
  const committedEquation = variableEquation(variable);
  // A per-element variable: its equations are listed, and there is no equation
  // field to edit or submit.
  const perElement = committedEquation?.type === 'arrayed' ? committedEquation : undefined;
  // The engine renders LaTeX for a scalar's equation only (an arrayed one's is a
  // placeholder), so an apply-to-all variable's preview shows its text.
  const getLatexEquation = committedEquation?.type === 'scalar' ? props.getLatexEquation : undefined;

  // Prefix for the error/warning row ids that aria-describedby on the
  // equation/units editors points at. React.useId (not the variable ident)
  // because idents aren't guaranteed unique across panels: several sd-model
  // embeds on one page can each show a details panel.
  const fieldIdPrefix = React.useId();

  // Seed the Slate editors and their contents from props exactly once per mount
  // (lazy useState initializers), mirroring the old constructor. The Editor keys
  // this panel on the variable's committed editable content, so a landed edit to
  // this variable remounts the panel and re-seeds it -- there is deliberately NO
  // prop-sync effect for these fields, which would fight that keyed-remount
  // invariant (see diagram/CLAUDE.md "Details panels are keyed by the selected
  // variable's committed content"). The latex fields below ARE prop-driven (on
  // viewElement.ident) because selecting a different variable without an
  // intervening content edit does not remount the panel.
  const [equationEditor] = React.useState<CustomEditor>(
    () => withHistory(withReact(createEditor())) as unknown as CustomEditor,
  );
  const pendingAtMount = React.useRef(props.pendingSubmission);
  const [equationContents, setEquationContents] = React.useState<Descendant[]>(() =>
    descendantsFromString(pendingAtMount.current?.equation?.text ?? equationFieldText(variable)),
  );
  const [unitsEditor] = React.useState<CustomEditor>(
    () => withHistory(withReact(createEditor())) as unknown as CustomEditor,
  );
  const [unitsContents, setUnitsContents] = React.useState<Descendant[]>(() =>
    descendantsFromString(pendingAtMount.current?.units?.text ?? variable.units),
  );
  const [notesEditor] = React.useState<CustomEditor>(
    () => withHistory(withReact(createEditor())) as unknown as CustomEditor,
  );
  const [notesContents, setNotesContents] = React.useState<Descendant[]>(() =>
    descendantsFromString(pendingAtMount.current?.docs?.text ?? variable.documentation),
  );
  const [editingEquation, setEditingEquation] = React.useState<boolean>(
    () => !!(variable.errors && variable.errors.length > 0),
  );
  const [latexEquation, setLatexEquation] = React.useState<string | undefined>(undefined);
  // The texts the fields were seeded with, and what this panel last submitted
  // for each (see draftText).
  const [seeded] = React.useState(() => ({
    equation: equationFieldText(variable),
    units: variable.units,
    docs: variable.documentation,
  }));
  const [submitted, setSubmitted] = React.useState<Partial<Record<keyof DraftFields<string>, string>>>(() =>
    pendingTexts(pendingAtMount.current),
  );
  const committedTexts: DraftFields<string> = {
    equation: equationFieldText(variable),
    units: variable.units,
    docs: variable.documentation,
  };
  const committedRef = React.useRef(committedTexts);
  committedRef.current = committedTexts;
  const alive = React.useRef(true);
  React.useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  React.useEffect(() => fallBackOnFailedPending(pendingAtMount.current, alive, committedRef, setSubmitted), []);
  const drafts = {
    equation:
      perElement === undefined
        ? draftText(stringFromDescendants(equationContents), submitted.equation ?? seeded.equation)
        : undefined,
    units: draftText(stringFromDescendants(unitsContents), submitted.units ?? seeded.units),
    docs: draftText(stringFromDescendants(notesContents), submitted.docs ?? seeded.docs),
  };
  // Independent of readOnly: a read-only panel's fields cannot change, and the
  // host renders a panel read-only while an undo/redo is queued without that
  // releasing a draft it holds.
  const hasDraft = drafts.equation !== undefined || drafts.units !== undefined || drafts.docs !== undefined;
  const onDraftStateChange = props.onDraftStateChange;
  React.useEffect(() => {
    onDraftStateChange?.(hasDraft);
  }, [hasDraft, onDraftStateChange]);
  React.useEffect(() => () => onDraftStateChange?.(false), [onDraftStateChange]);

  const equationDecorate = React.useMemo(
    () =>
      fieldDecorate(
        equationFieldText(variable),
        stringFromDescendants(equationContents),
        variable.errors,
        variable.unitErrors,
        false,
      ),
    [variable, equationContents],
  );
  const unitsDecorate = React.useMemo(
    () =>
      fieldDecorate(variable.units, stringFromDescendants(unitsContents), variable.errors, variable.unitErrors, true),
    [variable, unitsContents],
  );

  // Monotonic request id and mounted flag for the loadLatex race guard, mirroring
  // the class's `_latexRequestId`/`_mounted` instance fields. Refs (not state)
  // because they gate async continuations and must never themselves re-render.
  const latexRequestId = React.useRef(0);
  const mounted = React.useRef(false);

  // The outer panel element, used to tell an intra-panel focus move (tabbing to
  // another field or to the Cancel/Save buttons) from focus genuinely leaving
  // the panel. Only the latter commits the in-progress edit on blur.
  const cardRef = React.useRef<HTMLDivElement>(null);

  // Stable references for the load effect so it depends only on viewElement.ident
  // (the class's componentDidMount + componentDidUpdate prev-ident comparison),
  // not on identity changes of the getLatexEquation callback or the viewElement
  // object. A new variable without an intervening content edit does NOT remount
  // this panel, so the latex must reload here rather than via the keyed remount.
  const getLatexEquationRef = React.useRef(getLatexEquation);
  getLatexEquationRef.current = getLatexEquation;
  const ident = viewElement.ident;

  React.useEffect(() => {
    mounted.current = true;

    const loadLatex = async (): Promise<void> => {
      const fn = getLatexEquationRef.current;
      if (!fn) return;
      if (!ident) return;

      const requestId = ++latexRequestId.current;
      // Clear any stale LaTeX up front so the preview falls back to plain text
      // while the new request is in flight (the class also set latexLoading here,
      // but that flag had no rendered effect; the undefined latexEquation is what
      // drives the plain-text fallback).
      setLatexEquation(undefined);
      try {
        const latex = await fn(ident);
        if (requestId !== latexRequestId.current || !mounted.current) return;
        setLatexEquation(latex);
      } catch {
        if (requestId !== latexRequestId.current || !mounted.current) return;
        setLatexEquation(undefined);
      }
    };

    void loadLatex();

    return () => {
      mounted.current = false;
    };
    // Keyed on `ident` only: this mirrors the class's componentDidMount plus the
    // componentDidUpdate prev-ident comparison. getLatexEquation is read through
    // a ref so a new callback identity does not re-fire the request.
  }, [ident]);

  const handleEquationChange = (equation: Descendant[]): void => {
    setEquationContents(equation);
  };

  const handleVariableDelete = (): void => {
    onDelete(defined(viewElement.ident));
  };

  const handleUnitsChange = (equation: Descendant[]): void => {
    setUnitsContents(equation);
  };

  const handleNotesChange = (equation: Descendant[]): void => {
    setNotesContents(equation);
  };

  // Discard every draft: each field goes back to its base -- what this panel
  // last submitted for it while that submission stands, else the text it was
  // seeded with (see draftText) -- so no field holds a draft afterwards and the
  // host's hold on the panel releases. Restoring the committed text instead
  // would make a field whose submission has not landed yet differ from its
  // base, and the next blur or canvas press would submit the committed text over
  // the pending save. Both the React state (which drives the preview and the
  // Save/Cancel enabled state) and the live Slate documents (uncontrolled after
  // mount) must be reset, or the visible editors would keep showing the
  // abandoned text. Shared by the Cancel button and the Escape key.
  const handleEquationCancel = (): void => {
    const equation = descendantsFromString(submitted.equation ?? seeded.equation);
    const units = descendantsFromString(submitted.units ?? seeded.units);
    const notes = descendantsFromString(submitted.docs ?? seeded.docs);
    resetEditorDocument(equationEditor, equation);
    resetEditorDocument(unitsEditor, units);
    resetEditorDocument(notesEditor, notes);
    setEquationContents(equation);
    setUnitsContents(units);
    setNotesContents(notes);
    setEditingEquation(false);
  };

  // Blur commits the in-progress edit only when focus actually leaves the panel
  // (to another control, another variable, or nowhere). A canvas press does not
  // blur the panel at all -- the canvas prevents the default focus change -- so
  // that path goes through registerDraftFlush instead. But a blur toward the
  // panel's own Cancel/Save buttons
  // or another field must NOT commit -- otherwise clicking or tabbing to Cancel
  // would save the very edit the user is discarding, and the button's own
  // pointerdown-preventDefault (which keeps focus on the editor for mouse/touch)
  // is not available on the keyboard path.
  const focusLeftPanel = (e: React.FocusEvent): boolean => {
    const next = e.relatedTarget as Node | null;
    const card = cardRef.current;
    return !next || !card || !card.contains(next);
  };

  const handleFieldBlur = (e: React.FocusEvent): void => {
    if (focusLeftPanel(e)) {
      handleEquationSave();
    }
  };

  // True when a changed draft was submitted.
  const handleEquationSave = (): boolean => {
    // Backstop: with the fields non-editable the contents cannot diverge from
    // the initial values, but a save must still never fire in read-only mode
    // (tab switches and blurs route through here unconditionally).
    if (readOnly || !hasDraft) {
      return false;
    }
    // Only the fields holding a draft: the rest echo committed content at dequeue.
    const submission = drafts;
    setSubmitted((prev) => ({
      ...prev,
      ...(submission.equation !== undefined ? { equation: submission.equation } : {}),
      ...(submission.units !== undefined ? { units: submission.units } : {}),
      ...(submission.docs !== undefined ? { docs: submission.docs } : {}),
    }));
    const landed = onEquationChange(defined(viewElement.ident), submission.equation, submission.units, submission.docs);
    void landed?.then((ok) => {
      if (!ok && alive.current) {
        setSubmitted((prev) => basesAfterFailedSubmission(prev, submission, committedRef.current));
      }
    });
    return true;
  };

  // The flush the host calls before a canvas press. It reads the draft through a
  // ref, so a registration made at mount commits the CURRENT text.
  const saveRef = React.useRef(handleEquationSave);
  saveRef.current = handleEquationSave;
  const registerDraftFlush = props.registerDraftFlush;
  React.useEffect(() => registerDraftFlush?.(() => saveRef.current()), [registerDraftFlush]);

  const formatValue = (value: number): string => {
    return value.toFixed(3);
  };

  const handleTabChange = (_event: React.SyntheticEvent, newValue: number): void => {
    // Switching tabs is a leave-the-editing-context action and must commit any
    // pending equation/units/notes edit, exactly like blur-away. The blur that
    // precedes this click is intra-panel (the tab strip is inside the card), so
    // the focusLeftPanel gate deliberately skipped it -- but the tab switch
    // unmounts the editors and the Lookup tab renders no Save/Cancel, so
    // without a commit here the pending edit would sit stranded and invisible
    // until the next keyed remount silently dropped it.
    handleEquationSave();
    if (!variable.errors || variable.errors.length === 0) {
      setEditingEquation(false);
    }
    props.onActiveTabChange(newValue);
  };

  const handleAddLookupTable = (): void => {
    const lookupIdent = defined(viewElement.ident);
    const gf: GraphicalFunction = {
      kind: 'continuous',
      xScale: { min: 0, max: 1 },
      yScale: { min: 0, max: 1 },
      xPoints: undefined,
      yPoints: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0],
    };
    onTableChange(lookupIdent, gf);
  };

  const renderLeaf = (leafProps: RenderLeafProps): React.ReactElement => {
    const leaf = leafProps.leaf as FormattedText;
    const isError = !!leaf.error;
    const isWarning = !!leaf.warning;
    const className = isError ? styles.eqnError : isWarning ? styles.eqnWarning : undefined;
    return (
      <span {...leafProps.attributes} className={className}>
        {leafProps.children}
      </span>
    );
  };

  const renderEquation = (): React.ReactElement => {
    const data: Readonly<Array<Series>> | undefined = variable.data;

    let yMin = 0;
    let yMax = 0;
    const chartSeries: ChartSeries[] = [];
    if (data) {
      const colors = Dark2;
      for (let i = 0; i < data.length; i++) {
        const dataset = data[i];
        const name = data.length === 1 ? 'y' : dataset.name;
        const points: Array<{ x: number; y: number }> = [];
        for (let j = 0; j < dataset.time.length; j++) {
          const y = dataset.values[j];
          points.push({ x: dataset.time[j], y });
          if (y < yMin) yMin = y;
          if (y > yMax) yMax = y;
        }
        chartSeries.push({
          name,
          color: colors[i % colors.length],
          points,
        });
      }
    }

    yMin = Math.floor(yMin);
    yMax = Math.ceil(yMax);

    // Save and Cancel act on drafts, so they are enabled exactly while one exists.
    const equationActionsEnabled = hasDraft;

    const detailsView = variableDetailsView(variable);
    // Unit errors are non-fatal warnings: the variable still simulates and has
    // data. They are rendered beneath the chart (or alongside equation errors)
    // rather than replacing the results.
    // The bare details string ("the equation computes to units 'x', but the
    // variable's specified units are 'y'") already says what went wrong; the
    // code description is the fallback for errors that carry no details.
    // Each warning/error row carries an id so the field it describes can
    // reference it via aria-describedby: the red/orange highlight alone is
    // color-only and never announced. Unit warnings describe the units field;
    // equation errors (below) describe the equation editor. The id lists are
    // exactly the rendered rows, so the references can never dangle.
    const unitWarnings = detailsView.unitWarnings.map((error, i) => (
      <div key={`unit-${i}`} id={`${fieldIdPrefix}-unit-warning-${i}`} className={styles.errorList}>
        unit error: {error.details ?? errorCodeDescription(error.code)}
      </div>
    ));
    const unitWarningIds =
      detailsView.unitWarnings.length > 0
        ? detailsView.unitWarnings.map((_, i) => `${fieldIdPrefix}-unit-warning-${i}`).join(' ')
        : undefined;
    const equationErrorIds =
      detailsView.equationErrors.length > 0
        ? detailsView.equationErrors.map((_, i) => `${fieldIdPrefix}-eqn-error-${i}`).join(' ')
        : undefined;

    // Sketch-connector drift is a non-fatal warning: the variable still
    // simulates, so it renders beside the chart like unit warnings rather than
    // replacing the results.
    const connectorWarnings = detailsView.connectorWarnings.map((warning, i) => (
      <div key={`connector-${i}`} className={styles.errorList}>
        {warning.kind === 'missingConnector'
          ? `equation uses ${warning.name} but no connector is drawn from it`
          : `connector from ${warning.name} is not used in the equation`}
      </div>
    ));

    // Engine advisories are non-fatal too. Their code is often the wire
    // Generic, so the details are the message.
    const advisories = detailsView.warnings.map((warning, i) => (
      <div key={`advisory-${i}`} className={styles.errorList}>
        warning: {warning.details ?? errorCodeDescription(warning.code)}
      </div>
    ));

    let chartOrErrors;
    if (!detailsView.showChart) {
      // Equation/compile errors mean the variable produced no valid data, so
      // the error list replaces the chart.
      const errorList = detailsView.equationErrors.map((error, i) => (
        <div key={`eqn-${i}`} id={`${fieldIdPrefix}-eqn-error-${i}`} className={styles.errorList}>
          error: {error.details ?? errorCodeDescription(error.code)}
        </div>
      ));
      chartOrErrors = [...errorList, ...unitWarnings, ...connectorWarnings, ...advisories];
    } else {
      chartOrErrors = (
        <>
          <LineChart height={300} series={chartSeries} yDomain={[yMin, yMax]} tooltipFormatter={formatValue} />
          {unitWarnings}
          {connectorWarnings}
          {advisories}
        </>
      );
    }

    // Only genuine equation/compile errors force the raw editor open (so the
    // highlight is visible); non-fatal unit warnings keep the preview, the
    // same way they keep the chart (see variableDetailsView).
    const showPreview = detailsView.equationErrors.length === 0 && !editingEquation;

    const equationStr = stringFromDescendants(equationContents);
    let latexHTML: string | undefined;
    if (showPreview && latexEquation !== undefined) {
      try {
        // `displayMode` so it renders block-style; `trust` (scoped to
        // \htmlData) so the engine's source-range annotations survive.
        latexHTML = katex.renderToString(latexEquation, {
          throwOnError: false,
          displayMode: true,
          trust: katexTrust,
          strict: katexStrict,
        });
      } catch {
        latexHTML = undefined;
      }
    }

    const note = equationNote(variable);
    const noteId = note !== undefined ? `${fieldIdPrefix}-eqn-note` : undefined;
    const equationDescribedBy = [noteId, equationErrorIds].filter((id) => id !== undefined).join(' ') || undefined;

    return (
      <div className={styles.cardContent}>
        {note !== undefined && (
          <div id={noteId} className={styles.eqnNote}>
            {note}
          </div>
        )}
        {perElement !== undefined ? (
          // Focusable so the keyboard can scroll a long list.
          <div
            className={styles.elementEquations}
            role="group"
            aria-label="Element equations"
            aria-describedby={equationDescribedBy}
            tabIndex={0}
          >
            <dl className={styles.elementEquationList}>
              {elementEquations(perElement).map((row) => (
                <React.Fragment key={row.element}>
                  <dt>{row.element}</dt>
                  <dd>{row.equation}</dd>
                </React.Fragment>
              ))}
            </dl>
          </div>
        ) : showPreview ? (
          <div className={styles.eqnPreview} onClick={(e) => handlePreviewClick(e, equationStr)}>
            {latexHTML !== undefined ? (
              <span dangerouslySetInnerHTML={{ __html: latexHTML }} />
            ) : (
              // While the engine LaTeX is loading -- or when the engine can't
              // produce LaTeX at all -- show the raw equation as plain text.
              // Feeding raw text to katex.renderToString would mangle it:
              // identifiers like revenue_per_unit render `_` as subscripts.
              <span className={styles.eqnPlain}>{equationStr}</span>
            )}
          </div>
        ) : (
          <Slate editor={equationEditor} initialValue={equationContents} onChange={handleEquationChange}>
            {/* readOnly can render this branch when an equation error pins the
                raw editor open: the highlighted source stays visible for
                inspection, just not editable. */}
            <Editable
              className={styles.eqnEditor}
              renderLeaf={renderLeaf}
              decorate={equationDecorate}
              placeholder="Enter an equation..."
              spellCheck={false}
              readOnly={readOnly}
              autoFocus={!readOnly}
              // Equation errors pin this editor open, and the error rows
              // render below (in place of the chart); associate them so the
              // failure isn't conveyed by the red highlight alone. Slate
              // passes unknown props through to the contenteditable div.
              aria-invalid={detailsView.equationErrors.length > 0 || undefined}
              aria-describedby={equationDescribedBy}
              onBlur={(e) => {
                // An intra-panel focus move (to another field or the action
                // buttons) neither commits nor collapses the raw editor: the
                // edit is still pending, so leaving the editor mounted keeps it
                // visible instead of snapping back to the last-committed preview.
                if (!focusLeftPanel(e)) {
                  return;
                }
                handleEquationSave();
                // Collapse back to the preview on the way out, except when a
                // genuine equation error pins the raw editor open (same gating
                // as showPreview; unit warnings render under the chart and
                // shouldn't pin it open).
                if (!variable.errors || variable.errors.length === 0) {
                  setEditingEquation(false);
                }
              }}
              onKeyDown={(e) => {
                if (e.key === 'Escape') {
                  // Escape discards the in-progress edit (revert + exit), the
                  // same as the Cancel button. Without this the field would only
                  // exit editing and the ensuing blur would commit the abandoned
                  // text.
                  e.preventDefault();
                  handleEquationCancel();
                  return;
                }
                // Cmd/Ctrl+Enter inserts a line break, matching Shift+Enter
                // (which Slate handles for us); see isNewlineChord for why the
                // default key map misses these chords.
                if (isNewlineChord(e)) {
                  e.preventDefault();
                  Editor.insertSoftBreak(equationEditor);
                }
              }}
            />
          </Slate>
        )}

        <Slate editor={unitsEditor} initialValue={unitsContents} onChange={handleUnitsChange}>
          {/* Deliberately no Cmd/Ctrl+Enter newline chord here: units are
              semantically a single line, so we don't want to invite line
              breaks. (Plain Enter does still insert one today -- a
              pre-existing gap in this field, tracked separately.) */}
          <Editable
            className={styles.unitsEditor}
            renderLeaf={renderLeaf}
            decorate={unitsDecorate}
            placeholder="Enter units..."
            spellCheck={false}
            readOnly={readOnly}
            // Unit problems are non-fatal warnings, so the field is described
            // by the warning rows but not marked aria-invalid (the text still
            // parses and the variable still simulates).
            aria-describedby={unitWarningIds}
            onBlur={handleFieldBlur}
            onKeyDown={(e) => {
              // Escape discards, matching the equation field and the Cancel
              // button. (Still no newline chord here -- units are single-line.)
              if (e.key === 'Escape') {
                e.preventDefault();
                handleEquationCancel();
              }
            }}
          />
        </Slate>

        <Slate editor={notesEditor} initialValue={notesContents} onChange={handleNotesChange}>
          <Editable
            className={styles.notesEditor}
            renderLeaf={renderLeaf}
            placeholder="Documentation"
            spellCheck={false}
            readOnly={readOnly}
            onBlur={handleFieldBlur}
            onKeyDown={(e) => {
              // Escape discards, matching the equation field and the Cancel
              // button.
              if (e.key === 'Escape') {
                e.preventDefault();
                handleEquationCancel();
                return;
              }
              // Documentation is multi-line like the equation; accept the same
              // Cmd/Ctrl+Enter line-break chord Shift+Enter already provides.
              if (isNewlineChord(e)) {
                e.preventDefault();
                Editor.insertSoftBreak(notesEditor);
              }
            }}
          />
        </Slate>

        {/* Read-only hides the whole action row: Delete/Cancel/Save are pure
            mutation affordances, and permanently-disabled buttons would just
            be noise on an inspection panel. */}
        {!readOnly && (
          <div className={styles.cardActions}>
            {/* preventDefault on pointer-down keeps focus on the editor for
                mouse/touch, so pressing an action button does not blur-commit the
                field before the click runs (macOS in particular does not focus a
                button on click, so a plain blur would otherwise fire). The keyboard
                path is handled by focusLeftPanel above. Delete gets it too so a
                pending edit is not committed on the way to deleting the variable. */}
            <Button
              size="small"
              color="error"
              onMouseDown={(e) => e.preventDefault()}
              onClick={handleVariableDelete}
              className={styles.buttonLeft}
            >
              Delete
            </Button>
            <div className={styles.buttonRight}>
              <Button
                size="small"
                color="primary"
                disabled={!equationActionsEnabled}
                onMouseDown={(e) => e.preventDefault()}
                onClick={handleEquationCancel}
              >
                Cancel
              </Button>
              <Button
                size="small"
                color="primary"
                disabled={!equationActionsEnabled}
                onMouseDown={(e) => e.preventDefault()}
                onClick={handleEquationSave}
              >
                Save
              </Button>
            </div>
          </div>
        )}

        <div className={styles.chartDivider} />
        {chartOrErrors}
      </div>
    );
  };

  const handlePreviewClick = (e: React.MouseEvent<HTMLDivElement>, equationStr: string): void => {
    // Read-only: the preview never converts into the raw editor -- inspection
    // keeps the rendered equation, and there is nothing to place a caret for.
    if (readOnly) {
      return;
    }
    const target = e.currentTarget as HTMLElement;
    const offset = caretOffsetForPreviewClick(target, e.clientX, e.clientY, equationStr);

    // The field, the focus and the caret are there before this returns, so before
    // the next key can be pressed. A caret placed any later lands in a text that
    // the first keys have changed: what follows goes to the wrong place, or
    // nowhere when that text is too short for it.
    //
    // There are two carets to place. Slate's own is set before its field is drawn
    // and not by a transform, which would have Slate move the browser's once more
    // when it draws next, over what was selected meanwhile. The browser's goes to
    // the start of a field that is focused, and from there to where Slate's is.
    //
    // The Slate document is one element per line; convert the flat offset to a
    // (line, column) point so multi-line equations place the caret on the right
    // line.
    const { path, offset: column } = slatePointForOffset(equationStr, offset);
    const caret = { path: [...path], offset: column };
    equationEditor.selection = { anchor: caret, focus: caret };
    flushSync(() => setEditingEquation(true));
    try {
      ReactEditor.focus(equationEditor);
      const { startContainer, startOffset } = ReactEditor.toDOMRange(equationEditor, equationEditor.selection);
      document.getSelection()?.collapse(startContainer, startOffset);
    } catch {
      // ignore if selection fails; the user can click to place the caret
    }
  };

  const handleLookupChange = (lookupIdent: string, newTable: GraphicalFunction | null): void => {
    onTableChange(lookupIdent, newTable);
  };

  const renderLookup = (): React.ReactElement => {
    let table;
    if (variableGf(variable)) {
      table = <LookupEditor variable={variable} onLookupChange={handleLookupChange} readOnly={readOnly} />;
    } else if (readOnly) {
      // No lookup and no way to add one: say so instead of dangling a dead
      // creation affordance.
      table = (
        <div className={styles.cardContent}>
          <i>This variable has no lookup table.</i>
        </div>
      );
    } else {
      table = (
        <div className={styles.cardContent}>
          <Button
            variant="contained"
            color="secondary"
            onClick={handleAddLookupTable}
            className={styles.addLookupButton}
          >
            Add lookup table
          </Button>
          <br />
          <i>
            A lookup table is a non-linear function indexed by the variable{"'"}s equation. You edit the function by
            dragging your mouse or finger across the graph.
          </i>
        </div>
      );
    }

    return table;
  };

  const equationType = viewElement.type === 'stock' ? 'Initial Value' : 'Equation';
  const content = activeTab === 0 ? renderEquation() : renderLookup();
  const lookupTab = viewElement.type === 'stock' ? undefined : <Tab label="Lookup Function" />;

  return (
    <div className={styles.card} ref={cardRef}>
      <Tabs
        className={styles.inner}
        variant="fullWidth"
        value={activeTab}
        indicatorColor="primary"
        textColor="primary"
        onChange={handleTabChange}
        aria-label="Equation details selector"
      >
        <Tab label={equationType} />
        {lookupTab}
      </Tabs>

      {content}
    </div>
  );
}
