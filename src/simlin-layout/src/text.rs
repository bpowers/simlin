// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

/// Per-character advance widths for Roboto-Light at 12pt/72dpi with
/// HintingFull, matching the Praxis reference. Covers ASCII 32..=126;
/// characters outside this range use ROBOTO_LIGHT_AVG.
#[rustfmt::skip]
const ROBOTO_LIGHT_12PT_WIDTHS: [f64; 95] = [
    3.00, 3.00, 3.00, 7.00, 7.00, 9.00, 7.00, 2.00, 4.00, 4.00,
    5.00, 7.00, 2.00, 3.00, 3.00, 5.00, 7.00, 7.00, 7.00, 7.00,
    7.00, 7.00, 7.00, 7.00, 7.00, 7.00, 3.00, 2.00, 6.00, 7.00,
    6.00, 5.00, 11.00, 8.00, 7.00, 8.00, 8.00, 7.00, 7.00, 8.00,
    8.00, 3.00, 7.00, 8.00, 6.00, 10.00, 9.00, 8.00, 7.00, 8.00,
    8.00, 7.00, 7.00, 8.00, 7.00, 11.00, 7.00, 7.00, 7.00, 3.00,
    5.00, 3.00, 5.00, 5.00, 3.00, 6.00, 7.00, 6.00, 7.00, 6.00,
    4.00, 7.00, 7.00, 3.00, 3.00, 6.00, 3.00, 11.00, 7.00, 7.00,
    7.00, 7.00, 4.00, 6.00, 4.00, 7.00, 6.00, 9.00, 6.00, 6.00,
    6.00, 4.00, 3.00, 4.00, 8.00,
];
const ROBOTO_LIGHT_AVG: f64 = 6.12;

/// Estimate text width using per-character Roboto-Light 12pt advance widths.
pub fn estimate_text_width(text: &str) -> f64 {
    text.chars()
        .map(|c| {
            let code = c as u32;
            if (32..=126).contains(&code) {
                ROBOTO_LIGHT_12PT_WIDTHS[(code - 32) as usize]
            } else {
                ROBOTO_LIGHT_AVG
            }
        })
        .sum()
}

/// The two-character sequence a view element name stores a line break as
/// (a backslash followed by `n`). This is the storage form shared by every
/// producer and consumer of multi-line labels: Stella-authored XMILE
/// (`test/modules_hares_and_foxes/modules_hares_and_foxes.stmx` has
/// `name="hares killed\nper lynx"`), the XMILE spec (section 3.2.2.1 makes
/// `\n` the identifier escape for a newline; section 4.1 requires user text
/// to use identifier escapes rather than `&#x0A`), the TS editor
/// (`encodeNameNewlines` in `src/diagram/drawing/common.ts`), and both
/// renderers (`diagram::common::display_name` / TS `displayName` decode it).
/// A raw newline character must never be written into a name: an XML parser
/// normalizes it to a space inside an attribute, silently dropping the break.
pub const LABEL_LINE_BREAK: &str = "\\n";

/// Split a stored label into its display lines, honoring both the stored
/// [`LABEL_LINE_BREAK`] escape and a raw newline (which older JSON files and
/// hand-built views may still carry).
pub fn label_lines(label: &str) -> Vec<String> {
    label
        .replace(LABEL_LINE_BREAK, "\n")
        .split('\n')
        .map(str::to_string)
        .collect()
}

/// The ways a label may be broken into lines, best first as a rule: on one line
/// where that is not too long, and balanced over two or three. A label that
/// already carries a break is the modeler's own and keeps it.
pub fn wrappings(label: &str) -> Vec<String> {
    if label.contains(LABEL_LINE_BREAK) || label.contains('\n') {
        return vec![label.to_string()];
    }
    let separates = |c: &u8| *c == b'_' || *c == b' ';
    let bytes = label.as_bytes();
    // Between two words, and nowhere else: a break at either end of a name, or
    // among several separators, would make it another name.
    let gaps: Vec<usize> = (1..bytes.len().saturating_sub(1))
        .filter(|&i| separates(&bytes[i]) && !separates(&bytes[i - 1]) && !separates(&bytes[i + 1]))
        .collect();
    let width = shown_width(label);
    let mut out = Vec::new();
    if gaps.is_empty() || width <= ONE_LINE_MAX {
        out.push(label.to_string());
    }
    for (breaks, narrowest) in [(1, TWO_LINES_MIN), (2, THREE_LINES_MIN)] {
        if gaps.len() >= breaks && (width >= narrowest || out.is_empty()) {
            out.push(balanced(label, &gaps, breaks));
        }
    }
    out
}

