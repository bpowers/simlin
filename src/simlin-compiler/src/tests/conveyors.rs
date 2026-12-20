// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

//! What a conveyor means. The numbers are from isee's documentation and XMILE
//! 1.0 where they give any, and are worked out by hand where they do not. What a
//! quotation is from is said in `belt.rs`, which has the addresses, and in
//! `lower/conveyor.rs`.

use super::*;

/// 100 enters at the start and nothing after.
const ONCE: &str = "run 0 to 6 by 1\nin = IF TIME = 0 THEN 100 ELSE 0\n";

#[test]
fn material_leaves_when_it_has_ridden_its_time() {
    let six = "in = IF TIME = 0 THEN 6 ELSE 0\n";
    check_with(
        six,
        &[
            (
                "run 0 to 3 by 1\nconveyor s = 0 + in - out | len 2",
                "out",
                &[0.0, 0.0, 6.0, 0.0],
            ),
            (
                "run 0 to 2 by 0.5\nconveyor s = 0 + in - out | len 1",
                "s",
                &[0.0, 3.0, 3.0, 0.0],
            ),
            // Half a step or more is a step, and there is always one.
            (
                "run 0 to 3 by 1\nconveyor s = 0 + in - out | len 1.5",
                "out",
                &[0.0, 0.0, 6.0, 0.0],
            ),
            (
                "run 0 to 3 by 1\nconveyor s = 0 + in - out | len 0.2",
                "out",
                &[0.0, 6.0, 0.0],
            ),
        ],
    );
    check_with(
        "run 0 to 4 by 1",
        &[
            // It rides as long as the time was when it entered, so later material
            // may overtake it.
            (
                "conveyor s = 0 + in - out | len IF TIME = 0 THEN 3 ELSE 1\nin = IF TIME < 3 THEN TIME + 1 ELSE 0",
                "out",
                &[0.0, 0.0, 2.0, 4.0, 0.0],
            ),
            (
                "conveyor s = 0 + in - out | len 2 - TIME/2 + 0.01 | sample TIME < 1\nin = IF TIME = 2 THEN 6 ELSE 0",
                "out",
                &[0.0, 0.0, 0.0, 0.0, 6.0],
            ),
            (
                "conveyor s = 0 + in - out | len 1 | arrest TIME = 1\nin = TIME + 1",
                "out",
                &[0.0, 0.0, 1.0, 3.0, 4.0],
            ),
            (
                "conveyor s = 0 + in - out | len 1 | arrest TIME = 1\nin = TIME + 1",
                "in",
                &[1.0, 0.0, 3.0, 4.0, 5.0],
            ),
            // It brings what its table makes of its equation, or as the run starts
            // what its initial equation has.
            (
                "conveyor s = 0 + in - out | len 9\nin = (0,3) (4,11) of TIME",
                "in",
                &[3.0, 5.0, 7.0, 9.0, 11.0],
            ),
            (
                "conveyor s = 0 + in - out | len 9\nin = TIME + 4\ninit in = 50\nx = INIT(in)",
                "x",
                &[50.0],
            ),
            // Conditions that never change.
            (
                "conveyor s = 0 + in - out | len TIME + 1 | sample 0\nin = TIME + 1",
                "out",
                &[0.0, 1.0, 2.0, 3.0, 4.0],
            ),
            (
                "conveyor s = 7 + in - out | len 1 | arrest 1\nin = TIME + 1",
                "s",
                &[7.0],
            ),
            // Nothing flows in backwards.
            (
                "conveyor s = 0 + in - out | len 1\nin = TIME - 2",
                "in",
                &[0.0, 0.0, 0.0, 1.0, 2.0],
            ),
        ],
    );
}

/// The steady states that isee gives formulas for: a conveyor that starts with
/// that much on it, and goes on taking in the same, never changes.
#[test]
fn a_steady_state_stays() {
    let left = 0.9f64.powi(20);
    check_with(
        "run 0 to 10 by 0.25\nin = 8\nt = 5\nlost = 0.4",
        &[
            (
                "conveyor s = q + in - out - lost! | len t\nq = in*t*(1 - 0.4*(t - DT)/t/2)",
                "s",
                &[40.0 * (1.0 - 0.4 * 4.75 / 5.0 / 2.0)],
            ),
            (
                "conveyor s = q + in - out - lost! | len t\nq = in*t*(1 - 0.4*(t - DT)/t/2)",
                "out",
                &[8.0 * 0.6],
            ),
            (
                "conveyor s = q + in - out - lost! | len t\nq = in*t*(1 - 0.4*(t - DT)/t/2)",
                "lost",
                &[8.0 * 0.4],
            ),
            (
                "conveyor s = q + in - out - lost! | len t | exponential\nq = in*(1 - (1 - 0.4*DT)^(t/DT))/0.4",
                "s",
                &[8.0 * (1.0 - left) / 0.4],
            ),
            (
                "conveyor s = q + in - out - lost! | len t | exponential\nq = in*(1 - (1 - 0.4*DT)^(t/DT))/0.4",
                "lost",
                &[8.0 * (1.0 - left)],
            ),
            ("conveyor s = q + in - out | len t\nq = in*t", "out", &[8.0]),
        ],
    );
}

#[test]
fn a_linear_leak_takes_a_share_of_what_came_in() {
    check_with(
        ONCE,
        &[
            // Half of what came in, over a transit time of 5, "will leak 10% each time
            // period", and the next material, at 2, "25% of its material".
            (
                "conveyor s = 0 + in - out - a! | len 5\na = 0.5",
                "a",
                &[0.0, 10.0, 10.0, 10.0, 10.0, 10.0, 0.0],
            ),
            (
                "conveyor s = 0 + in - out - a! | len 2\na = 0.5",
                "a",
                &[0.0, 25.0, 25.0, 0.0],
            ),
            // The fraction is that of each step, and a leak of all leaves no
            // outflow.
            (
                "conveyor s = 0 + in - out - a! | len 4\na = TIME/4",
                "a",
                &[0.0, 6.25, 12.5, 18.75, 25.0, 0.0],
            ),
            // The same by a table of its own.
            (
                "conveyor s = 0 + in - out - a! | len 4\na = (0,0) (4,1) of TIME",
                "a",
                &[0.0, 6.25, 12.5, 18.75, 25.0, 0.0],
            ),
            ("conveyor s = 0 + in - out - a!(1) | len 4", "out", &[0.0]),
            // The first is served first where there is not enough for both.
            (
                "conveyor s = 0 + in - out - a! - b! | len 2\na = 0.8\nb = 0.8",
                "b",
                &[0.0, 40.0, 0.0],
            ),
            // A fraction that is no number is none, and none is more than all.
            (
                "conveyor s = 0 + in - out - a! - b! | len 2\na = 0/0\nb = 7",
                "b",
                &[0.0, 50.0, 50.0, 0.0],
            ),
        ],
    );
    check(&[(
        "run 0 to 6 by 1\nin = IF TIME < 2 THEN 100 ELSE 0\nconveyor s = 0 + in - out - a! | len IF TIME = 0 THEN 5 ELSE 2\na = 0.5",
        "a",
        &[0.0, 10.0, 35.0, 35.0, 10.0, 10.0, 0.0],
    )]);
}

