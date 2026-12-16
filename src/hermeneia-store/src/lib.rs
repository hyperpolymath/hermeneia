// SPDX-FileCopyrightText: © 2026 Jonathan D.A. Jewell (hyperpolymath) <j.d.a.jewell@open.ac.uk>
// SPDX-License-Identifier: MPL-2.0
//
// The store seam.
//
// The adapter to Vocarium (its M2) does not exist yet. Vocarium itself does: its
// store engine `voc` is built and gated in its own repository. Hermeneia
// therefore ships its own JSONL store behind a narrow trait, so that the adapter
// can be substituted without the planner changing. See docs/SPEC.adoc
// §"The store seam".
//
// Note which side of the seam the grade algebra falls on: `neighbours` takes a
// bound in the retention order, so any implementation that supports it owns the
// cost of comparing grades. The planner never does. That is what keeps the
// algebra decision deferrable.

use hermeneia_ir::json::{self, Json};
use hermeneia_ir::{Bond, Delta, Fate, Floor, Grade, Merge};
use std::collections::BTreeMap;
use std::fmt;

pub type TropeId = String;

/// A stored particular: a property-instance with a bearer, a context, and a
/// provenance record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trope {
    pub id: TropeId,
    pub quality: String,
    pub bearer: String,
    pub context: String,
    pub record: String,
}

/// A recorded transformation between particulars, carrying a DECLARED grade.
/// The store keeps grades; it does not compute them — Haec produces them.
#[derive(Clone, Debug)]
pub struct StoreEdge {
    pub id: String,
    pub effect: String,
    /// The sources: two distinct particulars for a `fuse`, one for any other
    /// effect.
    pub from: Vec<TropeId>,
    pub to: TropeId,
    pub grade: Grade,
}

/// A maximal chain of transformations from a subject to a terminus.
#[derive(Clone, Debug)]
pub struct Path {
    pub edges: Vec<StoreEdge>,
    pub terminus: TropeId,
}

/// A named use-model: a partial demand vector over grade coordinates.
#[derive(Clone, Debug)]
pub struct UseModelDef {
    pub name: String,
    pub floor: Floor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    NotFound(String),
    Ambiguous {
        what: String,
        candidates: Vec<String>,
    },
    Malformed {
        line: usize,
        msg: String,
    },
    Io(String),
    /// The operation is part of the language but this store does not implement
    /// it. Reported honestly rather than returning an empty result.
    Unsupported(&'static str),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::NotFound(w) => write!(f, "not found: {}", w),
            StoreError::Ambiguous { what, candidates } => write!(
                f,
                "ambiguous {}: {} candidates ({})",
                what,
                candidates.len(),
                candidates.join(", ")
            ),
            StoreError::Malformed { line, msg } => write!(f, "store line {}: {}", line, msg),
            StoreError::Io(m) => write!(f, "io: {}", m),
            StoreError::Unsupported(op) => {
                write!(f, "`{}` is not implemented by this store", op)
            }
        }
    }
}

impl std::error::Error for StoreError {}

/// The seam. Vocarium implements this; the JSONL stub below implements it now.
pub trait StoreProvider {
    fn get(&self, id: &str) -> Result<Trope, StoreError>;
    /// Find particulars by quality, optionally narrowed by context.
    fn find(&self, quality: &str, ctx: Option<&str>) -> Result<Vec<Trope>, StoreError>;
    /// Bounded neighbourhood: particulars reachable within `max_loss` in the
    /// retention order. The implementation owns the algebra cost.
    fn neighbours(&self, id: &str, max_loss: Delta) -> Result<Vec<Trope>, StoreError>;
    /// All maximal transformation paths leading out of `from`.
    fn paths_from(&self, from: &str) -> Result<Vec<Path>, StoreError>;
    /// Every recorded transformation whose output is `to`: the particular's
    /// own derivation. Empty means `to` is an original record. The planner
    /// needs this to emit a complete history — see docs/SPEC.adoc
    /// §"History completeness".
    fn edges_into(&self, to: &str) -> Result<Vec<StoreEdge>, StoreError>;
    /// Resolve a named use-model to its floor.
    fn use_model(&self, name: &str) -> Result<UseModelDef, StoreError>;
}

// ───────────────────────── the JSONL stub ─────────────────────────

