// SPDX-FileCopyrightText: © 2026 Jonathan D.A. Jewell (hyperpolymath) <j.d.a.jewell@open.ac.uk>
// SPDX-License-Identifier: MPL-2.0
//
// End-to-end tests for the vertical slice: .hil source -> plan -> Trope IR ->
// tropecheck -> verdict.
//
// These tests REQUIRE a real checker. Per the repository's fail-closed and
// no-silent-skip constraints (.machine_readable AGENTIC), a missing checker is
// a loud failure with instructions, never an `#[ignore]` that reports green
// while proving nothing.
//
//   cargo build --release --manifest-path <trope-checker>/src/rust/Cargo.toml
//   HERMENEIA_TROPECHECK=<...>/tropecheck-rs cargo test

use std::path::PathBuf;
use std::process::Command;

fn checker() -> PathBuf {
    match std::env::var_os("HERMENEIA_TROPECHECK") {
        Some(p) => {
            let p = PathBuf::from(p);
            assert!(
                p.is_file(),
                "HERMENEIA_TROPECHECK points at {}, which is not a file",
                p.display()
            );
            p
        }
        None => panic!(
            "HERMENEIA_TROPECHECK is not set, so the end-to-end slice cannot be verified.\n\
             Build a checker and point at it:\n  \
             cargo build --release --manifest-path <trope-checker>/src/rust/Cargo.toml\n  \
             export HERMENEIA_TROPECHECK=<trope-checker>/src/rust/target/release/tropecheck-rs\n\
             This test fails rather than skipping: a green run must mean the slice was checked."
        ),
    }
}

fn hermeneia() -> PathBuf {
    // Cargo builds the `hermeneia` binary for this integration test and tells
    // us where it put it. The earlier form walked up from the test executable,
    // assuming target/<profile>/deps/. Newer cargo puts test executables under
    // target/<profile>/build/<pkg>/<hash>/out/, so that guess pointed at a file
    // that does not exist and every test here failed to spawn.
    PathBuf::from(env!("CARGO_BIN_EXE_hermeneia"))
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str]) -> Run {
    let out = Command::new(hermeneia())
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("running {}: {}", hermeneia().display(), e));
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn query(use_model: &str) -> Run {
    let tc = checker();
    let src = format!(
        "invoke \"authentic language\" under use_model \"{}\" show verdict",
        use_model
    );
    run(&["query", "--checker", tc.to_str().unwrap(), "-e", &src])
}