/// Material that comes to one slat by different times.
#[test]
fn two_lots_on_one_slat() {
    let twice = "run 0 to 5 by 1\nin = IF (TIME = 0) OR (TIME = 2) THEN 100 ELSE 0\n";
    check_with(
        twice,
        &[
            // Of a slat that is emptied nothing goes on: what lands there leaks as
            // it would have by itself.
            (
                "conveyor s = 0 + in - out - a!0..0.5 | len IF TIME = 0 THEN 4 ELSE 2\na = 1",
                "a",
                &[0.0, 50.0, 50.0, 100.0, 0.0],
            ),
            // Each leaks where it would by itself: "the meaning of the leak zone is
            // determined based on the transit time when the material entered".
            (
                "conveyor s = 0 + in - out - a!0.5..1 | len IF TIME = 0 THEN 4 ELSE 2\na = 0.5",
                "a",
                &[0.0, 0.0, 0.0, 25.0, 75.0, 0.0],
            ),
            (
                "conveyor s = 0 + in - out - a!0..0.5 | len IF TIME = 0 THEN 4 ELSE 2\na = 0.5",
                "a",
                &[0.0, 25.0, 25.0, 50.0, 0.0],
            ),
        ],
    );
    // A whole unit is taken from the one with the longest ride, which no page says.
    // The leak that is on the first half of a ride takes its share of the other, of
    // which half is due to the first leak too.
    check(&[(
        "run 0 to 5 by 1\nin = IF (TIME = 0) OR (TIME = 2) THEN 1 ELSE 0\nconveyor s = 0 + in - out - a!whole - b!0..0.5 | len IF TIME = 0 THEN 4 ELSE 2\na = 1\nb = IF TIME = 3 THEN 1 ELSE 0",
        "b",
        &[0.0, 0.0, 0.0, 0.5, 0.0],
    )]);
    // One that is spread may come from a longer ride than what is there.
    let spread = "run 0 to 5 by 1\nin = IF TIME < 2 THEN 100 ELSE 0\nconveyor s = 0 + in@even - out - a!0..0.5 | len IF TIME = 0 THEN 2 ELSE 4\na = 0.5";
    check(&[
        (spread, "a", &[0.0, 25.0, 12.5, 6.25, 0.0]),
        (spread, "out", &[0.0, 50.0, 50.0, 25.0, 18.75, 12.5]),
    ]);
    // What is spread as what is there is, further back than new material enters, has
    // as long to leak as it rides.
    let third = 12.5 + 50.0 / 3.0;
    check(&[(
        "run 0 to 5 by 1\nin = IF TIME < 2 THEN 100 ELSE 0\nconveyor s = 0 + in@content - out - a! | len IF TIME = 0 THEN 4 ELSE 1\na = 0.5",
        "a",
        &[0.0, 12.5, third, third, third, 0.0],
    )]);
}

#[test]
fn a_leak_may_be_on_a_part_of_the_belt() {
    let two = "conveyor s = 0 + in - out - a!0..0.5 - b!0.5..1 | len 4\na = 0.5\nb = 0.5";
    let ignoring =
        "conveyor s = 0 + in - out - a!0..0.5 - b!0.5..1 | len 4 | ignore\na = 0.5\nb = 0.5";
    check_with(
        ONCE,
        &[
            // "Two 50% (0.5) leakages in this case would result in 75% (0.75) of
            // the incoming material being removed".
            (two, "out", &[0.0, 0.0, 0.0, 0.0, 25.0, 0.0]),
            (two, "b", &[0.0, 0.0, 0.0, 12.5, 12.5, 0.0]),
            // Ignoring earlier losses, "the outflow would be 0".
            (ignoring, "out", &[0.0]),
            (ignoring, "b", &[0.0, 0.0, 0.0, 25.0, 25.0, 0.0]),
            // Two of 0.1 on half the belt each are as one of 0.1 on all of it.
            (
                "conveyor s = 0 + in - out - a!0..0.5 - b!0.5..1 | len 4 | exponential\na = 0.1\nb = 0.1",
                "out",
                &[0.0, 0.0, 0.0, 0.0, 65.61, 0.0],
            ),
        ],
    );
    // One that is too narrow for the middle of any slat is on the slat where its own
    // middle is, and leaks its fraction there.
    check_with(
        ONCE,
        &[
            (
                "conveyor s = 0 + in - out - a!0..0.2 | len 2\na = 0.3",
                "a",
                &[0.0, 30.0, 0.0],
            ),
            (
                "conveyor s = 0 + in - out - a!0.6..0.6 | len 2\na = 0.3",
                "a",
                &[0.0, 0.0, 30.0, 0.0],
            ),
            // Between two, the one nearer the entry.
            (
                "conveyor s = 0 + in - out - a!0.8..0.8 | len 5\na = 0.3",
                "a",
                &[0.0, 0.0, 0.0, 0.0, 30.0, 0.0],
            ),
            (
                "conveyor s = 0 + in - out - a!1..1 | len 2\na = 0.3",
                "a",
                &[0.0, 0.0, 30.0, 0.0],
            ),
            (
                "conveyor s = 0 + in - out - a!0..0 | len 2 | exponential\na = 0.3",
                "a",
                &[0.0, 30.0, 0.0],
            ),
        ],
    );
    // Where a leak is goes by the time that its material was given as it entered:
    // this one, given 4, leaks over its last two steps, though what enters later
    // rides 8.
    check(&[(
        "run 0 to 6 by 1\nin = IF TIME = 0 THEN 100 ELSE 0.0\nconveyor s = 0 + in - out - a!0.5..1 | len IF TIME = 0 THEN 4 ELSE 8\na = 0.5",
        "a",
        &[0.0, 0.0, 0.0, 25.0, 25.0, 0.0],
    )]);
}

#[test]
fn an_exponential_leak_takes_a_share_of_what_is_there() {
    let much = "conveyor s = 0 + in - out - a! - b! | len 3 | exponential\na = 1\nb = 3";
    check_with(
        ONCE,
        &[
            // One without an end takes all, though all of it is without an end too.
            (
                "conveyor s = 0 + in - out - a! | len 3 | exponential\na = 1/0",
                "a",
                &[0.0, 100.0, 0.0],
            ),
            (
                "conveyor s = 0 + in - out - a! | len 3 | exponential\na = 0.1",
                "a",
                &[0.0, 10.0, 9.0, 8.1, 0.0],
            ),
            // Two add up, and share what there is where they come to more. A fraction
            // above 1 counts as 1, though it is for a unit of time.
            (much, "b", &[0.0, 50.0, 0.0]),
            (
                "run 0 to 2 by 0.5\nin = IF TIME = 0 THEN 80 ELSE 0\nconveyor s = 0 + in - out - a! | len 1.5 | exponential\na = 2",
                "a",
                &[0.0, 40.0, 20.0, 10.0, 0.0],
            ),
            (much, "s", &[0.0, 100.0, 0.0]),
        ],
    );
}

#[test]
fn a_leak_may_take_whole_units() {
    check(&[
        (
            "run 0 to 9 by 1\nin = 0.3\nconveyor s = 0 + in - out - a!whole | len 5\na = 0.99",
            "a",
            &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        ),
        // isee makes no exception of an exponential one: of 10, 8, 6 and 5 what is
        // due is 2.5, then 2.5 and 1.5 more, of which half a unit waits each time.
        (
            "run 0 to 5 by 1\nin = IF TIME = 0 THEN 10 ELSE 0\nconveyor s = 0 + in - out - a!whole | len 4 | exponential\na = 0.25",
            "a",
            &[0.0, 2.0, 2.0, 2.0, 1.0, 0.0],
        ),
        (
            "run 0 to 5 by 1\nin = IF TIME = 0 THEN 10 ELSE 0\nconveyor s = 0 + in - out - a!whole | len 4 | exponential\na = 0.25",
            "out",
            &[0.0, 0.0, 0.0, 0.0, 3.0, 0.0],
        ),
    ]);
}

/// Numbers that would be so but for their last bit: ten tenths are one, and one less
/// ten tenths is nothing.
#[test]
fn what_is_so_but_for_rounding_is_so() {
    let once = "run 0 to 1 by 0.1 save 1\nin = IF TIME = 0 THEN 10 ELSE 0\na = 1";
    let is_some = |of: &str| format!("x = IF {of} > 0 THEN 1 ELSE 0");
    let whole = format!("{once}\nconveyor s = 0 + in - out - a!whole | len 1");
    let emptied = format!(
        "{once}\nconveyor s = 0 + in - out - a! | len 1\n{}",
        is_some("out")
    );
    let full = format!(
        "conveyor s = 0, 0.1, 0.7 + in - out | len 3 | capacity 0.8\nin = 9\n{}",
        is_some("in")
    );
    let forty_ninth = 1.0 / 49.0;
    check(&[
        (&whole, "a", &[0.0, 10.0]),
        (&whole, "out", &[0.0, 0.0]),
        (&emptied, "x", &[0.0, 0.0]),
        (&full, "x", &[0.0, 1.0]),
        (
            "run 0 to 1 by 0.1 save 1\nin = 1\nconveyor s = 0 + in - out | len 5 | discrete",
            "s",
            &[0.0, 1.0],
        ),
        // The second number of a list from when it is time for that.
        (
            &format!("run 0 to 1 by {forty_ninth} save 1\nconveyor s = 4, 8 - out | len 2"),
            "out",
            &[4.0, 8.0],
        ),
    ]);
}