/// A JSONL store. Each line is one record discriminated by `kind`:
/// `trope`, `edge`, or `use_model`.
#[derive(Debug, Default)]
pub struct JsonlStore {
    tropes: BTreeMap<TropeId, Trope>,
    edges: Vec<StoreEdge>,
    use_models: BTreeMap<String, UseModelDef>,
}

impl JsonlStore {
    pub fn load(src: &str) -> Result<JsonlStore, StoreError> {
        let mut s = JsonlStore::default();
        for (n, raw) in src.lines().enumerate() {
            let line = n + 1;
            let t = raw.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            let v = json::parse(t).map_err(|e| StoreError::Malformed { line, msg: e })?;
            let kind = v
                .get("kind")
                .and_then(Json::as_str)
                .ok_or(StoreError::Malformed {
                    line,
                    msg: "record has no 'kind'".into(),
                })?;
            match kind {
                "trope" => {
                    let t = parse_trope(&v).map_err(|msg| StoreError::Malformed { line, msg })?;
                    s.tropes.insert(t.id.clone(), t);
                }
                "edge" => {
                    let e = parse_edge(&v).map_err(|msg| StoreError::Malformed { line, msg })?;
                    s.edges.push(e);
                }
                "use_model" => {
                    let u =
                        parse_use_model(&v).map_err(|msg| StoreError::Malformed { line, msg })?;
                    s.use_models.insert(u.name.clone(), u);
                }
                other => {
                    return Err(StoreError::Malformed {
                        line,
                        msg: format!("unknown kind '{}'", other),
                    })
                }
            }
        }
        Ok(s)
    }

    pub fn load_file(path: &std::path::Path) -> Result<JsonlStore, StoreError> {
        let src = std::fs::read_to_string(path)
            .map_err(|e| StoreError::Io(format!("{}: {}", path.display(), e)))?;
        JsonlStore::load(&src)
    }

    /// The seed corpus: the README's own worked example, so that the
    /// documentation and the tests are one artefact.
    pub fn seed() -> JsonlStore {
        JsonlStore::load(SEED).expect("the embedded seed corpus must parse")
    }

    pub fn len(&self) -> usize {
        self.tropes.len()
    }
    pub fn is_empty(&self) -> bool {
        self.tropes.is_empty()
    }
}

pub const SEED: &str = include_str!("../corpus/seed.jsonl");

fn field<'a>(v: &'a Json, k: &str) -> Result<&'a str, String> {
    v.get(k)
        .and_then(Json::as_str)
        .ok_or_else(|| format!("missing string field '{}'", k))
}

fn parse_trope(v: &Json) -> Result<Trope, String> {
    Ok(Trope {
        id: field(v, "id")?.to_string(),
        quality: field(v, "quality")?.to_string(),
        bearer: field(v, "bearer")?.to_string(),
        context: field(v, "context")?.to_string(),
        record: field(v, "record")?.to_string(),
    })
}

fn parse_fate(v: &Json) -> Result<Fate, String> {
    Fate::from_json(v)
}

/// Decode a stored grade.
///
/// All six coordinates are REQUIRED, as the Trope IR schema requires them
/// (`grade.required = [fate, bond, merge]`, `fate.required` = all four fields).
/// An unstated coordinate is an error and is never read as `Present`, `Intact`
/// or `Single`: those are the best values, and defaulting to them would credit
/// a transformation with retention nobody declared.
fn parse_grade(v: &Json) -> Result<Grade, String> {
    let f = v.get("fate").ok_or("grade missing 'fate'")?;
    let pick = |k: &str| -> Result<Fate, String> {
        let x = f.get(k).ok_or_else(|| {
            format!(
                "grade missing 'fate.{}'; an unstated coordinate is not read as Present",
                k
            )
        })?;
        parse_fate(x).map_err(|e| format!("fate.{}: {}", k, e))
    };
    let bond = Bond::from_json(
        v.get("bond")
            .ok_or("grade missing 'bond'; an unstated bond is not read as Intact")?,
    )?;
    let merge = Merge::from_json(
        v.get("merge")
            .ok_or("grade missing 'merge'; an unstated merge is not read as Single")?,
    )?;
    Ok(Grade {
        quality: pick("quality")?,
        bearer: pick("bearer")?,
        context: pick("context")?,
        record: pick("record")?,
        bond,
        merge,
    })
}

