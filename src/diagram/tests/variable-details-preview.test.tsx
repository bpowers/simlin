// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// Regression tests for the equation preview in VariableDetails:
//
//  - Raw equation text must never be fed to katex.renderToString: while the
//    engine LaTeX is loading (or when the engine can't produce LaTeX), the
//    raw text is NOT LaTeX -- identifiers like revenue_per_unit would render
//    with `_` as subscripts and `\`/`{}`/`^` as control sequences.
//  - Non-fatal unit warnings must not force the panel out of the rendered
//    preview into the raw editor (mirrors variableDetailsView, where only
//    equation errors hide the chart).
//  - Equation errors DO force the editor (so the highlight is visible).
//  - A click on the preview leaves the field open with both carets in it before
//    the event is over, since the next key can come right after. That the keys go
//    there is src/app/e2e/typing.spec.ts.

import { describe, it, expect, beforeAll } from '@rstest/core';

import * as React from 'react';
import { render, act, fireEvent } from '@testing-library/react';
import type { Editor } from 'slate';
import { ELEMENT_TO_NODE } from 'slate-dom';
import { VariableDetails } from '../VariableDetails';
import { Aux, AuxViewElement, EquationError, ErrorCode, UnitError } from '@simlin/core/datamodel';

function makeAux(ident: string, equation: string, overrides: Partial<Aux> = {}): Aux {
  return {
    type: 'aux',
    ident,
    equation: { type: 'scalar', equation },
    documentation: '',
    units: '',
    gf: undefined,
    data: undefined,
    errors: undefined,
    unitErrors: undefined,
    uid: undefined,
    ...overrides,
  };
}

function makeViewElement(ident: string): AuxViewElement {
  return {
    type: 'aux',
    uid: 1,
    name: ident,
    ident,
    var: undefined,
    x: 0,
    y: 0,
    labelSide: 'right',
    isZeroRadius: false,
  };
}

const noop = () => {};

function renderDetails(variable: Aux, getLatexEquation?: (ident: string) => Promise<string | undefined>) {
  return render(
    <VariableDetails
      variable={variable}
      viewElement={makeViewElement(variable.ident)}
      getLatexEquation={getLatexEquation}
      onDelete={noop}
      onEquationChange={noop}
      onTableChange={noop}
      activeTab={0}
      onActiveTabChange={noop}
    />,
  );
}

describe('VariableDetails equation preview', () => {
  beforeAll(() => {
    // Which jsdom lacks, and the click is placed by.
    if (!('getBoundingClientRect' in Range.prototype)) {
      const rect = () => ({ left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 });
      Object.assign(Range.prototype, { getBoundingClientRect: rect });
    }
  });

  // Without a layout a click is at the start of the text or, to the right of
  // that, at its end.
  it.each([
    { what: 'at the start', equation: 'a + b', clientX: 0, line: 0, column: 0, text: 'a + b' },
    { what: 'at the end', equation: 'a + b', clientX: 50, line: 0, column: 5, text: 'a + b' },
    { what: 'on the last line', equation: 'a +\nbcd', clientX: 50, line: 1, column: 3, text: 'bcd' },
  ])('a click $what opens the field with the caret there at once', ({ equation, clientX, line, column, text }) => {
    const { container } = renderDetails(makeAux('rev', equation), async () => undefined);

    fireEvent.click(container.querySelector('.eqnPreview')!, { clientX });

    // Nothing was waited for.
    const field = container.querySelector('.eqnEditor')!;
    expect(document.activeElement).toBe(field);
    const caret = document.getSelection()!;
    expect(caret.isCollapsed).toBe(true);
    expect([caret.anchorNode!.textContent, caret.anchorOffset]).toEqual([text, column]);
    const point = { path: [line, 0], offset: column };
    expect((ELEMENT_TO_NODE.get(field as HTMLElement) as Editor).selection).toEqual({ anchor: point, focus: point });
  });

  it('renders raw text as plain text (not KaTeX) while the engine LaTeX loads', async () => {
    // A pending promise keeps latexEquation undefined.
    const never = new Promise<string | undefined>(() => {});
    const { container } = renderDetails(makeAux('rev', 'revenue_per_unit * sales'), () => never);

    const preview = container.querySelector('.eqnPreview');
    expect(preview).not.toBeNull();
    // The raw text appears verbatim, and no KaTeX markup was generated
    // (KaTeX would split revenue_per_unit into subscript spans).
    expect(preview!.textContent).toContain('revenue_per_unit * sales');
    expect(container.querySelector('.katex')).toBeNull();
  });

  it('renders engine-provided LaTeX through KaTeX once it arrives', async () => {
    let resolve!: (v: string | undefined) => void;
    const pending = new Promise<string | undefined>((res) => {
      resolve = res;
    });
    const { container } = renderDetails(makeAux('rev', 'a + b'), () => pending);

    await act(async () => {
      resolve('a + b');
    });

    expect(container.querySelector('.katex')).not.toBeNull();
  });

  it('renders raw text as plain text when the engine cannot produce LaTeX', async () => {
    const { container } = renderDetails(makeAux('rev', 'revenue_per_unit * 2'), async () => undefined);

    await act(async () => {
      // let the resolved-undefined promise settle
    });

    const preview = container.querySelector('.eqnPreview');
    expect(preview).not.toBeNull();
    expect(preview!.textContent).toContain('revenue_per_unit * 2');
    expect(container.querySelector('.katex')).toBeNull();
  });

  it('keeps the preview for a variable with only non-fatal unit warnings', () => {
    const unitErrors: UnitError[] = [
      { start: 0, end: 0, code: 0 as unknown as ErrorCode, kind: 'definition', details: undefined },
    ];
    const { container } = renderDetails(makeAux('rev', 'a + b', { unitErrors }));

    expect(container.querySelector('.eqnPreview')).not.toBeNull();
  });

  it('shows the editor (not the preview) for a variable with equation errors', () => {
    const errors: EquationError[] = [{ start: 0, end: 1, code: 0 as unknown as ErrorCode }];
    const { container } = renderDetails(makeAux('rev', 'a + b', { errors }));

    expect(container.querySelector('.eqnPreview')).toBeNull();
    expect(container.querySelector('.eqnEditor')).not.toBeNull();
  });

  it('highlights the errored range accounting for non-ASCII byte offsets', () => {
    // 'é' is 2 UTF-8 bytes; engine byte range [8, 9) of 'café + bad' is 'b'…
    // here we use [7, 10) which covers 'bad' (bytes: c1 a2 f3 é5 ␠6 +7 ␠8 b9 a10 d11)
    // → byte range for 'bad' is [8, 11).
    const errors: EquationError[] = [{ start: 8, end: 11, code: 0 as unknown as ErrorCode }];
    const { container } = renderDetails(makeAux('x', 'café + bad', { errors }));

    const marked = container.querySelector('.eqnError');
    expect(marked).not.toBeNull();
    expect(marked!.textContent).toBe('bad');
  });

  it('highlights an error on the second line of a multi-line equation', () => {
    const equation = 'a +\nbad_ref';
    // byte offsets into the raw equation: 'bad_ref' starts at 4 (after 'a +\n')
    const errors: EquationError[] = [{ start: 4, end: 11, code: 0 as unknown as ErrorCode }];
    const { container } = renderDetails(makeAux('x', equation, { errors }));

    const marked = container.querySelector('.eqnError');
    expect(marked).not.toBeNull();
    expect(marked!.textContent).toBe('bad_ref');
  });
});