#[test]
fn a_capacity_and_a_limit_hold_inflows_back() {
    // What a flow does not bring stays in the stock that it comes from, and
    // whatever reads it sees what it brought.
    let full = "stock src = 100 - in\nin = 10\nconveyor s = 0 + in - out | len 3 | capacity 25\nreader = in*2";
    // What another conveyor delivers is taken whatever the capacity, and takes up
    // room.
    let fed =
        "conveyor p = 30 - o | len 3\nconveyor s = 0 + o + in - out | len 9 | capacity 25\nin = 10";
    check_with(
        "run 0 to 4 by 1",
        &[
            (full, "in", &[10.0, 10.0, 5.0, 10.0, 10.0]),
            (full, "reader", &[20.0, 20.0, 10.0, 20.0, 20.0]),
            (full, "src", &[100.0, 90.0, 80.0, 75.0, 65.0]),
            (fed, "o", &[10.0, 10.0, 10.0, 0.0]),
            (fed, "in", &[10.0, 0.0]),
            // They are served in the order that they are written.
            (
                "conveyor s = 0 + x + y - out | len 9 | limit 8\nx = 6\ny = 6",
                "y",
                &[2.0],
            ),
            (
                "conveyor s = 0 + x + y + z - out | len 9 | limit 14 | capacity 13.5\nx = 6\ny = 6\nz = 6",
                "z",
                &[1.5, 0.0],
            ),
            // One that is no number is none, and one below 0 is 0.
            (
                "conveyor s = 0 + x + y - out | len 9 | limit 0/0 | capacity 0/0\nx = 6\ny = 6",
                "y",
                &[6.0],
            ),
            (
                "conveyor s = 0 + x - out | len 9 | capacity 0 - 5\nx = 6",
                "x",
                &[0.0],
            ),
        ],
    );
    check(&[(
        "run 0 to 1 by 0.25\nconveyor s = 0 + in - out | len 3 | limit 8\nin = 10",
        "in",
        &[8.0],
    )]);
}

#[test]
fn a_discrete_conveyor_takes_whole_units() {
    check_with(
        "run 0 to 2 by 0.5",
        &[
            (
                "conveyor s = 0 + in - out | len 5 | discrete\nin = 1.5",
                "s",
                &[0.0, 0.0, 1.0, 2.0, 3.0],
            ),
            (
                "conveyor s = 0 + in - out | len 5 | discrete | capacity 1.9\nin = 9",
                "s",
                &[0.0, 1.0],
            ),
            // Units that waited for room do not enter while it stands still.
            (
                "conveyor s = 0 + in - out | len 9 | discrete | capacity IF TIME < 1 THEN 1.9 ELSE 10 | arrest TIME = 1\nin = 3.8",
                "in",
                &[2.0, 0.0, 0.0, 6.0, 4.0],
            ),
            // Nor does one more than there is room for, though neither inflow
            // brings too much by itself.
            (
                "conveyor s = 0 + x + y - out | len 9 | discrete | capacity 1.9\nx = 1.9\ny = 1.9",
                "y",
                &[0.0],
            ),
            // Two inflows share the room there is for whole units.
            (
                "conveyor s = 0 + x + y - out | len 5 | discrete | capacity 5\nx = 6\ny = 6",
                "y",
                &[4.0, 0.0],
            ),
            // All of a unit of time's worth may enter in one step, and then no
            // more until the next.
            (
                "conveyor s = 0 + in - out | len 5 | discrete | limit 3\nin = 8",
                "in",
                &[6.0, 0.0, 6.0, 0.0, 6.0],
            ),
            // Each unit of time's material is together at that unit's start
            // (XMILE 1.0 section 3.7.2).
            (
                "conveyor s = 12 + in - out | len 2 | discrete\nin = 0",
                "out",
                &[0.0, 12.0, 0.0, 12.0, 0.0],
            ),
        ],
    );
    // A unit of time begins at its step, though the step's time is a little less:
    // 100 steps of 0.29 are 28.999999999999996.
    let mut run = ready(
        "run 0 to 29 by 0.29\nconveyor s = 0 + in - out | len 5 | discrete | limit 3\nin = 100\nt = TIME",
    );
    run.to_end().unwrap();
    assert!(series(&run, "t")[100] < 29.0);
    let enters: Vec<bool> = series(&run, "in")[96..].iter().map(|v| *v > 0.0).collect();
    assert_eq!(enters, [false, true, false, false, true]);
}

#[test]
fn a_list_says_what_leaves_in_each_unit_of_time() {
    // isee: with a DT of 1/4, "specifying 4,8 would put 1 each in slats 1,2,3,4 and
    // 2 each in slats 5,6,7,8".
    let list = "run 0 to 2 by 0.25\nconveyor s = 4, 8 - out | len 2\nx = s[4]\ny = s[5]\nz = s[9]";
    check(&[
        (list, "out", &[4.0, 4.0, 4.0, 4.0, 8.0, 8.0, 8.0, 8.0, 0.0]),
        (list, "s", &[12.0, 11.0, 10.0, 9.0, 8.0, 6.0, 4.0, 2.0, 0.0]),
        (list, "x", &[1.0, 2.0, 2.0, 2.0, 2.0, 0.0]),
        (list, "z", &[NAN]),
        // The last goes on where the ride is longer, whether or not there are as
        // many as slats, and the rest are left out where it is shorter.
        (
            "run 0 to 4 by 1\nconveyor s = 5, 2 - out | len 4",
            "s",
            &[11.0, 6.0, 4.0, 2.0, 0.0],
        ),
        (
            "run 0 to 1 by 0.5\nconveyor s = 3, 7 - out | len t\nt = 1",
            "s",
            &[3.0, 1.5, 0.0],
        ),
        // A part of a unit of time at the end has one of its own.
        (
            "run 0 to 2 by 0.5\nconveyor s = 4, 6 - out | len 1.5",
            "out",
            &[4.0, 4.0, 12.0, 0.0],
        ),
        // One with a comma after it is a list, and what is in one is worked out.
        (
            "run 0 to 2 by 1\nconveyor s = 5, - out | len 2",
            "s",
            &[10.0, 5.0, 0.0],
        ),
        (
            "run 0 to 2 by 1\nconveyor s = a, a*3 - out | len 2\na = 2",
            "s",
            &[8.0, 6.0, 0.0],
        ),
        (
            "run 0 to 1 by 0.5\nconveyor s = 3, 7 - out | len 2 | discrete",
            "out",
            &[0.0, 6.0, 0.0],
        ),
    ]);
}

#[test]
fn an_element_of_an_array_may_have_a_list_of_its_own() {
    let text = "run 0 to 3 by 1\ndim D = a b c\nconveyor s[a] = 1, 2 - out | len k\ns[b] = 6\ns[c] = s[a], 0\nk[a] = 2\nk[b] = 3\nk[c] = 2\nall = SUM(s[*])\nn[D] = SIZE(s)";
    check(&[
        (text, "s[a]", &[3.0, 2.0, 0.0]),
        (text, "s[b]", &[6.0, 4.0, 2.0, 0.0]),
        (text, "s[c]", &[3.0, 0.0]),
        (text, "out[a]", &[1.0, 2.0, 0.0]),
        (text, "out[b]", &[2.0, 2.0, 2.0, 0.0]),
        (text, "all", &[12.0, 6.0, 2.0, 0.0]),
        (text, "n[b]", &[3.0]),
    ]);
}

