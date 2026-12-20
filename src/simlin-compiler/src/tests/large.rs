// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! Sizes: what is too large, and large reductions, which go through what they
//! combine a part at a time.

use super::*;
use FindingKind::TooLarge;

const TOO_LARGE: &str = "this makes the model larger than there is room for";

/// A model larger than there is room for is refused, whatever its sizes
/// multiply to.
#[test]
fn sizes_past_what_there_is_a_number_for() {
    refuse_with(
        "dim A = 65536\ndim B = 65536\ndim C = 65537\np[A] = 1\nq[B] = 1\nr[C] = 1",
        &[
            // 2^32 and 2^32 + 2^16 elements, which are 0 and 65,536 where 32
            // bits have no room for more.
            (
                "x[A,B] = 1\ny = SUM(x[*,*])\nz = x[3,4]",
                TooLarge,
                TOO_LARGE,
            ),
            (
                "x[A,C] = 1\ny = SUM(x[*,*])\nz = x[3,4]",
                TooLarge,
                TOO_LARGE,
            ),
            ("x[A,A,A,A,A] = 1", TooLarge, TOO_LARGE),
            // No variable is large in these, only what an equation works with
            // on the way.
            ("y = STDDEV(p[*] * r[*])", TooLarge, TOO_LARGE),
            (
                "y = VECTOR SELECT(p[*], r[*], 0, 0, 0)",
                TooLarge,
                TOO_LARGE,
            ),
            (
                "y = SUM(VECTOR SELECT(p[*], r[*], 0, 0, 0) * p[*])",
                TooLarge,
                TOO_LARGE,
            ),
            ("y = SUM(PREVIOUS(p[*] * r[*], 0))", TooLarge, TOO_LARGE),
        ],
    );
    refuse(&[
        (
            "dim K = 60000000\nx = 1",
            TooLarge,
            "the dimension 'K' has 60000000 elements, and the most there can be is 50000000",
        ),
        (
            "dim K = 4000000000\nx = SIZE(K)",
            TooLarge,
            "has 4000000000 elements",
        ),
    ]);
    // Once there is no room there is none for the rest, and saying so once is enough.
    let text = "dim A = 65536\nx[A,A] = 1\ny[A,A] = 2\nz[A,A] = x[A,A]";
    let found = compile(text, Limits::default()).unwrap_err();
    let told: Vec<_> = found
        .iter()
        .map(|f| (f.kind, f.variable.as_deref()))
        .collect();
    assert_eq!(told, [(TooLarge, Some("x"))]);
    // Only counted, which takes no room.
    check_with(
        "dim A = 65536\ndim C = 65537\np[A] = 1\nr[C] = 1",
        &[("y = SIZE(p[*] * r[*])", "y", &[4295032832.0])],
    );
}

/// Everything that takes room counts: elements, equations, tables, what is
/// worked with on the way, and an order among elements.
#[test]
fn what_there_is_no_room_for() {
    let limits = Limits {
        numbers: 10_000,
        ..Limits::default()
    };
    let head = "dim Hun = 100\ndim Four = 40\nh[Hun] = TIME\ni[Four] = TIME\n";
    let refuse =
        |text: &str| refuse_within(limits, &[(&format!("{head}{text}"), TooLarge, TOO_LARGE)]);
    let run = |text: &str| assert!(compile(&format!("{head}{text}"), limits).is_ok(), "{text}");
    run("x[Hun,Four] = TIME");
    // Many that fit, but not together.
    refuse("x[Hun,Four] = TIME\ny[Hun,Four] = TIME\nz[Hun,Four] = TIME");
    // Models in models twice over.
    let doubled = |n: usize| {
        (0..n)
            .map(|i| format!("model m{i}\nmodule a = m{0}\nmodule b = m{0}\n", i + 1))
            .collect::<String>()
    };
    run(&format!("module top = m0\n{}model m4\nx = 1", doubled(4)));
    refuse(&format!("module top = m0\n{}model m20\nx = 1", doubled(20)));
    // What an equation works with on the way.
    run("x[Hun] = h[Hun] * 2 + h[Hun]");
    refuse(&format!(
        "x[Hun,Four] = {}",
        ["h[Hun] * i[Four]"; 4].join(" + ")
    ));
    // Terms of one long equation, and the same for each element that waits for
    // another.
    let long = |n: usize| vec!["TIME"; n].join(" * ");
    run(&format!("x = {}", long(500)));
    run(&format!("x[Four] = x[Four - 1] + {}", long(5)));
    refuse(&format!("x[Four] = x[Four - 1] + {}", long(90)));
    refuse(&format!(
        "x[Hun] = 1\n{}",
        (1..=30)
            .map(|k| format!("z{k} = {}", long(100)))
            .collect::<Vec<_>>()
            .join("\n")
    ));
    // Each may wait for any other.
    refuse("x[Hun] = IF H = 1 THEN 1 ELSE x[TIME]");
    // Each waits for all of those before.
    refuse("x[Hun,Four] = IF H = 1 THEN 1 ELSE SUM(x[H - 1,*])");
}