/// The wrapping of a label drawn without a search for one: on one line where
/// that is short.
pub fn default_wrapping(label: &str) -> String {
    let width = |l: &String| {
        label_lines(l)
            .iter()
            .map(|line| shown_width(line))
            .fold(0.0, f64::max)
    };
    wrappings(label)
        .into_iter()
        .min_by(|a, b| {
            let over = |l| (width(l) - COMFORTABLE_LINE).max(0.0);
            over(a).total_cmp(&over(b))
        })
        .unwrap_or_else(|| label.to_string())
}

/// A line this long reads at a glance beside its shape.
const COMFORTABLE_LINE: f64 = 86.0;

/// Widest label drawn on one line.
const ONE_LINE_MAX: f64 = 128.0;
/// Narrowest label worth breaking into two lines, and into three.
const TWO_LINES_MIN: f64 = 52.0;
const THREE_LINES_MIN: f64 = 150.0;

fn shown_width(text: &str) -> f64 {
    estimate_text_width(&text.replace('_', " "))
}

/// `label` broken at `breaks` of its `gaps` (byte offsets of one-byte
/// separators) so that its longest line is as short as it can be.
fn balanced(label: &str, gaps: &[usize], breaks: usize) -> String {
    let mut best: Option<(f64, String)> = None;
    for (k, &gap) in gaps.iter().enumerate() {
        let (head, tail) = (&label[..gap], &label[gap + 1..]);
        let tail = if breaks > 1 {
            let later: Vec<usize> = gaps[k + 1..].iter().map(|g| g - gap - 1).collect();
            if later.len() + 1 < breaks {
                break;
            }
            balanced(tail, &later, breaks - 1)
        } else {
            tail.to_string()
        };
        let longest = tail
            .split(LABEL_LINE_BREAK)
            .map(shown_width)
            .fold(shown_width(head), f64::max);
        if best
            .as_ref()
            .is_none_or(|(least, _)| longest < *least - 1e-9)
        {
            best = Some((longest, format!("{head}{LABEL_LINE_BREAK}{tail}")));
        }
    }
    best.map_or_else(|| label.to_string(), |(_, s)| s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_estimate_text_width() {
        // "hello" = h(7) + e(6) + l(3) + l(3) + o(7) = 26
        assert!((estimate_text_width("hello") - 26.0).abs() < f64::EPSILON);
        assert!((estimate_text_width("") - 0.0).abs() < f64::EPSILON);
        // "a" = 6.0 in Roboto-Light 12pt
        assert!((estimate_text_width("a") - 6.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_narrow_strings_measure_narrower_than_wide() {
        let narrow = estimate_text_width("iii");
        let wide = estimate_text_width("www");
        assert!(
            narrow < wide,
            "narrow 'iii' ({narrow}) should be less than wide 'www' ({wide})"
        );
    }

    #[test]
    fn test_text_width_matches_praxis_reference() {
        // Validate against known Praxis string-level measurements.
        // Char-by-char summing omits kerning, so allow ~2px tolerance.
        assert!((estimate_text_width("population") - 58.0).abs() < 2.0);
        assert!((estimate_text_width("net_population") - 80.0).abs() < 2.0);
        assert!((estimate_text_width("increase_rate") - 68.0).abs() < 2.0);
    }

    #[test]
    fn test_label_lines_decodes_both_break_forms() {
        assert_eq!(label_lines("a\\nb"), vec!["a", "b"]);
        assert_eq!(label_lines("a\nb"), vec!["a", "b"]);
        assert_eq!(label_lines("plain"), vec!["plain"]);
        assert_eq!(label_lines(""), vec![""]);
    }

    /// Every line count a label can take, by how long it is and how many places
    /// it has to break: one line only up to a width, two and three lines only
    /// from one, and always at least one wrapping.
    #[test]
    fn a_label_wraps_by_its_length_and_its_gaps() {
        let lines = |label: &str| -> Vec<usize> {
            wrappings(label)
                .iter()
                .map(|w| label_lines(w).len())
                .collect()
        };
        // Nowhere to break, however long.
        assert_eq!(lines(""), [1]);
        assert_eq!(lines("rate"), [1]);
        assert_eq!(lines("averyveryverylongnamewithnowhereatalltobreakit"), [1]);
        // Too short to be worth two lines.
        assert_eq!(lines("birth_rate"), [1]);
        // One line reads, and so do two.
        assert_eq!(lines("total_population"), [1, 2]);
        assert_eq!(lines("effective harvest rate"), [1, 2]);
        // Too long for one line, and long enough for three.
        assert_eq!(lines("fractional net rate of increase of land"), [2, 3]);
        // Too long for one line, with only one place to break.
        assert_eq!(lines("unaccountablylongword andanotherlongone"), [2]);
    }

    /// A break replaces its separator, whichever it is, and goes where the
    /// longest line is shortest.
    #[test]
    fn a_label_breaks_where_its_lines_balance() {
        let two = |label: &str| {
            wrappings(label)
                .into_iter()
                .find(|w| label_lines(w).len() == 2)
                .unwrap_or_else(|| panic!("{label} has a two-line wrapping"))
        };
        assert_eq!(
            two("adoption from advertising"),
            "adoption from\\nadvertising"
        );
        assert_eq!(two("total_population"), "total\\npopulation");
        assert_eq!(two("Bevölkerungs_wachstum"), "Bevölkerungs\\nwachstum");
        assert_eq!(two("taux de_croissance"), "taux de\\ncroissance");
        let three = wrappings("fractional net rate of increase of land").pop();
        assert_eq!(
            three.as_deref(),
            Some("fractional net\\nrate of increase\\nof land")
        );
    }

    /// However it is broken, a name names the same variable: over names with
    /// separators at their ends, several together, and other white space.
    #[test]
    fn a_wrapped_name_is_the_same_name() {
        use simlin_base::common::canonicalize;
        for label in [
            "a name long enough to be broken into lines ",
            " a name long enough to be broken into lines",
            "_a_name_long_enough_to_be_broken_into_lines_",
            "averyveryverylongwordindeeditis ",
            "a name  long enough   to be _ broken __ into lines",
            "a name\tlong enough\u{a0}to be broken into lines",
            "\"quoted name.with long parts of it\"",
            "\u{4eba}\u{53e3} \u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}\u{4eba}\u{53e3}",
        ] {
            for wrapped in wrappings(label)
                .into_iter()
                .chain([default_wrapping(label)])
            {
                assert_eq!(canonicalize(&wrapped), canonicalize(label), "{wrapped:?}");
            }
        }
    }

    /// A break the modeler stored is kept, in either form, and is the only
    /// wrapping.
    #[test]
    fn a_stored_break_is_kept() {
        for label in [
            "size of one\\ntime lynx harvest",
            "size of one\ntime lynx harvest",
        ] {
            assert_eq!(wrappings(label), [label]);
            assert_eq!(default_wrapping(label), label);
        }
    }

    /// Without a search a label takes one line while that reads at a glance,
    /// and otherwise the fewest lines that do.
    #[test]
    fn the_default_wrapping_is_one_line_while_that_is_short() {
        assert_eq!(default_wrapping("birth rate"), "birth rate");
        assert_eq!(
            default_wrapping("effective harvest rate"),
            "effective\\nharvest rate"
        );
        assert_eq!(default_wrapping(""), "");
    }
}