#[test]
fn inflows_may_be_spread_along_the_belt() {
    check_with(
        "run 0 to 4 by 1\nin = IF TIME = 0 THEN 100 ELSE 0",
        &[
            (
                "conveyor s = 0 + in@even - out | len 5",
                "out",
                &[0.0, 20.0],
            ),
            // "A leak fraction of 0.5 will only result in approximately 25% of the
            // material leaking".
            (
                "conveyor s = 0 + in@even - out - a! | len 100\na = 0.5",
                "a",
                &[0.0, 0.5, 0.495, 0.49, 0.485],
            ),
            (
                "conveyor s = 0 + in@content - out | len 3",
                "out",
                &[0.0, 0.0, 0.0, 100.0, 0.0],
            ),
            // A table's x is how long material has to go: it is "effectively a
            // probability density function" of the delay.
            (
                "table t = (0,4) (0.25,4) (0.2501,1) (0.5,1) (0.5001,0) (1,0)\nconveyor s = 0 + in@t - out | len 4",
                "out",
                &[0.0, 80.0, 20.0, 0.0],
            ),
        ],
    );
    check(&[(
        "run 0 to 4 by 1\nin = IF TIME = 0 THEN 8 ELSE 0\nconveyor s = 1, 0, 3 + in@content - out | len 3",
        "out",
        &[1.0, 0.0, 11.0, 0.0],
    )]);
    // A leak lands as far along the next belt as it was on its own.
    let mut run = ready(
        "run 0 to 4 by 1\nconveyor p = 30 - o - a! | len 3 | exponential\na = 0.5\nconveyor s = 0 + a@source - out | len 3 + 0*TIME\nfirst = s[1]\nlast = s[3]\nnear = p[1]\nfar = p[3]",
    );
    run.to_end().unwrap();
    let at = |n: &str, i: usize| series(&run, n)[i];
    assert_eq!(
        (at("first", 1), at("last", 1)),
        (at("near", 0) / 2.0, at("far", 0) / 2.0)
    );
    // Where two slats are as near, on the one nearer the exit.
    check(&[(
        "run 0 to 3 by 1\nconveyor p = 8 - o - a! | len 1 | exponential\na = 0.5\nconveyor s = 0 + a@source - out | len 2",
        "out",
        &[0.0, 4.0, 0.0],
    )]);
}

/// "If the two conveyors have the same (constant) transit time and the leakage is
/// exponential, then no delay is introduced": who enters together leaves together,
/// by whichever way.
#[test]
fn what_leaks_goes_on_beside_what_it_leaked_from() {
    let chain = |p: &str, leak: &str, s: &str| {
        format!(
            "run 0 to 6 by 1\nin = IF TIME = 0 THEN 80 ELSE 0\nconveyor p = 0 + in - o - a!{leak} | len {p}\na = 0.5\nconveyor s = 0 + a@source - out | len {s}\nk = 3\nn = 3"
        )
    };
    let (all, at_once): (&[f64], &[f64]) =
        (&[0.0, 40.0, 20.0, 10.0, 0.0], &[0.0, 0.0, 0.0, 70.0, 0.0]);
    for (p, s) in [("3 | exponential", "3"), ("k | exponential", "k")] {
        let text = chain(p, "", s);
        check(&[
            (&text, "a", all),
            (&text, "o", &[0.0, 0.0, 0.0, 10.0, 0.0]),
            (&text, "out", at_once),
            (&text, "s", &[0.0, 0.0, 40.0, 60.0, 0.0]),
        ]);
    }
    // "If leakages are linear, not on a 0 to 100 leak zone, or if transit times are
    // variable or differ between the 2 conveyors, then a delay of approximately DT is
    // effectively introduced."
    let late = &[0.0, 0.0, 0.0, 0.0, 70.0, 0.0];
    check(&[
        (&chain("3 | exponential", "", "3 + 0*TIME"), "out", late),
        (
            &(chain("t | exponential", "", "t") + "\nt = 3 + 0*TIME"),
            "out",
            late,
        ),
        // One of the two can be given another number as the model runs.
        (&chain("k | exponential", "", "n"), "out", late),
        (
            &chain("3 | exponential", "", "2"),
            "out",
            &[0.0, 0.0, 0.0, 60.0, 10.0, 0.0],
        ),
        (&chain("3 | exponential", "!0..0.99", "3"), "out", late),
        (
            &chain("3", "", "3"),
            "out",
            &[0.0, 0.0, 0.0, 0.0, 40.0, 0.0],
        ),
    ]);
    // What the second one's flow is part of cannot wait for it, and a leak may not
    // depend on what leaves with it: "a delay of DT will also be introduced".
    let circle = chain("3 | exponential", "", "3").replace("a = 0.5", "a = 0.5 + 0*out");
    check(&[(&circle, "out", late)]);
    // Of each element its own, and from one that stands still nothing.
    let arrayed = "run 0 to 4 by 1\ndim D = x y\nk[x] = 1\nk[y] = 3\nin[D] = IF TIME = 0 THEN 80 ELSE 0\nconveyor p[D] = 0 + in - o - a! | len k[D] | exponential | arrest TIME = 1\na[D] = 0.5\nconveyor s[D] = 0 + a@source - out | len k[D]";
    check(&[
        (arrayed, "out[x]", &[0.0, 0.0, 40.0, 0.0]),
        (arrayed, "out[y]", &[0.0, 0.0, 0.0, 0.0, 70.0]),
    ]);
    // In a model that is used, by what it is given there.
    let inside = |k: &str| {
        format!(
            "run 0 to 6 by 1\nlong = {k}\nmodule m = sub k<-long\nmodel sub\nk = 9\n{}",
            chain("k | exponential", "", "k")
                .replace("run 0 to 6 by 1\n", "")
                .replace("\nk = 3", "")
        )
    };
    check(&[
        (&inside("3"), "m\u{b7}out", at_once),
        (&inside("3 + 0*TIME"), "m\u{b7}out", late),
    ]);
    // One that goes onto a conveyor for each of more elements does so on each.
    let more = "run 0 to 4 by 1\ndim D = x y\ndim E = p q\nin[D] = IF TIME = 0 THEN 80 ELSE 0\nconveyor p[D] = 0 + in - o - a! | len 3 | exponential\na[D] = 0.5\nconveyor s[E,D] = 0 + a@source - out | len 3";
    check(&[(more, "out[q,x]", &[0.0, 0.0, 0.0, 70.0, 0.0])]);
}

/// "Every slat holds an integer quantity. Any leftover from this distribution is put
/// in the slat that will exit first", where a leak is of whole units.
#[test]
fn one_that_leaks_whole_units_starts_with_whole_units() {
    let start = |options: &str| format!("conveyor s = 10 - out - a!{options} | len 4\na = 0.4");
    at_start(
        &start("whole"),
        &[
            ("s[1]", 4.0),
            ("s[2]", 2.0),
            ("s[3]", 2.0),
            ("s[4]", 2.0),
            ("s", 10.0),
        ],
    );
    let evenly = 10.0 / 3.4;
    at_start(
        &start(""),
        &[("s[1]", evenly * 0.7), ("s[4]", evenly), ("s", 10.0)],
    );
    // The leftover may be a part, and what is no whole number of units has one.
    at_start(
        "conveyor s = 2.5 - out - a!whole | len 4\na = 0",
        &[("s[1]", 2.5), ("s[2]", 0.0), ("s[4]", 0.0)],
    );
    // Whoever writes a list has said what is on each.
    at_start(
        "conveyor s = 1.5, 2.5 - out - a!whole | len 2\na = 0",
        &[("s[1]", 1.5), ("s[2]", 2.5)],
    );
}

/// "The initial value will be decreased to match the capacity, with individual slats
/// scaled accordingly".
#[test]
fn one_starts_with_no_more_than_its_capacity() {
    let start = |x: &str, cap: &str| {
        format!("conveyor s = {x} - out | len 4 | capacity cap\ncap = {cap}\nn = INIT(s)")
    };
    at_start(
        &start("100", "40"),
        &[("s", 40.0), ("n", 40.0), ("s[1]", 10.0), ("s[4]", 10.0)],
    );
    at_start(&start("cap*2", "40"), &[("s", 40.0)]);
    at_start(&start("30", "40"), &[("s", 30.0)]);
    at_start(&start("30", "0 - 5"), &[("s", 0.0)]);
    // One that is no number is no limit.
    at_start(&start("30", "0/0"), &[("s", 30.0)]);
    // That is said of a total, and a list says what is on each.
    let list = start("30, 40, 50, 60", "40");
    at_start(&list, &[("s", 180.0), ("n", 180.0)]);
    let arrayed = "dim D = a b\nconveyor s[a] = 100 - out | len 4 | capacity cap[D]\ns[b] = 30, 30\ncap[D] = 40";
    at_start(arrayed, &[("s[a]", 40.0), ("s[b]", 120.0)]);
    // Nothing waits for how much there is room for nothing on.
    at_start(
        "conveyor s = 0 + in - out | len 4 | capacity 10 + s\nin = 4",
        &[("s", 0.0), ("in", 4.0)],
    );
}

