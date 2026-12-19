// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

use std::f64::consts::PI;

use crate::constants::ARRAYED_OFFSET;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub top: f64,
    pub left: f64,
    pub right: f64,
    pub bottom: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Circle {
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// A positioned axis-aligned box: a drawn rectangle, or the slot a sparkline
/// is drawn into.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// The offsets at which an element's stacked copies are drawn, back to front.
///
/// An arrayed stock, aux or flow valve draws three copies -- the web canvas's
/// `x + arrayedOffset`, `x`, `x - arrayedOffset`, in that order -- and a scalar
/// one draws once, unshifted.
pub(crate) fn arrayed_offsets(is_arrayed: bool) -> &'static [f64] {
    if is_arrayed {
        &[ARRAYED_OFFSET, 0.0, -ARRAYED_OFFSET]
    } else {
        &[0.0]
    }
}

/// `p` rotated `degrees` about `center`, exactly as SVG's
/// `rotate(degrees, cx, cy)` transforms it: positive degrees turn clockwise on
/// a y-down canvas.
pub(crate) fn rotate_about(p: Point, center: Point, degrees: f64) -> Point {
    let theta = deg_to_rad(degrees);
    let (sin, cos) = (theta.sin(), theta.cos());
    let (dx, dy) = (p.x - center.x, p.y - center.y);
    Point {
        x: center.x + dx * cos - dy * sin,
        y: center.y + dx * sin + dy * cos,
    }
}

/// An SVG `<circle>` element for `c`.
pub(crate) fn svg_circle(c: &Circle) -> String {
    format!(
        "<circle cx=\"{}\" cy=\"{}\" r=\"{}\"></circle>",
        js_format_number(c.x),
        js_format_number(c.y),
        js_format_number(c.r)
    )
}

/// The text of a label for a stored name: `\\n` is a line break, `_` a space, and
/// quotes around the whole name are how it has to be spelled and not part of
/// what it is called. `displayName` in `src/diagram/drawing/common.ts` is the
/// same rule.
pub fn display_name(name: &str) -> String {
    without_quotes(name).replace("\\n", "\n").replace('_', " ")
}

/// `name` without the quotes around the whole of it; a name quoted in parts
/// (`"a.b"."c.d"`) is left as it is.
fn without_quotes(name: &str) -> &str {
    name.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|inner| !inner.replace("\\\"", "").contains('"'))
        .unwrap_or(name)
}

/// Escape text content for XML (inside elements)
pub fn escape_xml_text(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            _ => result.push(c),
        }
    }
    result
}

/// Escape attribute values for XML (inside double-quoted attributes)
pub fn escape_xml_attr(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            _ => result.push(c),
        }
    }
    result
}

