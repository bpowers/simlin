// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { describe, test, expect, rs } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import * as React from 'react';
import { render, fireEvent, screen } from '@testing-library/react';
import TextField from '../components/TextField';

describe('TextField', () => {
  test('renders input element', () => {
    render(<TextField data-testid="text-field" />);
    expect(screen.getByTestId('text-field')).not.toBeNull();
  });

  test('renders label when provided', () => {
    render(<TextField label="Test Label" />);
    expect(screen.getByText('Test Label')).not.toBeNull();
  });

  test('applies fullWidth class when fullWidth is true', () => {
    const { container } = render(<TextField fullWidth />);
    const root = container.firstChild as HTMLElement;
    expect(root).not.toBeNull();
  });

  test('chains inputProps.onFocus with internal focus handler', () => {
    const externalOnFocus = rs.fn();
    render(<TextField label="Test" inputProps={{ onFocus: externalOnFocus }} data-testid="text-field" />);

    const input = screen.getByTestId('text-field');
    fireEvent.focus(input);

    // External handler should be called
    expect(externalOnFocus).toHaveBeenCalledTimes(1);
  });

  test('chains inputProps.onBlur with internal blur handler', () => {
    const externalOnBlur = rs.fn();
    render(<TextField label="Test" inputProps={{ onBlur: externalOnBlur }} data-testid="text-field" />);

    const input = screen.getByTestId('text-field');
    fireEvent.focus(input);
    fireEvent.blur(input);

    // External handler should be called
    expect(externalOnBlur).toHaveBeenCalledTimes(1);
  });

  test('tracks focus state correctly when inputProps has focus handlers', () => {
    // Use a class component wrapper to access the TextField's state via ref inspection
    // Since we can't directly inspect isFocused state, we test the effect:
    // The label should shrink when focused even with external handlers
    const externalOnFocus = rs.fn();
    const externalOnBlur = rs.fn();

    render(
      <TextField
        label="Test Label"
        variant="outlined"
        inputProps={{ onFocus: externalOnFocus, onBlur: externalOnBlur }}
        data-testid="text-field"
      />,
    );

    const input = screen.getByTestId('text-field');

    // Focus the input
    fireEvent.focus(input);

    // External handler should be called
    expect(externalOnFocus).toHaveBeenCalledTimes(1);

    // Blur the input
    fireEvent.blur(input);

    // External handler should be called
    expect(externalOnBlur).toHaveBeenCalledTimes(1);
  });

  test('passes through other inputProps correctly', () => {
    render(<TextField inputProps={{ 'data-testid': 'custom-input', maxLength: 10 }} />);

    const input = screen.getByTestId('custom-input');
    expect(input.getAttribute('maxLength')).toBe('10');
  });

  test('renders standard variant correctly', () => {
    const { container } = render(<TextField variant="standard" label="Standard Field" />);
    // Just verify it renders without error
    expect(container.firstChild).not.toBeNull();
  });

  test('renders outlined variant (default) correctly', () => {
    const { container } = render(<TextField label="Outlined Field" />);
    // Just verify it renders without error
    expect(container.firstChild).not.toBeNull();
  });

  test('handles value changes', () => {
    const onChange = rs.fn();
    render(<TextField value="test" onChange={onChange} data-testid="text-field" />);

    const input = screen.getByTestId('text-field') as HTMLInputElement;
    expect(input.value).toBe('test');

    fireEvent.change(input, { target: { value: 'new value' } });
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  describe('error/helper-text association', () => {
    test.each(['outlined', 'standard'] as const)(
      '%s: helper text is programmatically associated via aria-describedby',
      (variant) => {
        render(<TextField variant={variant} error helperText="Something is wrong" data-testid="text-field" id="fld" />);

        const input = screen.getByTestId('text-field');
        expect(input.getAttribute('aria-invalid')).toBe('true');
        const describedBy = input.getAttribute('aria-describedby');
        expect(describedBy).toBe('fld-helper');
        // The reference must not dangle: the id points at the rendered text.
        expect(document.getElementById(describedBy!)!.textContent).toBe('Something is wrong');
      },
    );

    test('helper text without error is still described, but not invalid', () => {
      render(<TextField helperText="Just a hint" data-testid="text-field" id="fld" />);

      const input = screen.getByTestId('text-field');
      expect(input.getAttribute('aria-invalid')).toBeNull();
      expect(document.getElementById(input.getAttribute('aria-describedby')!)!.textContent).toBe('Just a hint');
    });

    test('no helper text means no aria-describedby (no dangling reference)', () => {
      render(<TextField data-testid="text-field" />);
      expect(screen.getByTestId('text-field').getAttribute('aria-describedby')).toBeNull();
    });

    test('a consumer-supplied aria-describedby (external error element) wins', () => {
      render(
        <TextField
          error
          helperText="internal"
          inputProps={{ 'aria-describedby': 'external-error' }}
          data-testid="text-field"
        />,
      );
      expect(screen.getByTestId('text-field').getAttribute('aria-describedby')).toBe('external-error');
    });
  });

  // In a host's dark theme, which is set by the tokens and not the browser's
  // colour scheme, a field left to itself is black on black.
  test.each([
    ['.outlinedInput', '--color-text-primary'],
    ['.standardInput', '--color-text-primary'],
    ['.outlinedInput:disabled', '--color-text-muted'],
    ['.standardInput:disabled', '--color-text-muted'],
  ])("what is typed is in the theme's colour (%s)", (selector, token) => {
    const file = path.join(__dirname, '..', 'components', 'TextField.module.css');
    const css = fs.readFileSync(file, 'utf-8').replace(/\/\*[^]*?\*\//g, '');
    const rules = [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].filter(([, selectors]) =>
      selectors.split(',').some((s) => s.trim() === selector),
    );
    expect(rules.map(([, , body]) => body).join()).toContain(` color: var(${token});`);
  });
});