/// The mean ride that is asked for is the one there is, by isee's formula for the
/// transit time: `average_delay/LOOKUPMEAN(profile)`.
#[test]
fn a_profile_gives_the_mean_delay_that_it_is_scaled_for() {
    let mut run = ready(
        "run 0 to 40 by 0.0625\ntable p = (0,0) (0.2,1) (0.5,0.3) (1,0)\nt = 8/LOOKUPMEAN(p, 1)\nin = IF TIME = 0 THEN 16 ELSE 0\nconveyor s = 0 + in@p - out | len t\nstock sum = 0 + weighed\nweighed = out*TIME",
    );
    run.to_end().unwrap();
    let mean = *series(&run, "sum").last().unwrap();
    assert!((mean - 8.0).abs() < 0.04, "{mean}");
}

/// "The expected value of X", by how much there is at each: a table that is as
/// high everywhere has it in the middle, and one that rises from 0 at two thirds.
#[test]
fn the_mean_of_a_table() {
    let table = "table p = (0,1) (2,1)\ntable q = (0,0) (3,6)\nk = 1";
    at_start(
        table,
        &[
            ("LOOKUPMEAN(p)", 1.0),
            ("LOOKUPMEAN(p, 1)", 0.5),
            ("LOOKUPMEAN(p, 9)", 1.0),
            ("LOOKUPMEAN(q)", 2.0),
            ("LOOKUPMEAN(q, 1.5)", 1.0),
            // Of nothing there is none.
            ("LOOKUPMEAN(p, 0)", NAN),
        ],
    );
    let of = |x: &str| format!("{table}\nx = LOOKUPMEAN({x})");
    refuse(&[
        (&of("k"), FindingKind::Table, "'k' has no table of its own"),
        (
            &of("1"),
            FindingKind::Arguments,
            "is the name of a variable with one table",
        ),
        (
            &of("p, k"),
            FindingKind::Unsupported,
            "how far LOOKUPMEAN goes has to be a number",
        ),
    ]);
}

/// A table goes into a module by a connection, as a value does.
#[test]
fn a_profile_may_come_from_outside_the_module() {
    let text = "run 0 to 4 by 1\ntable p = (0,4) (0.25,4) (0.2501,1) (0.5,1) (0.5001,0) (1,0)\nx = LOOKUP(p, 0.3)\nmodule m = sub q<-p\nmodel sub\ntable q = (0,0) (1,1)\nmean = LOOKUPMEAN(q)\nin = IF TIME = 0 THEN 100 ELSE 0\nconveyor s = 0 + in@q - out | len 4\ny = LOOKUP(q, 0.3)\nz = q(0.1)";
    let (compiled, specs) = compile(text, Limits::default()).unwrap();
    let mut run = Run::new(compiled, specs).unwrap();
    run.to_end().unwrap();
    assert_eq!(series(&run, "m\u{b7}out")[..3], [0.0, 80.0, 20.0]);
    assert_eq!(
        (series(&run, "m\u{b7}y")[0], series(&run, "m\u{b7}z")[0]),
        (1.0, 4.0)
    );
    let mean = series(&run, "m\u{b7}mean")[0];
    assert!((mean - 0.175).abs() < 1e-3, "{mean}");
}

/// What reads a conveyor's flows waits for them, and for nothing else.
#[test]
fn a_conveyor_is_equations_like_any_other() {
    let begins = "conveyor s = 6 - out | len 3\nx = INIT(out)\ny = PREVIOUS(out, -1)\nz = INIT(SUM(s)) + INIT(s[1])";
    let twice = "dim D = a b\nx[D] = f(TIME*k, 2)\nk[D] = IF D = 1 THEN 1 ELSE 10\nmodel f(p, t) = o\np = 0\nt = 1\no = lost + out\nlost = 0.5\nin = p\nconveyor s = 0 + in - out - lost! | len t";
    check_with(
        "run 0 to 4 by 1",
        &[
            (begins, "x", &[2.0]),
            (begins, "y", &[-1.0, 2.0, 2.0, 2.0, 0.0]),
            (begins, "z", &[8.0]),
            // In a ring none waits for another.
            (
                "conveyor a = 3 + y - x | len 1\nconveyor b = 5 + x - y | len 1",
                "a",
                &[3.0, 5.0, 3.0, 5.0, 3.0],
            ),
            (
                "conveyor a = 3, 1 + x - x | len 2",
                "x",
                &[3.0, 1.0, 3.0, 1.0, 3.0],
            ),
            // A capacity may depend on what leaves, a time on what is there, and a
            // leak on how much there is at the start.
            (
                "conveyor s = 2, 2 + in - out | len 2 | capacity 4 + out\nin = 9",
                "in",
                &[4.0, 2.0, 6.0, 0.0, 9.0],
            ),
            (
                "conveyor s = 6 - out - a! | len 3\na = MIN(1, s/12)",
                "a",
                &[1.2, 0.48, 0.11733333333333332, 0.0],
            ),
            // What leaves an array of them joins a stock that is not arrayed as a
            // whole, or another conveyor.
            (
                "dim D = a b\nconveyor c[D] = D*2 - f | len 2\nstock s = 0 + f",
                "s",
                &[0.0, 3.0, 6.0],
            ),
            (
                "dim D = a b\nconveyor c[D] = D*2 - f | len 2\nconveyor s = 0 + f - o | len 2",
                "o",
                &[0.0, 0.0, 3.0, 3.0, 0.0],
            ),
            (
                "dim D = a b\nstock s = 20 - in\nconveyor c[D] = 0 + in - f | len 2\nin[D] = D",
                "s",
                &[20.0, 17.0, 14.0, 11.0, 8.0],
            ),
            // In a function that is called for an array there is one for each
            // element.
            (twice, "x[a]", &[0.0, 0.0, 0.25, 1.25, 2.25]),
            (twice, "x[b]", &[0.0, 0.0, 2.5, 12.5, 22.5]),
        ],
    );
    // But one over a part of the flow's dimension is not given all of it.
    refuse(&[(
        "dim All = 3\ndim D = 2 of All\nconveyor c[All] = 0 - f | len 2\nstock s[D] = 0 + f",
        FindingKind::Dimensions,
        "where one value belongs",
    )]);
}

/// In a module of a function that is called for an array there is a conveyor for
/// each element, over the caller's dimensions, which are not its own.
#[test]
fn a_conveyor_in_a_module_of_a_function() {
    let inner = "run 0 to 4 by 1\ndim D = a b\nx[D] = f(TIME*k)\nk[D] = IF D = 1 THEN 1 ELSE 10\nmodel f(p) = o\np = 0\nmodule m = inner q<-p\n";
    let text = |o: &str| {
        format!("{inner}o = {o}\nmodel inner\nq = 0\nin = q\nconveyor s = 6 + in - out | len 2")
    };
    // What was there leaves 3 and 3, and what came in at 1, 2 and 3 leaves two
    // steps later.
    let (out, near) = (text("m.out"), text("m.s[1]"));
    check(&[
        (&out, "x[a]", &[3.0, 3.0, 0.0, 1.0, 2.0]),
        (&out, "x[b]", &[3.0, 3.0, 0.0, 10.0, 20.0]),
        (&near, "x[b]", &[3.0, 3.0, 0.0, 10.0, 20.0]),
        (&text("m.s"), "x[b]", &[6.0, 3.0, 10.0, 30.0, 50.0]),
        (&text("SIZE(m.s)"), "x[b]", &[2.0]),
    ]);
}

/// The value of `x` as a run starts, for each equation it may have.
#[track_caller]
fn at_start(model: &str, rows: &[(&str, f64)]) {
    for (equation, want) in rows {
        let mut run = ready(&format!("{model}\nx = {equation}"));
        run.start().unwrap();
        let got = run.value(place(&run, "x"));
        let same = (got - want).abs() < 1e-12 || got.is_nan() && want.is_nan();
        assert!(same, "{equation}: got {got}, want {want}");
    }
}

