// SPDX-FileCopyrightText: © 2026 Jonathan D.A. Jewell (hyperpolymath) <j.d.a.jewell@open.ac.uk>
// SPDX-License-Identifier: MPL-2.0
//
// Query planning: a parsed voke expression plus a store become a Trope IR
// document. The planner never composes or compares grades — it lays out the
// DAG and lets trope-checker do the algebra. See docs/SPEC.adoc.

use hermeneia_ir::{Document, Edge, Node, UseModel};
use hermeneia_store::{StoreError, StoreProvider};
use hermeneia_syntax::{Invoke, Query, Show};
use std::fmt;

#[derive(Debug)]
pub enum PlanError {
    Store(StoreError),
    /// The subject resolved to no particular.
    NoSubject(String),
    /// The subject resolved to several; the query must be narrowed.
    AmbiguousSubject {
        quality: String,
        ids: Vec<String>,
    },
    /// The subject has no recorded transformation path, so there is nothing to
    /// judge: a use-model asks what the particular becomes, and it becomes
    /// nothing here.
    NoPath(String),
    /// Several paths lead out of the subject. Choosing between them is
    /// `intervoke`, which slice v1 does not implement.
    AmbiguousPath {
        subject: String,
        count: usize,
    },
    /// A particular in the judged history has more than one recorded
    /// derivation. The checker allows a node exactly one producing edge, and
    /// choosing one here would hide the other's loss.
    AmbiguousHistory {
        node: String,
        edges: Vec<String>,
    },
    /// The emitted IR failed the structural checks.
    Ir(String),
    /// Asked to show something this build cannot honestly produce.
    CannotShow(Show, &'static str),
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanError::Store(e) => write!(f, "{}", e),
            PlanError::NoSubject(q) => write!(f, "no particular has quality \"{}\"", q),
            PlanError::AmbiguousSubject { quality, ids } => write!(
                f,
                "\"{}\" resolves to {} particulars ({}); narrow it with `within context`",
                quality,
                ids.len(),
                ids.join(", ")
            ),
            PlanError::NoPath(s) => write!(
                f,
                "\"{}\" has no recorded transformation path, so there is nothing to judge under a use-model",
                s
            ),
            PlanError::AmbiguousPath { subject, count } => write!(
                f,
                "\"{}\" has {} candidate paths; choosing between them is `intervoke`, \
                 which is not implemented in this build",
                subject, count
            ),
            PlanError::AmbiguousHistory { node, edges } => write!(
                f,
                "\"{}\" has {} recorded derivations ({}); a history with more than one \
                 producer for a particular cannot be judged, and none is chosen for you",
                node,
                edges.len(),
                edges.join(", ")
            ),
            PlanError::Ir(m) => write!(f, "emitted IR is invalid: {}", m),
            PlanError::CannotShow(s, why) => write!(f, "cannot show `{}`: {}", s.as_str(), why),
        }
    }
}

impl std::error::Error for PlanError {}

impl From<StoreError> for PlanError {
    fn from(e: StoreError) -> Self {
        PlanError::Store(e)
    }
}

/// The result of planning: the IR to hand to the checker, plus what the query
/// asked to see.
pub struct Plan {
    pub document: Document,
    pub show: Vec<Show>,
    pub subject: String,
    pub use_model: String,
    pub terminus: String,
}

/// Plan any supported query.
pub fn plan<S: StoreProvider>(store: &S, query: &Query) -> Result<Plan, PlanError> {
    match query {
        Query::Invoke(i) => plan_invoke(store, i),
    }
}