/// 20 by 30 points, gone through at once and by place: in one order, so with
/// the same bits.
#[test]
fn a_reduction_in_a_loop_gives_the_same_bits() {
    let head = "run 0 to 1 by 1\ndim D = 20\ndim E = 30\ndim F = 3\ndim O = 1\nw[E] = E + TIME\nx[D] = D\nm[D,E] = D * 1000 + E + TIME\nn[E,D] = E * 1000 + D\nk[F] = F\none[O] = 2\n";
    let rows = [
        "y = SUM(x[*] * w[*])",
        "y = SUM(1 / (x[*] + w[*] * 0.1)) - TIME * 0",
        "y[D] = SUM(IF w[*] > x THEN w[*] - x ELSE 0)",
        "y = MEAN(x[*] / w[*])",
        "y = MAX(x[*] * 3 - w[*])",
        "y = MIN(x[*] * 3 - w[*])",
        "y = PROD(1 + 0.001 * x[*] * w[*])",
        "y = STDDEV(x[*] * w[*])",
        // Arrays that have both, in either order, by position, and past the
        // end.
        "y[D] = SUM(m[D,*] * w[*])",
        "y[D] = SUM(n[*,D] - w[*])",
        "y[D] = SUM(m[D - 1,*])",
        "y[D] = SUM(w[2:21] / x)",
        "y[E] = SUM(m[*,E + 1] / x[*])",
        "y = SUM(x[*] * w[*] / k[*] * SUM(k[*] / x[*]))",
        "y = SUM(IF E = 30 THEN 0 ELSE x[*] / w[E + 1])",
        "y = SUM(x[*] / w[E + 1])",
        // Along the one that goes past the end.
        "y = SUM(w[E + 1] / x[*])",
        "y = SUM(IF E = 30 THEN 0 ELSE w[E + 1] / x[*])",
        "y = SUM(n[E + 1,*])",
        "y = SUM(D * w[*] / E)",
        "dim P = 2 of D\ny = SUM(x[*:P] / w[*])",
        // An index worked out as it runs, one arm or the other, a table, and
        // what has a state inside.
        "y = SUM(w[1 + INT(x[*])] / w[*])",
        "y[D] = SUM(m[1 + INT(TIME),*] / x)",
        "y = IF TIME > 0 THEN SUM(x[*] / w[*]) ELSE -SUM(x[*] - w[*])",
        "table t = (0,0) (99,33)\ny = SUM(t(x[*]) / w[*])",
        "y = SUM(PREVIOUS(x[*] / w[*], 1) * w[*])",
        // What stays the same in the loop, and what is wanted by two equations.
        "y = SUM(EXP(-x[*]) * w[*])\nz = SUM(EXP(-x[*]) * w[*]) / 2",
        "y = SUM(EXP(-x[*] / k[2]) + w[*])",
        "stock y = 0 + in\nin = SUM(x[*] / w[*])",
        // A dimension of one element in front has only the one place to go
        // along.
        "y = SUM(one[*] * x[*] / w[*])",
        "y[D] = SUM(one[*] / w[*] * x)",
        "y = SUM(VECTOR SELECT(k[*] > 1, k[*] * TIME, 0, 0, 0) * x[*] / w[*])",
    ];
    let bits = |text: &str, limits: Limits| {
        let (compiled, specs) = compile(text, limits).unwrap_or_else(|f| panic!("{text}\n{f:?}"));
        let mut run = Run::new(compiled, specs).unwrap();
        run.to_end().unwrap();
        let values = run.compiled().values();
        values
            .iter()
            .map(|(n, at)| {
                (
                    n.clone(),
                    run.series(*at).map(f64::to_bits).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    let at_once = Limits {
        at_once: u64::MAX / 200,
        ..Limits::default()
    };
    for row in rows {
        let text = format!("{head}{row}");
        assert_eq!(bits(&text, in_loops()), bits(&text, at_once), "{row}");
    }
    // In numbers a person can check.
    let pairs = |f: fn(f64, f64) -> f64| {
        (1..=20)
            .flat_map(|d| (1..=30).map(move |e| f(f64::from(d), f64::from(e))))
            .fold(0.0, |s, x| s + x)
    };
    check_within(
        in_loops(),
        &[
            (
                &format!("{head}y = SUM(1 / (x[*] + w[*] * 0.1))"),
                "y",
                &[
                    pairs(|d, e| 1.0 / (d + e * 0.1)),
                    pairs(|d, e| 1.0 / (d + (e + 1.0) * 0.1)),
                ],
            ),
            (&format!("{head}y[D] = SUM(m[D - 1,*])"), "y[1]", &[NAN]),
            (
                &format!("{head}y[D] = SUM(m[D - 1,*])"),
                "y[2]",
                &[30_465.0, 30_495.0],
            ),
        ],
    );
}

/// Every pair of 5,000: 25 million points, and none of the lists there are is
/// that long.
#[test]
fn every_pair_of_many_takes_little_memory() {
    for text in [
        "dim D = 5000\ndim E = 5000\nw[E] = E + TIME\nz[D] = D\nx[D] = D\ny[D] = SUM(IF w[*] > x * z THEN w[*] - x ELSE 0)\nt = SUM(ABS(x[*] - w[*] * 2 + z[*]))",
        "dim O = 1\ndim D = 5000\ndim E = 5000\none[O] = 2\nw[E] = E + TIME\nx[D] = D\ny = SUM(one[*] * x[*] * w[*])",
    ] {
        let (compiled, _) = compile(text, Limits::default()).unwrap();
        let p = compiled.program();
        assert!(
            p.places.len() + p.image.len() < 100_000,
            "{} places, {} numbers",
            p.places.len(),
            p.image.len()
        );
    }
}