#[test]
fn what_is_on_a_conveyor_can_be_read() {
    at_start(
        "conveyor s = 1, 2, 6 - out | len 3\nk = 2",
        &[
            ("s", 9.0),
            ("SUM(s)", 9.0),
            ("MEAN(s)", 3.0),
            ("MIN(s)", 1.0),
            ("MAX(s)", 6.0),
            ("PROD(s)", 12.0),
            ("STDDEV(s)", (14.0f64 / 3.0).sqrt()),
            ("SIZE(s)", 3.0),
            ("s[1]", 1.0),
            ("s[k + 1] + s[k] * 10", 26.0),
            ("INIT(s[3])", 6.0),
            // There is none past the last, nor before the first.
            ("s[4]", NAN),
            ("s[k - 2]", NAN),
        ],
    );
    // Nothing is 0, and is not written as -0.
    let mut run = ready("run 0 to 2 by 1\nconveyor s = 0 - out | len 3\nn = s[1]");
    run.to_end().unwrap();
    let mut all = ["s", "out", "n"].into_iter().flat_map(|v| series(&run, v));
    assert!(all.all(|v| v.to_bits() == 0));
    // It is as long as what is on it needs, or what enters now.
    check_with(
        "run 0 to 4 by 1\nn = SIZE(s)",
        &[
            (
                "conveyor s = 0 - out | len IF TIME = 0 THEN 4 ELSE 2",
                "n",
                &[4.0, 4.0, 2.0],
            ),
            (
                "conveyor s = 0 + in - out | len IF TIME = 0 THEN 4 ELSE 2\nin = IF TIME = 0 THEN 1 ELSE 0",
                "n",
                &[4.0, 4.0, 3.0, 2.0],
            ),
        ],
    );
    // Each function is of the elements of an array where it is said to be of
    // those, and of one element's slats where that is named.
    at_start(
        "dim D = a b\nconveyor s[a] = 1, 2 - out | len 2\ns[b] = 5, 9",
        &[
            ("MAX(s[*])", 14.0),
            ("SUM(s)", 17.0),
            ("MAX(s[b])", 9.0),
            ("SIZE(s[a])", 2.0),
            ("s[b, 2]", 9.0),
        ],
    );
    let each = "run 0 to 1 by 1\ndim D = a b\nconveyor s[a] = 1, 2 - out | len 2\ns[b] = 5, 9\n";
    check_with(
        each,
        &[
            ("y[D] = MAX(s)", "y[b]", &[9.0]),
            ("y[D] = s[D, D]", "y[b]", &[9.0, 0.0]),
        ],
    );
    let all = "could be of its elements or of what is on each";
    let of = "dim D = a b\nconveyor s[D] = 4 - out | len 2\nx = ";
    for (equation, kind, says) in [
        ("MAX(s)", FindingKind::Dimensions, all),
        ("SIZE(s)", FindingKind::Dimensions, all),
        (
            "SUM(s[a, *])",
            FindingKind::Unsupported,
            "one slat can be read by its number",
        ),
        (
            "s[a, 1:2]",
            FindingKind::Unsupported,
            "one slat can be read by its number",
        ),
        (
            "s[INT(TIME), 1]",
            FindingKind::Unsupported,
            "which conveyor the slats are of",
        ),
        (
            "MAX(s[INT(TIME)])",
            FindingKind::Unsupported,
            "which conveyor the slats are of",
        ),
        (
            "s[a, 0]",
            FindingKind::Subscript,
            "counted from 1, at the exit",
        ),
        (
            "s[a, 0/0]",
            FindingKind::Subscript,
            "counted from 1, at the exit",
        ),
        (
            "s[a, 1, 1]",
            FindingKind::Dimensions,
            "1 dimension, but 3 subscripts",
        ),
    ] {
        refuse(&[(&format!("{of}{equation}"), kind, says)]);
    }
    // A slat of a conveyor that there is none of is told of like any other read.
    for equation in ["s[A - 1, 1]", "MAX(s[A - 1])", "SUM(s[A - 1])", "s[A - 1]"] {
        let model = format!("dim A = 3\nconveyor s[A] = 4 - out | len 2\nx[A] = {equation}");
        let checked = crate::check(&text::read(&model).0);
        let [told] = &checked.findings[..] else {
            panic!("{equation}: {:?}", checked.findings)
        };
        assert_eq!(
            (told.kind, told.element.as_deref()),
            (FindingKind::PastEnd, Some("1"))
        );
        let says = "the equation for '1' reads 's' before the first element of 'a'";
        assert!(
            told.message.starts_with(says),
            "{equation}: {}",
            told.message
        );
    }
}

/// How far a run comes that cannot go on, and what is said then.
#[track_caller]
fn stops(text: &str, limits: Limits, rows: usize, says: &str) -> Run {
    let (compiled, specs) = compile(text, limits).unwrap_or_else(|f| panic!("{text}\n{f:?}"));
    let mut run = Run::new(compiled, specs).unwrap();
    let why = run.to_end().unwrap_err();
    let kind = FindingKind::Stopped;
    assert_eq!((why.kind, &why.message[..]), (kind, says), "{text}");
    assert_eq!(why.variable.as_deref(), Some("s"), "{text}");
    assert_eq!(run.rows(), rows, "{text}");
    // It says so each time, and goes no further, until it is taken back to the
    // start.
    assert_eq!(run.to_end().unwrap_err(), why, "{text}");
    assert_eq!(run.start().is_ok(), rows > 0, "{text}");
    assert_eq!(run.rows(), rows, "{text}");
    run
}

#[test]
fn a_transit_time_that_is_none_stops_the_run() {
    let none = |rows, len: &str, says: &str| {
        let text = format!("run 5 to 9 by 0.5\nconveyor s = 5 + in - out | len {len}\nin = 1");
        stops(&text, Limits::default(), rows, says);
    };
    none(
        0,
        "0",
        "at time 5 the transit time is 0, and it has to be more than 0",
    );
    none(
        0,
        "0 - 2",
        "at time 5 the transit time is -2, and it has to be more than 0",
    );
    none(
        0,
        "0/0",
        "at time 5 the transit time is NaN, and it has to be more than 0",
    );
    none(
        4,
        "8 - TIME - 1.5",
        "at time 6.5 the transit time is 0, and it has to be more than 0",
    );
    none(
        0,
        "INF",
        "at time 5 the transit time is inf, which is inf time steps of 0.5, and the most there can be is 1000000",
    );
    none(
        3,
        "IF TIME < 6 THEN 2 ELSE 1e6",
        "at time 6 the transit time is 1000000, which is 2000000 time steps of 0.5, and the most there can be is 1000000",
    );
    // One that is not heeded stops nothing.
    let unheeded = "run 0 to 3 by 1\nconveyor s = 6 - out | len 3 - TIME * 5 | sample TIME = 0";
    let still = "run 0 to 3 by 1\nconveyor s = 6 - out | len 3 - TIME * 5 | arrest TIME > 0";
    check(&[
        (unheeded, "s", &[6.0, 4.0, 2.0, 0.0]),
        (still, "s", &[6.0, 4.0]),
    ]);
    // In an array it is told which it is.
    let one = "run 0 to 3 by 1\ndim D = a b\nconveyor s[D] = 6 - out | len 3 - D*TIME";
    let says = "at time 2 the transit time of 'b' is -1, and it has to be more than 0";
    let run = stops(one, Limits::default(), 3, says);
    assert_eq!(run.stopped().unwrap().element.as_deref(), Some("b"));
    // The first is told of, and not those that have none because of it.
    let two = "conveyor s = 5 - x | len 0\nconveyor a = 5 - y | len x\nconveyor z = 5 - w | len x";
    let says = "at time 0 the transit time is 0, and it has to be more than 0";
    stops(two, Limits::default(), 0, says);
    // As many steps as there may be are not too many.
    let short = Limits {
        slats: 5.0,
        ..Limits::default()
    };
    let says = "at time 1 the transit time is 6, which is 6 time steps of 1, and the most there can be is 5";
    let longer = "run 0 to 3 by 1\nconveyor s = 5 - x | len 5 + TIME";
    stops(longer, short, 2, says);
    // And how much there is room for is shared by all belts, and with the lines of
    // DELAY. A slat takes four numbers, two of what is there and two of what will be.
    let small = Limits {
        numbers: 2000,
        ..Limits::default()
    };
    let two = "run 0 to 9 by 1\nconveyor r = 1 - x | len 200\nconveyor s = 1 + in - y | len 100 + TIME*40\nin = 0";
    let says = "at time 6 the transit time is 340, which is 340 time steps of 1: with those the model's conveyors and fixed delays would hold more than there is room for, which is 2000 numbers";
    let mut run = stops(two, small, 7, says);
    run.reset();
    run.to_step(6.0).unwrap();
    assert_eq!(run.rows(), 6);
    let delay = "run 0 to 1800 by 1\nz = DELAY(TIME, 1000)\nconveyor s = 1 + in - y | len 100 + TIME*100\nin = 0";
    let says = "at time 2 the transit time is 300, which is 300 time steps of 1: with those the model's conveyors and fixed delays would hold more than there is room for, which is 2000 numbers";
    stops(delay, small, 3, says);
    let delay =
        "run 0 to 1800 by 1\nz = DELAY(TIME, 1400)\nconveyor s = 1 + in - y | len 200\nin = 0";
    let (compiled, specs) = compile(delay, small).unwrap();
    let why = Run::new(compiled, specs).unwrap().to_end().unwrap_err();
    assert_eq!(why.variable.as_deref(), Some("z"));
    assert!(
        why.message.contains("would hold 2200 numbers of the past"),
        "{}",
        why.message
    );
}

