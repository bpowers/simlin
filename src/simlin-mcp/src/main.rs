// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

// pattern: Imperative Shell
//
//! MCP server binary for Simlin.
//!
//! Gives the library's [`SimlinMcpServer`] the texts that are embedded at build
//! time and runs it on rmcp's stdio transport.
//!
//! # Usage
//!
//! ```sh
//! simlin-mcp              # start the MCP server on stdin/stdout
//! simlin-mcp --version    # print version
//! ```

// mimalloc on native builds: it opens a large Vensim file and finds loops in a
// fifth less time than the system's allocator (docs/dev/benchmarks.md).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use rmcp::{ServiceExt, transport::stdio};
use simlin_mcp::server::{ResourceContent, SimlinMcpServer};

/// Instructions content embedded at build time.  `build.rs` substitutes
/// `{PYSIMLIN_VERSION}` from `pysimlin.version` into the source
/// `src/instructions.md` and writes the processed file to `OUT_DIR`.
const INSTRUCTIONS: &str = include_str!(concat!(env!("OUT_DIR"), "/instructions.md"));

/// Skill resources exposed via MCP `resources/list` and `resources/read`.
///
/// Three of the four skills are included verbatim from source.  Only
/// `pysimlin-basics.md` goes through `build.rs`'s `{PYSIMLIN_VERSION}`
/// substitution and lives in `OUT_DIR`.  Bundling the bytes at compile
/// time avoids any runtime file I/O.
fn build_resources() -> Vec<ResourceContent> {
    vec![
        ResourceContent {
            uri: "simlin://skills/pysimlin-basics".into(),
            name: "pysimlin-basics".into(),
            description:
                "Loading models, running simulations, DataFrame access, matplotlib basics, error handling"
                    .into(),
            mime_type: "text/markdown".into(),
            body: include_str!(concat!(env!("OUT_DIR"), "/pysimlin-basics.md")).to_string(),
        },
        ResourceContent {
            uri: "simlin://skills/scenario-analysis".into(),
            name: "scenario-analysis".into(),
            description: "Parameter sweeps with overrides, intervention analysis, comparing scenarios"
                .into(),
            mime_type: "text/markdown".into(),
            body: include_str!("skills/scenario-analysis.md").to_string(),
        },
        ResourceContent {
            uri: "simlin://skills/loop-dominance".into(),
            name: "loop-dominance".into(),
            description:
                "Plotting behavior_time_series, annotating dominant_periods on charts, interpreting importance values"
                    .into(),
            mime_type: "text/markdown".into(),
            body: include_str!("skills/loop-dominance.md").to_string(),
        },
        ResourceContent {
            uri: "simlin://skills/vensim-equation-syntax".into(),
            name: "vensim-equation-syntax".into(),
            description:
                "Vensim-specific names, logical operators, IF THEN ELSE function form, complete MDL-to-XMILE mapping table"
                    .into(),
            mime_type: "text/markdown".into(),
            body: include_str!("skills/vensim-equation-syntax.md").to_string(),
        },
    ]
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("simlin-mcp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let server = SimlinMcpServer::new(
        INSTRUCTIONS.to_string(),
        build_resources(),
        env!("CARGO_PKG_VERSION").to_string(),
    );

    // `serve(stdio())` performs the MCP `initialize` handshake on the
    // current task, then hands ongoing message dispatch to a background
    // task held by `RunningService`.  `waiting()` blocks the main task
    // until that background task finishes (typically when the MCP host
    // closes stdin), at which point we exit cleanly.
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::{Value, json};
    use simlin_base::ast::Expr0;
    use simlin_base::datamodel::Equation;

    const INSTRUCTIONS: &str = include_str!(concat!(env!("OUT_DIR"), "/instructions.md"));

    /// The instructions say when to use each tool that there is, and name none that
    /// there is not.
    #[test]
    fn the_instructions_are_of_the_tools_there_are() {
        let tools: Vec<&str> = simlin_mcp::tools::TOOLS.iter().map(|t| &*t.name).collect();
        for tool in &tools {
            assert!(INSTRUCTIONS.contains(&format!("`{tool}`")), "{tool}");
        }
        let named = INSTRUCTIONS.split('`').skip(1).step_by(2);
        let is_a_tools = |word: &&str| {
            let verbs = [
                "read_", "find_", "run_", "list_", "analyze_", "edit_", "create_", "verify_",
            ];
            verbs.iter().any(|verb| word.starts_with(verb))
        };
        for word in named.filter(is_a_tools) {
            assert!(tools.contains(&word), "there is no tool {word}");
        }
    }

    /// What the tag guard does with what `git tag --list` printed.
    #[derive(Debug, PartialEq)]
    enum TagCheck<'a> {
        /// Compare `pysimlin.version` with this version, the newest tag's.
        Compare(&'a str),
        /// No tags in a clone that is not CI's: nothing to compare against.
        Skip,
        /// No tags where there must be some, or a tag of an unexpected form.
        Fail(String),
    }

    /// Decide the tag guard from the tag listing (newest first, one per
    /// line; `None` when git itself failed) and whether this is a CI run.
    ///
    /// A clone without the tags (a developer's fresh shallow clone) skips. CI
    /// does not get to: its Build job fetches the tags by name
    /// (`.github/workflows/ci.yaml`), and a guard that skipped there whenever
    /// that fetch brought nothing would pass on every run while checking
    /// nothing.
    fn tag_check(tags: Option<&str>, in_ci: bool) -> TagCheck<'_> {
        let newest = tags.and_then(|tags| tags.lines().map(str::trim).find(|l| !l.is_empty()));
        match newest {
            Some(tag) => match tag.strip_prefix("pysimlin-v") {
                Some(version) => TagCheck::Compare(version),
                None => TagCheck::Fail(format!("unexpected tag format: {tag}")),
            },
            None if in_ci => TagCheck::Fail(
                "no pysimlin-v* tags are visible in a CI checkout: the job that runs this \
                 test must fetch them (`git fetch origin \
                 'refs/tags/pysimlin-v*:refs/tags/pysimlin-v*'`)"
                    .to_string(),
            ),
            None => TagCheck::Skip,
        }
    }

    #[test]
    fn the_tag_guard_skips_only_outside_ci() {
        let newest_first = "pysimlin-v0.8.5\npysimlin-v0.8.4\n";
        for in_ci in [false, true] {
            assert_eq!(
                tag_check(Some(newest_first), in_ci),
                TagCheck::Compare("0.8.5")
            );
            assert!(matches!(
                tag_check(Some("v0.8.5\n"), in_ci),
                TagCheck::Fail(_)
            ));
        }
        // No tags, whether git listed none or could not run.
        for tags in [Some(""), Some("\n"), None] {
            assert_eq!(tag_check(tags, false), TagCheck::Skip);
            assert!(matches!(tag_check(tags, true), TagCheck::Fail(_)));
        }
    }

    // version-mgmt.AC1.7: pysimlin.version matches latest pysimlin git tag.
    //
    // pysimlin's version has no in-tree source of truth to compare against --
    // setuptools-scm derives it from the `pysimlin-v*` tag itself (see
    // `tag_regex` in src/pysimlin/pyproject.toml) -- so the tag is the only
    // thing this can be checked against, and the check needs the tags to be
    // present locally. `tag_check` says what happens when they are not.
    #[test]
    fn pysimlin_version_matches_latest_tag() {
        let output = std::process::Command::new("git")
            .args(["tag", "--list", "pysimlin-v*", "--sort=-v:refname"])
            .output()
            .expect("git tag command failed");
        let tags = output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned());
        // The runners whose workflow fetches the tags; GitHub Actions sets
        // this for every step.
        let in_ci = std::env::var_os("GITHUB_ACTIONS").is_some();
        match tag_check(tags.as_deref(), in_ci) {
            TagCheck::Compare(version) => assert_eq!(
                env!("PYSIMLIN_VERSION"),
                version,
                "pysimlin.version is stale (contains {}, latest tag is {version})",
                env!("PYSIMLIN_VERSION"),
            ),
            TagCheck::Skip => eprintln!(
                "SKIPPING pysimlin_version_matches_latest_tag: no pysimlin-v* tags are \
                 visible in this clone; run `git fetch --tags` to exercise this guard."
            ),
            TagCheck::Fail(reason) => panic!("{reason}"),
        }
    }

    // version-mgmt.AC1.8: compiled content contains the substituted version
    #[test]
    fn instructions_contain_pysimlin_version() {
        let version = env!("PYSIMLIN_VERSION");
        assert!(
            INSTRUCTIONS.contains(version),
            "instructions.md must contain pysimlin version {version} (placeholder may be missing)"
        );
        let pysimlin_basics = include_str!(concat!(env!("OUT_DIR"), "/pysimlin-basics.md"));
        assert!(
            pysimlin_basics.contains(version),
            "pysimlin-basics.md must contain pysimlin version {version} (placeholder may be missing)"
        );
    }

    /// What `model`, a model in a file named `name`, has wrong with it as an agent is
    /// told, once it is known to run where that is nothing.
    fn problems(name: &str, model: &str) -> Value {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, model).unwrap();
        let models = simlin_mcp::models::Models::default();
        let call = |tool: &str| {
            let arguments = json!({"projectPath": path}).as_object().unwrap().clone();
            models.call(tool, arguments, &|| false).unwrap()
        };
        let read = call("read_model").value;
        let is_right = read["counts"]["errors"] == 0;
        assert_eq!(!call("analyze_loops").is_error, is_right);
        read.get("diagnostics").cloned().unwrap_or_default()
    }

    /// The texts in backticks in the cells of the tables of a text, by their rows.
    fn rows_of_code(text: &str) -> impl Iterator<Item = Vec<&str>> {
        let rows = text.lines().filter(|line| line.starts_with("| `"));
        rows.map(|row| row.split('`').skip(1).step_by(2).collect())
    }

    /// The names in equations that stand for a number.
    fn parameters<'a>(equations: &[&'a str], arrays: &[&str]) -> BTreeSet<&'a str> {
        let words = equations
            .iter()
            .flat_map(|text| text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_'));
        let is_name = |word: &&str| word.starts_with(|c: char| c.is_ascii_lowercase());
        let names = words.filter(is_name);
        names.filter(|name| !arrays.contains(name)).collect()
    }

    /// Every equation of the table of functions simulates, each with its parameters for
    /// variables: an agent writes what the table says.
    #[test]
    fn the_functions_the_instructions_tell_of_simulate() {
        let table = INSTRUCTIONS.split("## Equation syntax").nth(1).unwrap();
        let functions = table
            .lines()
            .filter(|line| line.starts_with("| `"))
            .map(|row| row.split('|').nth(1).unwrap());
        let examples: Vec<&str> = functions
            .flat_map(|cell| cell.split('`').skip(1).step_by(2))
            .collect();
        assert!(examples.len() > 25, "{examples:?}");

        let constants = parameters(&examples, &["array", "dimension"]);
        let constants = constants
            .iter()
            .map(|name| json!({"name": name, "equation": "2"}));
        let array = json!({"name": "array", "arrayedEquation":
            {"dimensions": ["dimension"], "equation": "2"}});
        let equations = examples.iter().enumerate().map(|(i, example)| {
            let equation = example.replace("(array)", "(array[*])");
            json!({"name": format!("example_{i}"), "equation": equation})
        });
        let project = json!({
            "name": "examples",
            "simSpecs": {"startTime": 0, "endTime": 5, "dt": "1", "method": "euler"},
            "dimensions": [{"name": "dimension", "elements": ["one", "two"]}],
            "models": [{
                "name": "main",
                "auxiliaries": constants.chain([array]).chain(equations).collect::<Vec<_>>(),
            }],
        });
        let problems = problems("examples.sd.json", &project.to_string());
        assert_eq!(problems, Value::Null);
    }

    /// Each Vensim equation of the guide's tables opens as the one beside it and
    /// simulates, and each of those that have none beside them is an error.
    #[test]
    fn the_vensim_guide_says_what_becomes_of_each_function() {
        let guide = include_str!("skills/vensim-equation-syntax.md");
        let rows: Vec<Vec<&str>> = rows_of_code(guide).collect();
        let (read, unread): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.len() > 1);
        assert!(read.len() > 35 && unread.len() > 3, "{read:?} {unread:?}");

        let vensim = |equations: &[&str]| {
            let names = parameters(equations, &["arr", "one", "table"]);
            let constants = names.iter().map(|name| format!("{name} = 2 ~~|\n"));
            let examples = equations.iter().enumerate().map(|(i, equation)| {
                let over = if equation.contains("arr[") && !equation.contains("Dim!") {
                    "[Dim]"
                } else {
                    ""
                };
                format!("example {i}{over} = {equation} ~~|\n")
            });
            let of_all = "Dim: one, two ~~|\narr[Dim] = 1, 2 ~~|\ntable((0, 0), (5, 1)) ~~|\n\
                 INITIAL TIME = 0 ~~|\nFINAL TIME = 5 ~~|\nTIME STEP = 1 ~~|\n\
                 SAVEPER = 1 ~~|\n";
            constants.chain(examples).collect::<String>() + of_all
        };
        let texts: Vec<&str> = read.iter().map(|row| row[0]).collect();
        let model = vensim(&texts);
        assert_eq!(problems("examples.mdl", &model), Value::Null);
        let project = simlin_formats::open_vensim(&model).unwrap();
        let canonical = |text: &str| {
            let equation = Expr0::new(text).unwrap();
            equation.map(|equation| equation.canonical(&|_| false))
        };
        for (i, row) in read.iter().enumerate() {
            let example = project.models[0].get_variable(&format!("example_{i}"));
            let (Equation::Scalar(is) | Equation::ApplyToAll(_, is)) =
                example.unwrap().get_equation().unwrap()
            else {
                panic!("{row:?} is of each element");
            };
            assert_eq!(canonical(is), canonical(row[1]), "{row:?} is {is}");
        }
        for row in unread {
            let problems = problems("example.mdl", &vensim(&row));
            assert_eq!(
                problems[0]["code"], "unknown_builtin",
                "{row:?}: {problems}"
            );
        }
    }
}