/// `invoke` — call a particular into a declared use.
///
/// Resolve the subject, resolve the use-model to a floor, take the recorded
/// transformation path, and lay out the whole recorded history of the path's
/// terminus as a DAG whose output node is that terminus. The verdict is then `floor ⊑ acc(terminus)`, computed by
/// the checker.
fn plan_invoke<S: StoreProvider>(store: &S, q: &Invoke) -> Result<Plan, PlanError> {
    // `show loss` needs the per-dimension residue vector, which the checker CLI
    // does not emit (it prints one witness edge and coordinate). Refusing is
    // honest; inventing a vector would not be. See docs/SPEC.adoc.
    if let Some(s) = q.show.iter().find(|s| matches!(s, Show::Loss)) {
        return Err(PlanError::CannotShow(
            *s,
            "the checker CLI reports a witness edge and coordinate, not the full \
             per-dimension loss vector",
        ));
    }
    if let Some(s) = q.show.iter().find(|s| matches!(s, Show::Warrant)) {
        return Err(PlanError::CannotShow(
            *s,
            "warrants require the warrant graph, which arrives with `revoke`",
        ));
    }

    let hits = store.find(&q.subject, None)?;
    let subject = match hits.len() {
        0 => return Err(PlanError::NoSubject(q.subject.clone())),
        1 => hits.into_iter().next().expect("length checked"),
        _ => {
            return Err(PlanError::AmbiguousSubject {
                quality: q.subject.clone(),
                ids: hits.into_iter().map(|t| t.id).collect(),
            })
        }
    };

    let um = store.use_model(&q.use_model)?;

    let mut paths = store.paths_from(&subject.id)?;
    let path = match paths.len() {
        0 => return Err(PlanError::NoPath(q.subject.clone())),
        1 => paths.pop().expect("length checked"),
        n => {
            return Err(PlanError::AmbiguousPath {
                subject: q.subject.clone(),
                count: n,
            })
        }
    };

    // Lay out the DAG: the COMPLETE history of the judged node, not just the
    // forward chain. The checker gives a node with no producing edge the grade
    // ε (an original record), so an edge left out is loss left out. Walk
    // backwards from the terminus through every recorded derivation, which
    // covers the forward path and everything upstream of the subject.
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut seen = vec![path.terminus.clone()];
    let mut frontier = vec![path.terminus.clone()];
    while let Some(at) = frontier.pop() {
        let t = store.get(&at)?;
        nodes.push(Node::trope(t.id.clone(), Some(t.quality.clone())));
        let into = store.edges_into(&at)?;
        // One producer per node is what the checker accepts. Two recorded
        // derivations are refused here, by name, and never narrowed to one.
        if into.len() > 1 {
            return Err(PlanError::AmbiguousHistory {
                node: at,
                edges: into.into_iter().map(|e| e.id).collect(),
            });
        }
        for e in into {
            // `seen` also stops a malformed cyclic store from looping; the
            // cycle's edges are still emitted and the checker rejects them.
            // A fuse has two sources; each is walked, each once.
            for i in &e.inputs {
                if !seen.contains(i) {
                    seen.push(i.clone());
                    frontier.push(i.clone());
                }
            }
            edges.push(Edge {
                id: e.id,
                effect: e.effect,
                inputs: e.inputs,
                output: e.to,
                grade: e.grade,
            });
        }
    }
    // Discovered terminus-first; emit originals-first so the IR reads forwards.
    nodes.reverse();
    edges.reverse();

    // The forward path must lie inside the history just laid out. If a store
    // implementation's `paths_from` and `edges_into` disagree, say so.
    if let Some(missing) = path
        .edges
        .iter()
        .find(|p| !edges.iter().any(|e| e.id == p.id))
    {
        return Err(PlanError::Ir(format!(
            "path edge '{}' is not among the recorded derivations of '{}'",
            missing.id, path.terminus
        )));
    }

    let document = Document {
        nodes,
        edges,
        use_model: UseModel {
            id: None,
            label: Some(um.name.clone()),
            output: path.terminus.clone(),
            floor: um.floor.clone(),
        },
    };

    // Catch a malformed emission here, as a Hermeneia bug, rather than letting
    // it surface downstream as a `validation-fault` exit from the checker.
    document.validate().map_err(PlanError::Ir)?;

    Ok(Plan {
        document,
        show: q.show.clone(),
        subject: q.subject.clone(),
        use_model: q.use_model.clone(),
        terminus: path.terminus,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hermeneia_store::JsonlStore;
    use hermeneia_syntax::parse;

    fn plan_src(src: &str) -> Result<Plan, PlanError> {
        let store = JsonlStore::seed();
        let q = parse(src).expect("test query must parse");
        plan(&store, &q)
    }

    #[test]
    fn plans_the_readme_example() {
        let p = plan_src(
            "invoke \"authentic language\" under use_model \"critical-paraphrase\" show verdict",
        )
        .expect("should plan");
        assert_eq!(p.document.nodes.len(), 2);
        assert_eq!(p.document.edges.len(), 1);
        assert_eq!(p.document.edges[0].effect, "attenuate");
        assert_eq!(p.terminus, "t_real_language");
        assert_eq!(p.document.use_model.output, "t_real_language");
    }

    #[test]
    fn emitted_ir_is_structurally_valid() {
        let p = plan_src(
            "invoke \"authentic language\" under use_model \"critical-paraphrase\" show verdict",
        )
        .unwrap();
        assert!(p.document.validate().is_ok());
    }

    #[test]
    fn floor_omits_undemanded_coordinates() {
        let p = plan_src(
            "invoke \"authentic language\" under use_model \"critical-paraphrase\" show verdict",
        )
        .unwrap();
        let f = &p.document.use_model.floor;
        assert!(f.quality.is_some());
        assert!(f.bearer.is_none() && f.context.is_none() && f.record.is_none());
    }

    #[test]
    fn unknown_subject_is_reported() {
        assert!(matches!(
            plan_src(
                "invoke \"no such quality\" under use_model \"critical-paraphrase\" show verdict"
            ),
            Err(PlanError::NoSubject(_))
        ));
    }

    #[test]
    fn unknown_use_model_is_reported() {
        assert!(matches!(
            plan_src("invoke \"authentic language\" under use_model \"nope\" show verdict"),
            Err(PlanError::Store(StoreError::NotFound(_)))
        ));
    }

    #[test]
    fn show_loss_is_refused_honestly() {
        match plan_src(
            "invoke \"authentic language\" under use_model \"critical-paraphrase\" show loss",
        ) {
            Err(PlanError::CannotShow(Show::Loss, _)) => {}
            other => panic!("expected an honest refusal, got {:?}", other.err()),
        }
    }

    #[test]
    fn a_terminus_with_no_path_is_reported() {
        // The paraphrase is a terminus: nothing leads out of it.
        let store = JsonlStore::seed();
        let q =
            parse("invoke \"real language\" under use_model \"critical-paraphrase\" show verdict")
                .unwrap();
        assert!(matches!(plan(&store, &q), Err(PlanError::NoPath(_))));
    }

    /// A three-step history: an original, a lossy derivation of it (the
    /// subject), and a further derivation (the terminus that gets judged).
    const DERIVED_SUBJECT: &str = r#"
{"kind":"trope","id":"t_origin","quality":"origin","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"t_mid","quality":"mid","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"t_end","quality":"end","bearer":"b","context":"c","record":"r"}
{"kind":"edge","id":"e_lossy_ancestor","effect":"attenuate","from":"t_origin","to":"t_mid","grade":{"fate":{"quality":{"k":"Attenuated","delta":5},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}}}
{"kind":"edge","id":"e_forward","effect":"attenuate","from":"t_mid","to":"t_end","grade":{"fate":{"quality":{"k":"Attenuated","delta":1},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}}}
{"kind":"use_model","name":"strict","floor":{"fate":{"quality":{"k":"Attenuated","delta":3}}}}
"#;

    /// Defect 1. The checker treats a node with no producing edge as an
    /// original record with grade ε. So the emitted DAG must carry EVERY edge
    /// into the judged output, transitively — leave out the subject's own
    /// derivation and the subject is judged as if it had lost nothing.
    #[test]
    fn history_of_a_derived_subject_is_emitted_whole() {
        let store = JsonlStore::load(DERIVED_SUBJECT).unwrap();
        let q = parse("invoke \"mid\" under use_model \"strict\" show verdict").unwrap();
        let p = plan(&store, &q).expect("should plan");
        assert_eq!(p.terminus, "t_end");

        let ids: Vec<&str> = p.document.edges.iter().map(|e| e.id.as_str()).collect();
        assert!(
            ids.contains(&"e_lossy_ancestor"),
            "the edge INTO the subject is missing, so the subject is judged as a root: {:?}",
            ids
        );
        assert!(ids.contains(&"e_forward"), "{:?}", ids);

        // Stated generally: every stored edge into any emitted node is emitted.
        for n in &p.document.nodes {
            for stored in store.edges_into(&n.id).unwrap() {
                assert!(
                    ids.contains(&stored.id.as_str()),
                    "node {} is emitted without its producing edge {}",
                    n.id,
                    stored.id
                );
            }
        }
        assert!(p.document.validate().is_ok());
    }

    /// Two recorded derivations of one node cannot be laid out as one history
    /// (the checker allows a node one producer). Refuse; do not pick one.
    #[test]
    fn a_node_with_two_derivations_is_refused() {
        let src = format!(
            "{}\n{}\n{}\n",
            DERIVED_SUBJECT,
            r#"{"kind":"trope","id":"t_other","quality":"other","bearer":"b","context":"c","record":"r"}"#,
            r#"{"kind":"edge","id":"e_second","effect":"attenuate","from":"t_other","to":"t_mid","grade":{"fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}}}"#
        );
        let store = JsonlStore::load(&src).unwrap();
        let q = parse("invoke \"mid\" under use_model \"strict\" show verdict").unwrap();
        assert!(matches!(
            plan(&store, &q),
            Err(PlanError::AmbiguousHistory { .. })
        ));
    }

    /// Defect 3, at the wire: a merge demand must appear in the emitted floor.
    #[test]
    fn a_merge_demand_reaches_the_emitted_floor() {
        let src = format!(
            "{}\n{}\n",
            DERIVED_SUBJECT,
            r#"{"kind":"use_model","name":"unmerged","floor":{"fate":{"quality":{"k":"Attenuated","delta":9}},"merge":{"k":"Single"}}}"#
        );
        let store = JsonlStore::load(&src).unwrap();
        let q = parse("invoke \"mid\" under use_model \"unmerged\" show verdict").unwrap();
        let p = plan(&store, &q).unwrap();
        let floor = p.document.to_json();
        let floor = floor.get("use_model").unwrap().get("floor").unwrap();
        assert_eq!(
            floor
                .get("merge")
                .and_then(|m| m.get("k"))
                .and_then(|k| k.as_str()),
            Some("Single")
        );
    }

    /// Two originals fused into one particular, then one further step.
    const FUSED_HISTORY: &str = r#"
{"kind":"trope","id":"t_s1","quality":"station one","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"t_s2","quality":"station two","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"t_avg","quality":"average","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"t_note","quality":"note","bearer":"b","context":"c","record":"r"}
{"kind":"edge","id":"e_fuse","effect":"fuse","inputs":["t_s1","t_s2"],"output":"t_avg","grade":{"fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Fused","tau":"average-of-two"}}}
{"kind":"edge","id":"e_note","effect":"attenuate","from":"t_avg","to":"t_note","grade":{"fate":{"quality":{"k":"Attenuated","delta":1},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Single"}}}
{"kind":"use_model","name":"unmerged","floor":{"merge":{"k":"Single"}}}
"#;

    /// A stored fuse is emitted as a `fuse` edge with both inputs, in the
    /// stored order, and a Fused merge with its tau; both sources are nodes.
    /// It is emitted whichever source the query starts from, and also when the
    /// subject is downstream of it.
    #[test]
    fn a_stored_fuse_is_emitted_with_both_inputs_and_its_tau() {
        let store = JsonlStore::load(FUSED_HISTORY).unwrap();
        for subject in ["station one", "station two", "average"] {
            let q = parse(&format!(
                "invoke \"{}\" under use_model \"unmerged\" show verdict",
                subject
            ))
            .unwrap();
            let p = plan(&store, &q).unwrap_or_else(|e| panic!("{}: {}", subject, e));
            assert_eq!(p.terminus, "t_note", "{}", subject);
            let fuse = p
                .document
                .edges
                .iter()
                .find(|e| e.id == "e_fuse")
                .unwrap_or_else(|| panic!("{}: the fuse was not emitted", subject));
            assert_eq!(fuse.effect, "fuse");
            assert_eq!(fuse.inputs, vec!["t_s1".to_string(), "t_s2".to_string()]);
            assert_eq!(fuse.output, "t_avg");
            assert_eq!(
                fuse.grade.merge,
                hermeneia_ir::Merge::Fused("average-of-two".into())
            );
            let mut nodes: Vec<&str> = p.document.nodes.iter().map(|n| n.id.as_str()).collect();
            nodes.sort_unstable();
            assert_eq!(nodes, ["t_avg", "t_note", "t_s1", "t_s2"], "{}", subject);
            assert_eq!(p.document.edges.len(), 2, "{}", subject);
            assert!(p.document.validate().is_ok());
        }
    }

    /// Two fuses sharing a source: the shared source is one node, not two.
    #[test]
    fn a_source_shared_by_two_fuses_is_emitted_once() {
        let src = r#"
{"kind":"trope","id":"a","quality":"qa","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"b","quality":"qb","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"ab","quality":"qab","bearer":"b","context":"c","record":"r"}
{"kind":"trope","id":"aab","quality":"qaab","bearer":"b","context":"c","record":"r"}
{"kind":"edge","id":"f1","effect":"fuse","inputs":["a","b"],"output":"ab","grade":{"fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Fused","tau":"t1"}}}
{"kind":"edge","id":"f2","effect":"fuse","inputs":["a","ab"],"output":"aab","grade":{"fate":{"quality":{"k":"Present"},"bearer":{"k":"Present"},"context":{"k":"Present"},"record":{"k":"Present"}},"bond":{"k":"Intact"},"merge":{"k":"Fused","tau":"t2"}}}
{"kind":"use_model","name":"u","floor":{"merge":{"k":"Single"}}}
"#;
        let store = JsonlStore::load(src).unwrap();
        let q = parse("invoke \"qb\" under use_model \"u\" show verdict").unwrap();
        let p = plan(&store, &q).expect("should plan");
        let mut nodes: Vec<&str> = p.document.nodes.iter().map(|n| n.id.as_str()).collect();
        nodes.sort_unstable();
        assert_eq!(nodes, ["a", "aab", "ab", "b"]);
        assert_eq!(p.document.edges.len(), 2);
        assert!(p.document.validate().is_ok());
    }
}