/// What stops a run besides: less than nothing, as it starts or later, and more to
/// move along than there is time for.
#[test]
fn what_no_conveyor_can_hold_stops_the_run() {
    let start = |x: &str| format!("conveyor s = {x} - out | len 2\nk = 0 - 6");
    let below = |x: &str| {
        format!(
            "at time 0 what is on it is {x}, and there cannot be less than nothing on a conveyor"
        )
    };
    stops(&start("k"), Limits::default(), 0, &below("-6"));
    stops(&start("3, k / 2"), Limits::default(), 0, &below("-3"));
    // What a module is given flows in as it is outside.
    let given = |p: &str| {
        format!(
            "run 0 to 3 by 0.5\np = {p}\nstock up = 100 - p\nmodule m = sub q<-p\nmodel sub\nq = 0\nconveyor s = 0 + q - out | len 1"
        )
    };
    check(&[(
        &given("4 - TIME"),
        "m\u{b7}s",
        &[0.0, 2.0, 3.75, 3.25, 2.75, 2.25, 1.75],
    )]);
    let says = "in 'm', at time 1.5 what flows into it from outside its model is -0.5, and nothing flows into a conveyor backwards";
    stops(&given("1 - TIME"), Limits::default(), 4, says);
    // As one that is not a number does, which makes none of what is there.
    let none = given("0/(TIME - 0.5)*TIME*0");
    check(&[(&none, "m\u{b7}s", &[0.0, 0.0, NAN, NAN, 0.0])]);
    // Ten slats of four numbers in each of ten steps.
    let few = Limits {
        moved: 400.0,
        ..Limits::default()
    };
    let grows = "run 0 to 9 by 1\nconveyor s = 1 - out | len 7 + TIME";
    let says = "at time 4 the transit time is 11, which is 11 time steps of 1: to move what is on the model's conveyors along in every step of a run this long would take too long";
    stops(grows, few, 5, says);
    // Lots that came to one slat by different rides count as slats do.
    let lots = "run 0 to 99 by 1\nin = 1\nlost = 0.1\nconveyor s = 0 + in@even - out - lost!0..0.5 | len 5 + TIME MOD 4";
    let few = Limits {
        moved: 100.0 * 8.0 * 20.0,
        ..Limits::default()
    };
    let (compiled, specs) = compile(lots, few).unwrap();
    assert!(Run::new(compiled, specs).unwrap().to_end().is_err());
}

/// Which use of its model a conveyor is in that stops a run.
#[test]
fn a_stop_says_which_use_of_a_model_it_is_in() {
    let of = |uses: &str| {
        format!(
            "run 0 to 5 by 1\na = 2\nb = 2 - TIME\n{uses}\nmodel sub\nt = 1\nconveyor s = 1 - out | len t\nmodel top\nu = 1\nmodule low = sub t<-u\nmodel f(t) = o\nt = 1\no = s\nconveyor s = 1 - out | len t"
        )
    };
    for (uses, whose) in [
        ("module m1 = sub t<-a\nmodule m2 = sub t<-b", "m2"),
        ("module m1 = top u<-b\nmodule m2 = top u<-a", "m1.low"),
        ("x = f(a)\ny = f(b)", "y"),
    ] {
        let says =
            format!("in '{whose}', at time 2 the transit time is 0, and it has to be more than 0");
        stops(&of(uses), Limits::default(), 3, &says);
    }
}

/// A run that stops anywhere and goes on, or is begun again, gives what one that
/// does not gives.
#[test]
fn a_run_of_a_conveyor_in_parts() {
    let text = "run 0 to 9 by 0.5\nin = 3 + SIN(TIME)\nt = 2\nconveyor s = 5 + in - out - a!whole - b! | len t + SIN(TIME)/2 | discrete | limit 4\na = 0.4\nb = 0.3\ny = s[1]";
    let (compiled, specs) = compile(text, Limits::default()).unwrap();
    let mut whole = Run::new(compiled, specs).unwrap();
    let mut parts = whole.clone();
    whole.to_end().unwrap();
    let all = |run: &Run| -> Vec<Vec<u64>> {
        let values = run.compiled().values();
        let bits = |at| run.series(at).map(f64::to_bits).collect();
        values.into_iter().map(|(_, at)| bits(at)).collect()
    };
    for limit in [0.0, 3.0, 3.0, 11.0] {
        parts.to_step(limit).unwrap();
    }
    let mut fork = parts.clone();
    parts.to_end().unwrap();
    fork.to_end().unwrap();
    assert!(all(&parts) == all(&whole) && all(&fork) == all(&whole));
    parts.reset();
    parts.to_end().unwrap();
    assert!(all(&parts) == all(&whole));
}

/// What an inflow asks for can be given another number, as any value that is
/// written as one can. A leak's number is its fraction and not what flows, so that
/// cannot; one that a variable of its own has can.
#[test]
fn what_a_conveyor_is_given_can_be_changed() {
    let mut run = ready(
        "run 0 to 4 by 1\nconveyor s = 0 + in - out - a! | len t | capacity 90\nin = 6\nt = 2\na = 0",
    );
    let (at_in, at_t) = (place(&run, "in"), place(&run, "t"));
    for driven in ["s", "out", "a"] {
        assert!(!run.set(place(&run, driven), 1.0), "{driven}");
    }
    run.to_step(1.0).unwrap();
    assert!(run.set(at_in, 2.0) && run.set(at_t, 1.0));
    run.to_end().unwrap();
    assert_eq!(series(&run, "in"), [6.0, 2.0, 2.0, 2.0, 2.0]);
    assert_eq!(series(&run, "out"), [0.0, 0.0, 8.0, 2.0, 2.0]);
    run.reset();
    run.clear();
    run.to_end().unwrap();
    assert_eq!(series(&run, "out"), [0.0, 0.0, 6.0, 6.0, 6.0]);
}