/// The sources of an edge. A fuse blends two distinct particulars, so its
/// `from` is an array of exactly two different ids. Every other effect has one
/// source, written as a string.
fn parse_sources(v: &Json, id: &str, effect: &str) -> Result<Vec<TropeId>, String> {
    let from = v.get("from").ok_or("missing field 'from'")?;
    if effect == "fuse" {
        let two = from
            .as_arr()
            .ok_or_else(|| format!("edge '{}': a fuse needs 'from' as an array of two ids", id))?;
        let ids: Vec<TropeId> = two
            .iter()
            .map(|x| x.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or_else(|| format!("edge '{}': 'from' entries must be strings", id))?;
        if ids.len() != 2 {
            return Err(format!(
                "edge '{}': a fuse takes exactly 2 sources, got {}",
                id,
                ids.len()
            ));
        }
        if ids[0] == ids[1] {
            return Err(format!("edge '{}': a fuse takes two distinct sources", id));
        }
        Ok(ids)
    } else {
        let one = from.as_str().ok_or_else(|| {
            format!(
                "edge '{}': effect '{}' takes one source, written as a string (only a fuse takes two)",
                id, effect
            )
        })?;
        Ok(vec![one.to_string()])
    }
}

/// Only a fuse blends, so only a fuse carries a `Fused` merge, and a fuse that
/// says `Single` claims a singleness it does not have (the IR schema ties the
/// merge kind to the effect). Both mismatches are refused here.
fn parse_edge(v: &Json) -> Result<StoreEdge, String> {
    let id = field(v, "id")?.to_string();
    let effect = field(v, "effect")?.to_string();
    let from = parse_sources(v, &id, &effect)?;
    let grade = parse_grade(v.get("grade").ok_or("edge missing 'grade'")?)?;
    let fused = matches!(grade.merge, Merge::Fused(_));
    if effect == "fuse" && !fused {
        return Err(format!(
            "edge '{}': a fuse must carry a Fused merge with a tau tag",
            id
        ));
    }
    if effect != "fuse" && fused {
        return Err(format!(
            "edge '{}': a Fused merge needs a fuse; effect '{}' blends nothing",
            id, effect
        ));
    }
    Ok(StoreEdge {
        id,
        effect,
        from,
        to: field(v, "to")?.to_string(),
        grade,
    })
}

/// Refuse any key outside `allowed`. A floor is a demand: a coordinate this
/// loader skipped would leave the use-model weaker than it was declared, with
/// nothing to show for it.
fn only_keys(v: &Json, allowed: &[&str], what: &str) -> Result<(), String> {
    match v {
        Json::Obj(m) => match m.keys().find(|k| !allowed.contains(&k.as_str())) {
            Some(k) => Err(format!(
                "{} has unknown coordinate '{}' (expected: {})",
                what,
                k,
                allowed.join(", ")
            )),
            None => Ok(()),
        },
        _ => Err(format!("{} must be an object", what)),
    }
}

fn parse_use_model(v: &Json) -> Result<UseModelDef, String> {
    let floor_v = v.get("floor").ok_or("use_model missing 'floor'")?;
    only_keys(floor_v, &["fate", "bond", "merge"], "floor")?;
    let mut floor = Floor::default();
    if let Some(f) = floor_v.get("fate") {
        only_keys(f, &["quality", "bearer", "context", "record"], "floor.fate")?;
        let pick = |k: &str| -> Result<Option<Fate>, String> {
            f.get(k)
                .map(|x| parse_fate(x).map_err(|e| format!("floor.fate.{}: {}", k, e)))
                .transpose()
        };
        floor.quality = pick("quality")?;
        floor.bearer = pick("bearer")?;
        floor.context = pick("context")?;
        floor.record = pick("record")?;
    }
    // Omitted means no demand. PRESENT means a demand, and one that cannot be
    // read is an error rather than a silently weaker floor.
    if let Some(b) = floor_v.get("bond") {
        floor.bond = Some(Bond::from_json(b).map_err(|e| format!("floor.bond: {}", e))?);
    }
    if let Some(m) = floor_v.get("merge") {
        floor.merge = Some(Merge::from_json(m).map_err(|e| format!("floor.merge: {}", e))?);
    }
    if floor.is_empty() {
        return Err("floor declares no demand; the schema requires at least one".into());
    }
    Ok(UseModelDef {
        name: field(v, "name")?.to_string(),
        floor,
    })
}

impl StoreProvider for JsonlStore {
    fn get(&self, id: &str) -> Result<Trope, StoreError> {
        self.tropes
            .get(id)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(format!("trope '{}'", id)))
    }

    fn find(&self, quality: &str, ctx: Option<&str>) -> Result<Vec<Trope>, StoreError> {
        Ok(self
            .tropes
            .values()
            .filter(|t| t.quality == quality)
            .filter(|t| ctx.is_none_or(|c| t.context == c))
            .cloned()
            .collect())
    }

    fn neighbours(&self, _id: &str, _max_loss: Delta) -> Result<Vec<Trope>, StoreError> {
        // Bounded traversal needs the retention order, which lives in
        // trope-checker. Slice v1 does not implement `evoke`, so this reports
        // the gap rather than silently returning nothing. See docs/SPEC.adoc.
        Err(StoreError::Unsupported("evoke (bounded neighbourhood)"))
    }

    fn paths_from(&self, from: &str) -> Result<Vec<Path>, StoreError> {
        if !self.tropes.contains_key(from) {
            return Err(StoreError::NotFound(format!("trope '{}'", from)));
        }
        // Maximal chains, walking forward. The seed corpus is a small DAG; the
        // visited set guards against a malformed cyclic store.
        let mut out = Vec::new();
        let mut stack: Vec<(Vec<StoreEdge>, String, Vec<String>)> =
            vec![(Vec::new(), from.to_string(), vec![from.to_string()])];
        while let Some((acc, at, seen)) = stack.pop() {
            let nexts: Vec<&StoreEdge> = self
                .edges
                .iter()
                .filter(|e| e.from.contains(&at) && !seen.contains(&e.to))
                .collect();
            if nexts.is_empty() {
                if !acc.is_empty() {
                    out.push(Path {
                        edges: acc,
                        terminus: at,
                    });
                }
                continue;
            }
            for e in nexts {
                let mut a = acc.clone();
                a.push((*e).clone());
                let mut s = seen.clone();
                s.push(e.to.clone());
                stack.push((a, e.to.clone(), s));
            }
        }
        Ok(out)
    }

    fn edges_into(&self, to: &str) -> Result<Vec<StoreEdge>, StoreError> {
        if !self.tropes.contains_key(to) {
            return Err(StoreError::NotFound(format!("trope '{}'", to)));
        }
        Ok(self.edges.iter().filter(|e| e.to == to).cloned().collect())
    }

    fn use_model(&self, name: &str) -> Result<UseModelDef, StoreError> {
        self.use_models
            .get(name)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(format!("use-model '{}'", name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_corpus_loads() {
        let s = JsonlStore::seed();
        assert!(!s.is_empty(), "seed corpus must contain particulars");
    }

    #[test]
    fn finds_the_readme_subject() {
        let s = JsonlStore::seed();
        let hits = s.find("authentic language", None).unwrap();
        assert_eq!(hits.len(), 1, "the README subject must resolve uniquely");
        assert_eq!(hits[0].bearer, "Paul de Man");
    }

    #[test]
    fn the_subject_has_exactly_one_path() {
        let s = JsonlStore::seed();
        let subj = &s.find("authentic language", None).unwrap()[0];
        let paths = s.paths_from(&subj.id).unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].edges.len(), 1);
    }

    #[test]
    fn use_model_resolves_to_a_partial_floor() {
        let s = JsonlStore::seed();
        let u = s.use_model("critical-paraphrase").unwrap();
        assert!(
            u.floor.quality.is_some(),
            "must demand something of quality"
        );
        assert!(
            u.floor.bearer.is_none(),
            "an omitted coordinate must impose NO demand"
        );
    }

    #[test]
    fn unknown_use_model_is_not_found() {
        let s = JsonlStore::seed();
        assert!(matches!(
            s.use_model("no-such-model"),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn evoke_is_unsupported_not_silently_empty() {
        let s = JsonlStore::seed();
        assert!(matches!(
            s.neighbours("t_authentic_language", Delta::Q(3)),
            Err(StoreError::Unsupported(_))
        ));
    }

    #[test]
    fn malformed_line_reports_its_number() {
        let src = "{\"kind\":\"trope\",\"id\":\"a\",\"quality\":\"q\",\"bearer\":\"b\",\"context\":\"c\",\"record\":\"r\"}\nnot json\n";
        match JsonlStore::load(src) {
            Err(StoreError::Malformed { line, .. }) => assert_eq!(line, 2),
            other => panic!("expected Malformed on line 2, got {:?}", other),
        }
    }

    #[test]
    fn deceptive_grade_is_rejected_by_the_loader() {
        let src = r#"{"kind":"edge","id":"e","effect":"attenuate","from":"a","to":"b","grade":{"fate":{"quality":{"k":"Falsified"}}}}"#;
        assert!(matches!(
            JsonlStore::load(src),
            Err(StoreError::Malformed { .. })
        ));
    }

    const FULL_FATE: &str = r#""fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}}"#;

    fn edge_line(grade_body: &str) -> String {
        format!(
            r#"{{"kind":"edge","id":"e","effect":"attenuate","from":"a","to":"b","grade":{{{}}}}}"#,
            grade_body
        )
    }

    const FUSED_GRADE: &str = r#""fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Fused","tau":"t"}"#;
    const SINGLE_GRADE: &str = r#""fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}"#;

    fn edge_with(effect: &str, from: &str, grade_body: &str) -> String {
        format!(
            r#"{{"kind":"edge","id":"e","effect":"{}","from":{},"to":"c","grade":{{{}}}}}"#,
            effect, from, grade_body
        )
    }

    fn refused(src: &str, needle: &str) {
        match JsonlStore::load(src) {
            Err(StoreError::Malformed { msg, .. }) => assert!(msg.contains(needle), "{}", msg),
            other => panic!("expected Malformed ({}), got {:?}", needle, other),
        }
    }

    /// A fuse records two distinct sources and is found walking forward from
    /// either of them.
    #[test]
    fn a_fuse_edge_loads_with_two_sources() {
        let src = format!(
            "{}\n{}\n{}\n{}\n",
            r#"{"kind":"trope","id":"a","quality":"qa","bearer":"b","context":"c","record":"r"}"#,
            r#"{"kind":"trope","id":"b","quality":"qb","bearer":"b","context":"c","record":"r"}"#,
            r#"{"kind":"trope","id":"c","quality":"qc","bearer":"b","context":"c","record":"r"}"#,
            edge_with("fuse", r#"["a","b"]"#, FUSED_GRADE)
        );
        let s = JsonlStore::load(&src).unwrap();
        let into = s.edges_into("c").unwrap();
        assert_eq!(into.len(), 1);
        assert_eq!(into[0].from, vec!["a".to_string(), "b".to_string()]);
        for start in ["a", "b"] {
            let paths = s.paths_from(start).unwrap();
            assert_eq!(paths.len(), 1, "from {}", start);
            assert_eq!(paths[0].terminus, "c");
        }
    }

    /// The shapes of a fuse the IR schema forbids are refused on load.
    #[test]
    fn a_malformed_fuse_fails_the_load() {
        refused(&edge_with("fuse", r#""a""#, FUSED_GRADE), "array of two");
        refused(&edge_with("fuse", r#"["a"]"#, FUSED_GRADE), "exactly 2");
        refused(
            &edge_with("fuse", r#"["a","b","c"]"#, FUSED_GRADE),
            "exactly 2",
        );
        refused(&edge_with("fuse", r#"["a","a"]"#, FUSED_GRADE), "distinct");
        refused(&edge_with("fuse", r#"["a",7]"#, FUSED_GRADE), "strings");
        refused(
            &edge_with("fuse", r#"["a","b"]"#, SINGLE_GRADE),
            "Fused merge",
        );
    }

    /// Only a fuse takes two sources.
    #[test]
    fn two_sources_on_another_effect_fail_the_load() {
        refused(
            &edge_with("attenuate", r#"["a","b"]"#, SINGLE_GRADE),
            "one source",
        );
    }

    /// Only a fuse blends: a single-source edge that declares `Fused` fails
    /// the load, and the same edge declaring `Single` loads.
    #[test]
    fn a_fused_merge_on_a_single_source_edge_fails_the_load() {
        let fused = edge_line(&format!(
            r#"{},"bond":{{"k":"Intact"}},"merge":{{"k":"Fused","tau":"t"}}"#,
            FULL_FATE
        ));
        match JsonlStore::load(&fused) {
            Err(StoreError::Malformed { msg, .. }) => {
                assert!(msg.contains("Fused"), "{}", msg)
            }
            other => panic!("expected Malformed, got {:?}", other),
        }
        let single = edge_line(&format!(
            r#"{},"bond":{{"k":"Intact"}},"merge":{{"k":"Single"}}"#,
            FULL_FATE
        ));
        assert!(!matches!(
            JsonlStore::load(&single),
            Err(StoreError::Malformed { .. })
        ));
    }

    /// Defect 2, at the seam where it bites: a stored grade whose delta does
    /// not fit must fail the load.
    #[test]
    fn out_of_range_delta_fails_the_load() {
        let src = edge_line(
            r#""fate":{"quality":{"k":"Attenuated","delta":4294967296},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}"#,
        );
        assert!(matches!(
            JsonlStore::load(&src),
            Err(StoreError::Malformed { .. })
        ));
    }

    /// Defect 3. A floor's `merge` demand must reach the planner. Dropping it
    /// leaves a use-model that demands less than it declares.
    #[test]
    fn floor_merge_demand_is_parsed() {
        let src = r#"{"kind":"use_model","name":"u","floor":{"fate":{"quality":{"k":"Attenuated","delta":3}},"merge":{"k":"Single"}}}"#;
        let s = JsonlStore::load(src).expect("a floor with a merge demand must load");
        assert_eq!(s.use_model("u").unwrap().floor.merge, Some(Merge::Single));

        // A merge demand on its own is a demand: the floor is not empty.
        let only = r#"{"kind":"use_model","name":"m","floor":{"merge":{"k":"Fused","tau":"t"}}}"#;
        let s = JsonlStore::load(only).expect("a merge-only floor declares a demand");
        assert_eq!(
            s.use_model("m").unwrap().floor.merge,
            Some(Merge::Fused("t".into()))
        );
    }

    /// Defect 3, same class: a coordinate the floor names but this loader
    /// cannot read must be refused, not skipped.
    #[test]
    fn unreadable_floor_coordinates_are_refused() {
        for floor in [
            // a deceptive merge demand
            r#"{"fate":{"quality":{"k":"Present"}},"merge":{"k":"Conflated"}}"#,
            // a bond demand with no kind
            r#"{"fate":{"quality":{"k":"Present"}},"bond":{}}"#,
            // a misspelt coordinate
            r#"{"fate":{"quality":{"k":"Present"},"recrod":{"k":"Present"}}}"#,
            r#"{"fate":{"quality":{"k":"Present"}},"merg":{"k":"Single"}}"#,
        ] {
            let src = format!(r#"{{"kind":"use_model","name":"u","floor":{}}}"#, floor);
            assert!(
                matches!(JsonlStore::load(&src), Err(StoreError::Malformed { .. })),
                "accepted floor {}",
                floor
            );
        }
    }

    /// Defect 4. A grade coordinate the record does not state must not be read
    /// as the best value. The schema requires all six; absence is an error.
    #[test]
    fn absent_grade_coordinates_are_errors_not_best_values() {
        let complete = edge_line(&format!(
            r#"{},"bond":{{"k":"Intact"}},"merge":{{"k":"Single"}}"#,
            FULL_FATE
        ));
        assert!(JsonlStore::load(&complete).is_ok(), "control must load");

        let cases = [
            (
                "fate.record absent",
                r#""fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}"#.to_string(),
            ),
            (
                "fate.quality absent",
                r#""fate":{"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}"#.to_string(),
            ),
            (
                "bond absent",
                format!(r#"{},"merge":{{"k":"Single"}}"#, FULL_FATE),
            ),
            (
                "bond without a kind",
                format!(r#"{},"bond":{{}},"merge":{{"k":"Single"}}"#, FULL_FATE),
            ),
            (
                "merge absent",
                format!(r#"{},"bond":{{"k":"Intact"}}"#, FULL_FATE),
            ),
            (
                "merge without a kind",
                format!(r#"{},"bond":{{"k":"Intact"}},"merge":{{}}"#, FULL_FATE),
            ),
        ];
        for (what, body) in cases {
            let got = JsonlStore::load(&edge_line(&body));
            assert!(
                matches!(got, Err(StoreError::Malformed { .. })),
                "{}: loaded as {:?}",
                what,
                got.map(|s| s.edges)
            );
        }
    }
}