/// Format a floating point number for emission into an SVG attribute.
///
/// Mirrors JavaScript's `Number.toString()` (no trailing `.0` for integers, no
/// trailing zeros) and additionally **quantizes the value to 6 decimal places**
/// before formatting. Quantization is what keeps Rust SVG and TypeScript SVG
/// byte-identical (`src/diagram/tests/svg-rendering.test.ts` and the connector
/// arc regression guard `diagram::connector::tests::test_render_arc_svg_byte_identical`)
/// across compiler/hardware variation: 1-ULP f64 differences (e.g.
/// 273.2050807568877 vs 273.20508075688764) collapse to the same printed
/// string. Sub-micropixel precision is far above any visible rendering
/// threshold and well below the 7e-14 ULP at coordinate magnitudes around 300.
///
/// The TypeScript helper `jsFormatNumber` in `src/diagram/render-common.tsx`
/// must mirror this function exactly (same precision, same trimming, same
/// NaN/Infinity strings, same -0 normalization).
pub fn js_format_number(n: f64) -> String {
    if n.is_nan() {
        return "NaN".to_string();
    }
    if n.is_infinite() {
        return if n > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }

    // Round to 6 decimal places, then renormalize -0 (so a tiny negative input
    // that rounded down to zero doesn't print as "-0").
    let mut r = (n * 1e6).round() / 1e6;
    if r == 0.0 {
        r = 0.0;
    }

    // For integers (after quantization), JS outputs no decimal point.
    if r == r.trunc() && r.abs() < 1e21 {
        return format!("{}", r as i64);
    }

    // Format with up to 6 fractional digits, then strip trailing zeros (and a
    // dangling decimal point) so "0.5" stays "0.5" rather than "0.500000".
    let s = format!("{r:.6}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_string()
}

pub fn merge_bounds(a: Rect, b: Rect) -> Rect {
    Rect {
        top: a.top.min(b.top),
        left: a.left.min(b.left),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

pub fn calc_view_box(bounds: &[Option<Rect>]) -> Option<Rect> {
    if bounds.is_empty() {
        return None;
    }

    let initial = Rect {
        top: f64::INFINITY,
        left: f64::INFINITY,
        right: f64::NEG_INFINITY,
        bottom: f64::NEG_INFINITY,
    };

    let result = bounds
        .iter()
        .fold(initial, |view, maybe_box| match maybe_box {
            Some(b) => merge_bounds(view, *b),
            None => view,
        });

    // If we never merged anything meaningful, return None
    if result.top == f64::INFINITY {
        return None;
    }

    Some(result)
}

pub fn is_zero(n: f64) -> bool {
    n.abs() < 0.0000001
}

pub fn is_inf(n: f64) -> bool {
    !n.is_finite() || n.abs() > 2e14
}

pub fn square(n: f64) -> f64 {
    n * n
}

pub fn deg_to_rad(d: f64) -> f64 {
    (d / 180.0) * PI
}

pub fn rad_to_deg(r: f64) -> f64 {
    (r * 180.0) / PI
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_display_name_basic() {
        assert_eq!(display_name("hello_world"), "hello world");
        assert_eq!(display_name("line1\\nline2"), "line1\nline2");
        assert_eq!(display_name("no_changes\\nhere"), "no changes\nhere");
        assert_eq!(display_name(""), "");
        assert_eq!(display_name("plain"), "plain");
    }

    /// The rows of `displayName`'s table in `src/diagram/tests/common.test.ts`.
    #[test]
    fn display_name_leaves_out_quotes_around_the_whole_name() {
        for (stored, shown) in [
            ("\"Goal_1.5_for_Temperature\"", "Goal 1.5 for Temperature"),
            ("\"two\\nlines 1.5\"", "two\nlines 1.5"),
            ("\"say \\\"x\\\" 1.5\"", "say \\\"x\\\" 1.5"),
            ("\"a.b\".\"c.d\"", "\"a.b\".\"c.d\""),
            ("a.\"b.c\"", "a.\"b.c\""),
            ("5\" pipe", "5\" pipe"),
            ("\"open", "\"open"),
            ("\"\"", ""),
            ("\"", "\""),
        ] {
            assert_eq!(display_name(stored), shown, "{stored}");
        }
    }

    #[test]
    fn test_escape_xml_text() {
        assert_eq!(escape_xml_text("hello"), "hello");
        assert_eq!(escape_xml_text("a & b"), "a &amp; b");
        assert_eq!(escape_xml_text("<tag>"), "&lt;tag&gt;");
        assert_eq!(escape_xml_text(""), "");
        assert_eq!(escape_xml_text("a < b & c > d"), "a &lt; b &amp; c &gt; d");
    }

    #[test]
    fn test_escape_xml_attr() {
        assert_eq!(escape_xml_attr("hello"), "hello");
        assert_eq!(escape_xml_attr("a & b"), "a &amp; b");
        assert_eq!(escape_xml_attr("<tag>"), "&lt;tag&gt;");
        assert_eq!(escape_xml_attr("say \"hi\""), "say &quot;hi&quot;");
        assert_eq!(escape_xml_attr(""), "");
    }

    #[test]
    fn test_js_format_number() {
        assert_eq!(js_format_number(45.0), "45");
        assert_eq!(js_format_number(0.0), "0");
        assert_eq!(js_format_number(-0.0), "0");
        assert_eq!(js_format_number(0.5), "0.5");
        assert_eq!(js_format_number(-3.125), "-3.125");
        assert_eq!(js_format_number(1.0), "1");
        assert_eq!(js_format_number(-1.0), "-1");
        assert_eq!(js_format_number(100.0), "100");
        assert_eq!(js_format_number(f64::NAN), "NaN");
        assert_eq!(js_format_number(f64::INFINITY), "Infinity");
        assert_eq!(js_format_number(f64::NEG_INFINITY), "-Infinity");
    }

    /// Coordinates emitted into SVG are quantized to 6 decimal places (well
    /// below any visible threshold) so 1-ULP f64 differences from compiler or
    /// hardware variation no longer leak into the byte-identical SVG parity
    /// (`svg-rendering.test.ts` and the connector arc regression guard).
    /// The TypeScript `jsFormatNumber` helper in `src/diagram/render-common.tsx`
    /// must mirror these cases exactly.
    #[test]
    fn test_js_format_number_quantizes_to_six_decimals() {
        // A value that rounds to a "clean" integer collapses to that integer.
        assert_eq!(js_format_number(100.0000004), "100");
        // A value above .5 in the seventh decimal rounds up.
        assert_eq!(js_format_number(0.1234567), "0.123457");
        // A value below .5 in the seventh decimal rounds down (banker's-style
        // rounding does NOT apply here -- `(x * 1e6).round()` is half-away-
        // from-zero, matching JS `Math.round` to-half-up for positives).
        assert_eq!(js_format_number(0.1234564), "0.123456");
        // 1-ULP siblings of a 6-decimal-clean number both collapse to it.
        let clean = 273.205081_f64;
        let ulp_above = f64::from_bits(clean.to_bits() + 1);
        let ulp_below = f64::from_bits(clean.to_bits() - 1);
        assert_eq!(js_format_number(ulp_above), js_format_number(clean));
        assert_eq!(js_format_number(ulp_below), js_format_number(clean));
        // The two ULP-different arc-radius values from the bug repro both
        // collapse to the same printed string.
        assert_eq!(
            js_format_number(273.2050807568877),
            js_format_number(273.20508075688764)
        );
        // Trailing zeros are trimmed.
        assert_eq!(js_format_number(1.5), "1.5");
        assert_eq!(js_format_number(1.500000), "1.5");
        // A value whose fractional part rounds to .0 prints without a decimal.
        assert_eq!(js_format_number(2.0000004), "2");
        // -0 normalizes to 0 even after rounding.
        assert_eq!(js_format_number(-0.0000001), "0");
        // Negative values round symmetrically to positive ones.
        assert_eq!(js_format_number(-0.1234567), "-0.123457");
    }

    #[test]
    fn test_merge_bounds() {
        let a = Rect {
            top: 10.0,
            left: 20.0,
            right: 30.0,
            bottom: 40.0,
        };
        let b = Rect {
            top: 5.0,
            left: 25.0,
            right: 35.0,
            bottom: 45.0,
        };
        let merged = merge_bounds(a, b);
        assert_eq!(merged.top, 5.0);
        assert_eq!(merged.left, 20.0);
        assert_eq!(merged.right, 35.0);
        assert_eq!(merged.bottom, 45.0);
    }

    #[test]
    fn test_calc_view_box_empty() {
        assert!(calc_view_box(&[]).is_none());
    }

    #[test]
    fn test_calc_view_box_all_none() {
        assert!(calc_view_box(&[None, None]).is_none());
    }

    #[test]
    fn test_calc_view_box_single() {
        let r = Rect {
            top: 10.0,
            left: 20.0,
            right: 30.0,
            bottom: 40.0,
        };
        let result = calc_view_box(&[Some(r)]).unwrap();
        assert_eq!(result.top, 10.0);
        assert_eq!(result.left, 20.0);
        assert_eq!(result.right, 30.0);
        assert_eq!(result.bottom, 40.0);
    }

    #[test]
    fn test_calc_view_box_mixed() {
        let r1 = Rect {
            top: 10.0,
            left: 20.0,
            right: 30.0,
            bottom: 40.0,
        };
        let r2 = Rect {
            top: 5.0,
            left: 25.0,
            right: 35.0,
            bottom: 45.0,
        };
        let result = calc_view_box(&[Some(r1), None, Some(r2)]).unwrap();
        assert_eq!(result.top, 5.0);
        assert_eq!(result.left, 20.0);
        assert_eq!(result.right, 35.0);
        assert_eq!(result.bottom, 45.0);
    }

    #[test]
    fn test_is_zero() {
        assert!(is_zero(0.0));
        assert!(is_zero(0.00000001));
        assert!(!is_zero(0.001));
        assert!(!is_zero(1.0));
    }

    #[test]
    fn test_is_inf() {
        assert!(is_inf(f64::INFINITY));
        assert!(is_inf(f64::NEG_INFINITY));
        assert!(is_inf(f64::NAN));
        assert!(is_inf(3e14));
        assert!(is_inf(-3e14));
        assert!(!is_inf(1e14));
        assert!(!is_inf(0.0));
    }

    #[test]
    fn test_square() {
        assert_eq!(square(3.0), 9.0);
        assert_eq!(square(0.0), 0.0);
        assert_eq!(square(-2.0), 4.0);
    }

    #[test]
    fn rotate_about_turns_clockwise_on_a_y_down_canvas() {
        let center = Point { x: 10.0, y: 20.0 };
        // (+1, 0) from the center turned 90 degrees points down (+y).
        let p = rotate_about(Point { x: 11.0, y: 20.0 }, center, 90.0);
        assert!((p.x - 10.0).abs() < 1e-12 && (p.y - 21.0).abs() < 1e-12);
        // The center itself never moves.
        assert_eq!(rotate_about(center, center, 37.0), center);
    }

    #[test]
    fn arrayed_offsets_stack_back_to_front() {
        assert_eq!(arrayed_offsets(false), &[0.0]);
        assert_eq!(
            arrayed_offsets(true),
            &[ARRAYED_OFFSET, 0.0, -ARRAYED_OFFSET]
        );
    }

    #[test]
    fn test_deg_rad_conversion() {
        assert!((deg_to_rad(180.0) - PI).abs() < 1e-10);
        assert!((deg_to_rad(90.0) - PI / 2.0).abs() < 1e-10);
        assert!((rad_to_deg(PI) - 180.0).abs() < 1e-10);
        assert!((rad_to_deg(PI / 2.0) - 90.0).abs() < 1e-10);
    }
}