#[test]
fn what_is_wrong_with_a_conveyor_is_told() {
    use FindingKind::*;
    let s = |options: &str| format!("conveyor s = 0 + in - out{options}\nin = 1");
    for (text, kind, says) in [
        // More than there is time or room for, by numbers alone.
        (
            "conveyor s = 1, 2, 3, 4 - out | len 2".into(),
            Conveyor,
            "it starts with a list of 4 numbers, one for each unit of time, and its transit time is 2",
        ),
        (
            "dim D = a b\nconveyor s[a] = 1, 2, 3 - out | len 1.5\ns[b] = 4".into(),
            Conveyor,
            "a list of 3 numbers",
        ),
        (
            "conveyor s = 100 + in - out | len 4 | capacity 40\nin = 0".into(),
            Conveyor,
            "it starts with 100, and its capacity is 40",
        ),
        // What it holds back of a flow from outside would be lost there.
        (
            "p = 6\nmodule m = sub q<-p\nmodel sub\nq = 0\nconveyor s = 0 + q - out | len 2 | capacity 5".to_string(),
            Conveyor,
            "'q' is an input of its model, and the conveyor may hold back some of what flows there, which would be lost outside",
        ),
        (
            "x = f(6)\nmodel f(q) = o\nq = 0\no = s\nconveyor s = 0 + q - out | len 2 | discrete".into(),
            Conveyor,
            "'q' is an input of its model, and the conveyor may hold back",
        ),
        (
            "p = 6\nmodule m = sub out<-p\nmodel sub\nin = 1\nout = 0\nconveyor s = 0 + in - out | len 2".into(),
            Conveyor,
            "'out' is an input of its model, and how much leaves a conveyor is its own to say",
        ),
        (
            "conveyor s = 0 + in - out! | len 2\nin = 1\nout = 0.5".to_string(),
            Conveyor,
            "a conveyor needs an outflow that is no leak",
        ),
        (
            "conveyor s = 0 - x - y | len 2".into(),
            Conveyor,
            "has one outflow that is no leak, and 'x' and 'y' are two",
        ),
        (
            s(" | capacity 5"),
            NoEquation,
            "the conveyor has no transit time",
        ),
        (
            s(" | len q"),
            UnknownVariable,
            "in its transit time, there is no variable named 'q'",
        ),
        (
            s(" | len 2 | capacity 3 +"),
            Unfinished,
            "in its capacity, the equation ends",
        ),
        (
            s(" | len 2 | limit )"),
            Syntax,
            "in its inflow limit, a value belongs here",
        ),
        (
            s(" | len 2 | capacity in + 1"),
            Circle,
            "depends on itself at one time",
        ),
        (
            "conveyor a = 0 - x | len 1\nconveyor b = 0 + x - y | len 1 | arrest TIME = 1".into(),
            Conveyor,
            "a conveyor that another one feeds cannot be arrested, and 'x' comes from one",
        ),
        (
            "conveyor a = 0 - x | len 1\nconveyor b = 0 - x | len 1".into(),
            Conveyor,
            "it leaves two conveyors, 'a' and 'b'",
        ),
        (
            "conveyor a = 0 + x - y | len 1\nconveyor b = 0 + x - z | len 1\nx = 1".into(),
            Conveyor,
            "it enters two conveyors, 'a' and 'b'",
        ),
        (
            "conveyor s = 0 + in@k - out | len 2\nin = 1\nk = 3".into(),
            Table,
            "spread along the conveyor by 'k', which is no variable with a lookup table",
        ),
        (
            "conveyor s = 0 + in@source - out | len 2\nin = 1".into(),
            Conveyor,
            "it is no leak of a conveyor",
        ),
        (
            "conveyor s = 0 + nope - out | len 2".into(),
            UnknownVariable,
            "no variable named 'nope'",
        ),
        (
            "conveyor s = 0 + t - out | len 2\nstock t = 0".into(),
            Conveyor,
            "'t' is no flow",
        ),
        (
            "conveyor s = 0 + in - out | len 2\nin = nope".into(),
            UnknownVariable,
            "no variable named 'nope'",
        ),
        (
            "conveyor s = 1 - out - a! | len 2".into(),
            NoEquation,
            "the leak has no leak fraction yet",
        ),
        (
            "conveyor s = 1 - out - a!0.5..x | len 2\na = 1".into(),
            Conveyor,
            "where the leak ends on the conveyor is a number from 0 to 1, and this is 'x'",
        ),
        (
            "conveyor s = 1 - out - a!0.5..0.2 | len 2\na = 1".into(),
            Conveyor,
            "the leak starts at 0.5 of the conveyor, after it ends at 0.2",
        ),
        (
            "dim D = a b\nconveyor s[D] = 1 + in - out | len 2 | capacity 5\nin = 1".into(),
            Dimensions,
            "'in' is not over the same dimensions as it is, and how much of it each may hold back is not clear",
        ),
        (
            "dim D = a b\nconveyor s[D] = 1 - out | len 2\nout = 0".into(),
            Dimensions,
            "'out' is not over the same dimensions as it is, and is where its contents leave",
        ),
        (
            "conveyor s = 1, nope - out | len 2".into(),
            UnknownVariable,
            "no variable named 'nope'",
        ),
        ("x = 1, 2".into(), Syntax, "more here than one expression"),
    ] {
        refuse(&[(&text, kind, says)]);
    }
    let (compiled, specs) = compile(
        "run 0 to 2 by 1 rk4\nconveyor s = 1 - out | len 2",
        Limits::default(),
    )
    .unwrap();
    let why = Run::new(compiled, specs).unwrap_err();
    assert_eq!((why.kind, why.variable.as_deref()), (Clock, Some("s")));
    assert!(why.message.contains("Euler's method"), "{}", why.message);
}

/// What is wrong with one thing takes nothing away from what is said of another.
#[test]
fn all_that_is_wrong_is_told() {
    let found = compile(
        "conveyor s = nope1 + x + y - out - a! - b!(nope2) | len nope3 | capacity nope4\nx = nope5\ny = 1\na = nope6",
        Limits::default(),
    )
    .unwrap_err();
    let mut said: Vec<(&str, bool)> = Vec::new();
    for f in &found {
        said.push((f.variable.as_deref().unwrap(), f.place.is_some()));
    }
    said.sort_unstable();
    // An option has no place that a host could show.
    assert_eq!(
        said,
        [
            ("a", true),
            ("b", false),
            ("s", false),
            ("s", false),
            ("s", true),
            ("x", true)
        ],
        "{found:?}"
    );
}

#[test]
fn leaks_that_take_more_than_all_are_told_of() {
    let warned = |text: &str| -> Vec<String> {
        let checked = crate::check(&text::read(text).0);
        assert!(checked.compiled.is_ok(), "{checked:?}");
        let found = checked.findings.into_iter();
        let found = found.filter(|f| f.kind != FindingKind::LeakFraction);
        found
            .map(|f| {
                assert_eq!(f.kind, FindingKind::TooManyLeaks);
                f.message
            })
            .collect()
    };
    let says = "its leaks, of 0.7 and 0.4, are to take more than all of what enters it: the later ones get less than their fraction, and there may be nothing left to flow out";
    for (text, is_told) in [
        ("conveyor s = 1 - out - a! - b!(0.4) | len 2\na = 0.7", true),
        // By way of a variable that is a number.
        (
            "conveyor s = 1 - out - a! - b!(0.4) | len 2\na = k\nk = 0.7",
            true,
        ),
        (
            "conveyor s = 1 - out - a!0..0.5 - b!0.5..1 | len 2 | ignore\na = 0.7\nb = 0.4",
            true,
        ),
        // The second takes of what the first has left.
        (
            "conveyor s = 1 - out - a!0..0.5 - b!0.5..1 | len 2\na = 0.7\nb = 0.4",
            false,
        ),
        (
            "conveyor s = 1 - out - a! - b!(0.3) | len 2\na = 0.7",
            false,
        ),
        (
            "conveyor s = 1 - out - a! - b!(0.4) | len 2 | exponential\na = 0.7",
            false,
        ),
        // What a fraction comes to as the model runs is not known.
        (
            "conveyor s = 1 - out - a! - b!(0.4) | len 2\na = 0.7 + TIME",
            false,
        ),
        // One that is no fraction counts for as much as it takes.
        ("conveyor s = 1 - out - a! - b!(-1) | len 2\na = 7", false),
    ] {
        assert_eq!(warned(text), vec![says; usize::from(is_told)], "{text}");
    }
}

/// "Numbers outside this range will be forced to the nearest endpoint", which is told
/// of where they are numbers.
#[test]
fn a_leak_fraction_that_counts_as_another_is_told_of() {
    let told = |text: &str| -> Vec<(String, String)> {
        let checked = crate::check(&text::read(text).0);
        assert!(checked.compiled.is_ok(), "{checked:?}");
        let found = checked.findings.into_iter();
        let found = found.filter(|f| f.kind == FindingKind::LeakFraction);
        found.map(|f| (f.variable.unwrap(), f.message)).collect()
    };
    let says = |fraction: &str, counts: &str, more: &str| {
        let message = format!(
            "its leak fraction is {fraction}, which counts as {counts}: Stella has every one between 0 and 1{more}"
        );
        vec![("a".to_string(), message)]
    };
    let rate = ". It is for a unit of time here, and in a shorter one it is less";
    let s = |a: &str, more: &str| format!("conveyor s = 1 - out - a!{a} | len 2{more}");
    let own = |a: &str, more: &str| s("", more) + "\na = " + a;
    assert_eq!(told(&own("2", " | exponential")), says("2", "1", rate));
    assert_eq!(told(&own("k\nk = 2", "")), says("2", "1", ""));
    assert_eq!(told(&s("(1.5)", "")), says("1.5", "1", ""));
    assert_eq!(told(&own("-0.1", " | exponential")), says("-0.1", "0", ""));
    let arrayed = "dim D = x y\nconveyor s[D] = 1 - out - a! | len 2\na[x] = 0.5\na[y] = 3";
    assert_eq!(told(arrayed), says("3", "1", ""));
    for fine in ["0", "1", "0.5", "2 + TIME", "0/0"] {
        assert_eq!(told(&own(fine, "")), [], "{fine}");
    }
}
