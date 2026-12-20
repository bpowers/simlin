// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/** The spellings of a variable's name: as it is typed, as it is stored, and as it is searched for. */

/** What a person typed into a label, without what is nothing to see: spaces at the ends of lines, and blank lines. */
export function sanitizeLabelInput(raw: string): string {
  return raw
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line.length > 0)
    .join('\n');
}

/**
 * How a name typed into a label is stored: line breaks as a backslash and an n,
 * and a name with a period in quotes. The engine reads a period outside quotes
 * as what separates a module from its variable, so a variable stored under such
 * a name cannot be read by any equation and stops the whole model from running.
 */
export function storedName(typed: string): string {
  const name = typed.replace(/\n/g, '\\n');
  return name.includes('.') && !name.includes('"') ? `"${name}"` : name;
}

/**
 * A stored name on one line, without quotes around the whole of it: those are
 * how it has to be spelled, and not part of what it is called. A name quoted in
 * parts is left as it is. Files bring line breaks as such, and edits spell them.
 */
export function searchableName(name: string): string {
  return (/^"((?:\\"|[^"])*)"$/.exec(name)?.[1] ?? name).replace(/\\n|\n/g, ' ');
}