#[test]
fn readme_example_is_p_insufficient_with_the_expected_witness() {
    let r = query("critical-paraphrase");
    assert_eq!(
        r.code, 1,
        "expected p-insufficient exit 1\n{}{}",
        r.stdout, r.stderr
    );
    assert!(
        r.stdout.contains("verdict:   p-insufficient"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("e_paraphrase"), "{}", r.stdout);
    assert!(r.stdout.contains("fate.quality"), "{}", r.stdout);
}

/// The whole point of the language: the SAME particular, along the SAME path,
/// with the SAME declared grade, is licensed under one use and not another.
#[test]
fn the_same_particular_is_licensed_under_a_permissive_use() {
    let strict = query("critical-paraphrase");
    let loose = query("loose-gloss");
    assert_eq!(strict.code, 1, "strict use must be insufficient");
    assert_eq!(
        loose.code, 0,
        "permissive use must be sufficient\n{}{}",
        loose.stdout, loose.stderr
    );
    assert!(
        loose.stdout.contains("verdict:   p-sufficient"),
        "{}",
        loose.stdout
    );
}

/// The checker returning a VERDICT rather than exit 2 (validation-fault) is the
/// schema validation: `Checker.Decode` is the reference validator for Trope IR.
#[test]
fn emitted_ir_is_accepted_by_the_reference_validator() {
    for um in ["critical-paraphrase", "loose-gloss"] {
        let r = query(um);
        assert_ne!(
            r.code, 2,
            "{}: IR was rejected as malformed\n{}",
            um, r.stderr
        );
        assert_ne!(r.code, 3, "{}: io/checker error\n{}", um, r.stderr);
    }
}

#[test]
fn emit_ir_produces_the_required_top_level_keys() {
    let r = run(&[
        "query",
        "--emit-ir",
        "-e",
        "invoke \"authentic language\" under use_model \"critical-paraphrase\" show verdict",
    ]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    for k in [
        "\"version\"",
        "\"profile\"",
        "\"nodes\"",
        "\"edges\"",
        "\"use_model\"",
    ] {
        assert!(
            r.stdout.contains(k),
            "emitted IR missing {}:\n{}",
            k,
            r.stdout
        );
    }
    assert!(r.stdout.contains("\"0.2\""));
    assert!(r.stdout.contains("\"prevent\""));
}

#[test]
fn show_loss_is_refused_rather_than_fabricated() {
    let tc = checker();
    let r = run(&[
        "query",
        "--checker",
        tc.to_str().unwrap(),
        "-e",
        "invoke \"authentic language\" under use_model \"critical-paraphrase\" show loss",
    ]);
    assert_eq!(r.code, 2, "expected a hermeneia-side refusal");
    assert!(r.stderr.contains("cannot show `loss`"), "{}", r.stderr);
}

#[test]
fn unimplemented_vokes_are_distinguished_from_syntax_errors() {
    let r = run(&["query", "-e", "evoke around \"authentic language\""]);
    assert_eq!(r.code, 2);
    assert!(r.stderr.contains("not implemented"), "{}", r.stderr);

    let s = run(&["query", "-e", "select * from tropes"]);
    assert_eq!(s.code, 2);
    assert!(s.stderr.contains("not a voking operation"), "{}", s.stderr);
}

#[test]
fn missing_checker_exits_three_with_instructions() {
    let r = Command::new(hermeneia())
        .args([
            "query",
            "-e",
            "invoke \"authentic language\" under use_model \"loose-gloss\" show verdict",
        ])
        .env_remove("HERMENEIA_TROPECHECK")
        .env("PATH", "/nonexistent")
        .output()
        .expect("spawn");
    assert_eq!(r.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&r.stderr).contains("no tropecheck executable found"));
}

// ───────────── soundness: defects that erred towards accepting ─────────────

const FULL: &str = r#""bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}"#;

fn trope(id: &str, quality: &str) -> String {
    format!(
        r#"{{"kind":"trope","id":"{}","quality":"{}","bearer":"b","context":"c","record":"r"}}"#,
        id, quality
    )
}

fn edge(id: &str, from: &str, to: &str, quality: &str, merge: &str) -> String {
    format!(
        r#"{{"kind":"edge","id":"{}","effect":"attenuate","from":"{}","to":"{}","grade":{{"fate":{{"quality":{},{}}},"bond":{{"k":"Intact"}},"merge":{}}}}}"#,
        id, from, to, quality, FULL, merge
    )
}

/// Write a store to a file of its own and query it against the real checker.
fn query_store(name: &str, lines: &[String], subject: &str, use_model: &str) -> Run {
    let tc = checker();
    let path = std::env::temp_dir().join(format!(
        "hermeneia-slice-{}-{}.jsonl",
        std::process::id(),
        name
    ));
    std::fs::write(&path, lines.join("\n")).expect("write store");
    let src = format!(
        "invoke \"{}\" under use_model \"{}\" show verdict",
        subject, use_model
    );
    let r = run(&[
        "query",
        "--checker",
        tc.to_str().unwrap(),
        "--store",
        path.to_str().unwrap(),
        "-e",
        &src,
    ]);
    let _ = std::fs::remove_file(&path);
    r
}

/// Defect 1, against the reference semantics. The subject is itself derived
/// with a quality loss of 5; one further step loses 1. Total 6 against a floor
/// of 3 is p-insufficient. Judged as a root, the subject would show a loss of
/// 1 and be licensed.
#[test]
fn a_derived_subject_is_judged_with_its_whole_history() {
    let lines = [
        trope("t_origin", "origin"),
        trope("t_mid", "mid"),
        trope("t_end", "end"),
        edge(
            "e_lossy_ancestor",
            "t_origin",
            "t_mid",
            r#"{"k":"Attenuated","delta":5}"#,
            r#"{"k":"Single"}"#,
        ),
        edge(
            "e_forward",
            "t_mid",
            "t_end",
            r#"{"k":"Attenuated","delta":1}"#,
            r#"{"k":"Single"}"#,
        ),
        r#"{"kind":"use_model","name":"strict","floor":{"fate":{"quality":{"k":"Attenuated","delta":3}}}}"#.to_string(),
    ];
    let r = query_store("history", &lines, "mid", "strict");
    assert_eq!(
        r.code, 1,
        "expected p-insufficient: the subject's own derivation lost 5\n{}{}",
        r.stdout, r.stderr
    );
    assert!(r.stdout.contains("e_lossy_ancestor"), "{}", r.stdout);
}

/// Defect 2, end to end. A declared loss of 2^32 is the largest loss in the
/// store. Wrapped to 0 it would be licensed under any finite floor.
#[test]
fn a_delta_past_u32_is_refused_not_licensed() {
    let lines = [
        trope("t_a", "a"),
        trope("t_b", "b"),
        edge(
            "e",
            "t_a",
            "t_b",
            r#"{"k":"Attenuated","delta":4294967296}"#,
            r#"{"k":"Single"}"#,
        ),
        r#"{"kind":"use_model","name":"strict","floor":{"fate":{"quality":{"k":"Attenuated","delta":3}}}}"#.to_string(),
    ];
    let r = query_store("delta", &lines, "a", "strict");
    assert_eq!(
        r.code, 2,
        "expected a hermeneia-side refusal\n{}{}",
        r.stdout, r.stderr
    );
    assert!(r.stderr.contains("delta"), "{}", r.stderr);
}

/// A two-source fuse edge with a labelled merge and full presence elsewhere.
fn fuse_edge(id: &str, a: &str, b: &str, to: &str) -> String {
    format!(
        r#"{{"kind":"edge","id":"{}","effect":"fuse","from":["{}","{}"],"to":"{}","grade":{{"fate":{{"quality":{{"k":"Present"}},{}}},"bond":{{"k":"Intact"}},"merge":{{"k":"Fused","tau":"t"}}}}}}"#,
        id, a, b, to, FULL
    )
}

/// Defect 3, against the reference semantics, on a real fuse. Two particulars
/// are blended into one under a label; the use demands an unmerged particular.
/// Lose the demand and the verdict flips to p-sufficient, as the twin use shows.
#[test]
fn a_merge_demand_is_enforced_on_a_fuse() {
    let lines = [
        trope("t_a", "a"),
        trope("t_b", "b"),
        trope("t_c", "c"),
        fuse_edge("e_fuse", "t_a", "t_b", "t_c"),
        r#"{"kind":"use_model","name":"unmerged","floor":{"fate":{"quality":{"k":"Attenuated","delta":3}},"merge":{"k":"Single"}}}"#.to_string(),
        r#"{"kind":"use_model","name":"blend-ok","floor":{"fate":{"quality":{"k":"Attenuated","delta":3}}}}"#.to_string(),
    ];
    let strict = query_store("fuse-strict", &lines, "a", "unmerged");
    assert_eq!(
        strict.code, 1,
        "expected p-insufficient on the merge coordinate\n{}{}",
        strict.stdout, strict.stderr
    );
    assert!(strict.stdout.contains("merge"), "{}", strict.stdout);
    assert!(strict.stdout.contains("e_fuse"), "{}", strict.stdout);

    let loose = query_store("fuse-loose", &lines, "a", "blend-ok");
    assert_eq!(
        loose.code, 0,
        "without the merge demand the same fuse must be sufficient\n{}{}",
        loose.stdout, loose.stderr
    );
}

/// Only a fuse blends, so a `Fused` merge on a single-source edge cannot be
/// true. It must be refused here, by name, not sent to the checker.
#[test]
fn a_fused_merge_on_a_single_source_edge_is_refused() {
    let lines = [
        trope("t_a", "a"),
        trope("t_b", "b"),
        edge(
            "e_merge",
            "t_a",
            "t_b",
            r#"{"k":"Present"}"#,
            r#"{"k":"Fused","tau":"t"}"#,
        ),
        r#"{"kind":"use_model","name":"unmerged","floor":{"fate":{"quality":{"k":"Attenuated","delta":3}},"merge":{"k":"Single"}}}"#.to_string(),
    ];
    let r = query_store("merge", &lines, "a", "unmerged");
    assert_eq!(
        r.code, 2,
        "expected a hermeneia-side refusal\n{}{}",
        r.stdout, r.stderr
    );
    assert!(r.stderr.contains("Fused"), "{}", r.stderr);
    assert!(!r.stderr.contains("checker fault"), "{}", r.stderr);
}

/// Defect 4, end to end. The grade does not state its quality fate. Read as
/// `Present` it is licensed under any floor; it must be refused instead.
#[test]
fn an_unstated_grade_coordinate_is_refused_not_licensed() {
    let lines = [
        trope("t_a", "a"),
        trope("t_b", "b"),
        format!(
            r#"{{"kind":"edge","id":"e","effect":"attenuate","from":"t_a","to":"t_b","grade":{{"fate":{{{}}},"bond":{{"k":"Intact"}},"merge":{{"k":"Single"}}}}}}"#,
            FULL
        ),
        r#"{"kind":"use_model","name":"strict","floor":{"fate":{"quality":{"k":"Present"}}}}"#
            .to_string(),
    ];
    let r = query_store("absent", &lines, "a", "strict");
    assert_eq!(
        r.code, 2,
        "expected a hermeneia-side refusal\n{}{}",
        r.stdout, r.stderr
    );
    assert!(r.stderr.contains("quality"), "{}", r.stderr);
}