describe('VariableDetails equation errors', () => {
  const unknownDependency = (details: string | undefined): EquationError => ({
    start: 0,
    end: 7,
    code: ErrorCode.UnknownDependency,
    details,
  });

  it("shows the engine's reason in place of the code description", () => {
    const { container } = renderDetails(
      makeAux('x', 'missing * 2', { errors: [unknownDependency("'missing' is not a variable of this model")] }),
    );

    const error = container.querySelector('.errorList');
    expect(error).not.toBeNull();
    expect(error!.textContent).toBe("error: 'missing' is not a variable of this model");
  });

  it('falls back to the code description when the error carries no reason', () => {
    const { container } = renderDetails(makeAux('x', 'missing * 2', { errors: [unknownDependency(undefined)] }));

    const error = container.querySelector('.errorList');
    expect(error).not.toBeNull();
    expect(error!.textContent).toBe('error: Equation refers to unknown variable');
  });
});

describe('VariableDetails unit errors', () => {
  const mismatch = (details: string | undefined): UnitError => ({
    start: 0,
    end: 6,
    code: ErrorCode.UnitMismatch,
    kind: 'consistency',
    details,
  });

  it('shows the bare reason as the warning message, without snippet noise', () => {
    const { container } = renderDetails(
      makeAux('inflow', '2*aux1', {
        units: 'blerz/second',
        unitErrors: [mismatch("computed units 'blerz' don't match specified units")],
      }),
    );

    const warning = container.querySelector('.errorList');
    expect(warning).not.toBeNull();
    expect(warning!.textContent).toBe("unit error: computed units 'blerz' don't match specified units");
  });

  it('falls back to the code description when the error carries no details', () => {
    const { container } = renderDetails(
      makeAux('inflow', '2*aux1', { units: 'blerz/second', unitErrors: [mismatch(undefined)] }),
    );

    const warning = container.querySelector('.errorList');
    expect(warning).not.toBeNull();
    expect(warning!.textContent).toBe('unit error: Unit mismatch');
  });

  it('red-underlines the whole units declaration for a consistency error', () => {
    const { container } = renderDetails(
      makeAux('inflow', '2*aux1', {
        units: 'blerz/second',
        unitErrors: [mismatch("computed units 'blerz' don't match specified units")],
      }),
    );

    const marked = container.querySelector('.unitsEditor .eqnError');
    expect(marked).not.toBeNull();
    expect(marked!.textContent).toBe('blerz/second');
    // The consistency offsets point into the equation; the equation preview
    // stays (non-fatal) and gets no error/warning mark of its own for a
    // whole-equation span.
    expect(container.querySelector('.eqnPreview')).not.toBeNull();
  });

  it('uses definition-error offsets to underline within the units text', () => {
    const defError: UnitError = {
      start: 0,
      end: 5,
      code: ErrorCode.NoAppInUnits,
      kind: 'definition',
      details: undefined,
    };
    const { container } = renderDetails(makeAux('x', '1', { units: 'bad(u) * good', unitErrors: [defError] }));

    const marked = container.querySelector('.unitsEditor .eqnError');
    expect(marked).not.toBeNull();
    expect(marked!.textContent).toBe('bad(u');
  });
});
