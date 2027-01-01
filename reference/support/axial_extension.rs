//! #892 opens wedged atropisomer inputs that the original worker refused.
//! Such a case is accepted only when every axis RDKit perceives in the input
//! survives on the same bond with the same winding (bond stereo 6/7) and the
//! same M/P label, and no other axis appears. A finished MOL drawing
//! (`Checked::MolDocument`) may instead lose an axis, but never add, invert or
//! relabel one. `reference/atropisomer_axes.py` reads the input as the
//! original worker does.
use anyhow::{Context, ensure};
use reshiki::{
    chemistry::{
        document, molfile, reaction,
        stereo::{
            cip::{configuration::Target, digraph::Descriptor, label},
            perception::State,
        },
    },
    document::Document,
    engine::Response,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Mutex,
};

/// What the test checked: one molecular state, an RXN reader result with
/// `reactants`/`products`/`agents`, a finished document, or a finished MOL
/// drawing, which may lose an axis but never add, invert or relabel one.
#[allow(dead_code)]
pub enum Checked<'a> {
    State(&'a Value),
    Reaction(&'a Value),
    Document(&'a Document),
    MolDocument(&'a Document),
}

type Axis = (usize, usize, u64, Option<String>);

pub fn accepted(
    name: &str,
    failure: Option<&str>,
    format: &str,
    text: &str,
    checked: Checked,
) -> bool {
    // The original worker raises this error only for RDKit's atropisomer bond
    // stereo; its generic contract errors count only for the atropisomer
    // corpus and RDKit's wedged biaryl reaction fixture for GitHub #7669.
    let atropisomer = failure == Some("This bond stereochemistry is not supported yet.")
        || ((name.contains("atropisomer/") || name == "reaction source/github7669_1.rxn")
            && matches!(
                failure,
                Some(
                    "Outside the existing editable chemistry contract"
                        | "Outside the editable reaction contract"
                )
            ));
    if !atropisomer {
        return false;
    }
    let Some(expected) = rdkit(format, text) else {
        return false;
    };
    match checked {
        Checked::State(state) => {
            expected.len() == 1 && axes(state).is_some_and(|actual| actual == expected[0])
        }
        Checked::Reaction(imported) => {
            let states: Vec<_> = ["reactants", "products", "agents"]
                .iter()
                .flat_map(|role| imported[*role].as_array().into_iter().flatten())
                .map(|participant| &participant["molecule"]["state"])
                .collect();
            states.len() == expected.len()
                && states
                    .iter()
                    .zip(&expected)
                    .all(|(state, axes_)| axes(state).is_some_and(|actual| &actual == axes_))
        }
        Checked::Document(doc) => in_document(doc, &expected, false).unwrap_or(false),
        Checked::MolDocument(doc) => in_document(doc, &expected, true).unwrap_or(false),
    }
}

/// Map each RDKit molecule's atoms onto the prepared document state: a
/// reaction participant lists its atoms in document order, as `write_rxn` does.
/// With `may_lose`, the drawing may keep only some of the expected axes: each
/// axis it keeps must be expected, with the same winding and label, and each
/// M/P label it shows must be an expected axis's own label.
fn in_document(doc: &Document, expected: &[BTreeSet<Axis>], may_lose: bool) -> Option<bool> {
    let molecule = document::prepare(doc).ok()?;
    let state_index: HashMap<u64, usize> = molecule
        .ids
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect();
    let position: HashMap<u64, usize> = doc
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let molecules: Vec<Vec<u64>> = match doc.reactions.as_slice() {
        [] => vec![doc.atoms.iter().map(|a| a.id).collect()],
        [reaction] => reaction
            .reactants
            .iter()
            .chain(&reaction.products)
            .chain(&reaction.agents)
            .map(|p| {
                let mut atoms = p.atoms.clone();
                atoms.sort_by_key(|id| position.get(id).copied());
                atoms
            })
            .collect(),
        _ => return None,
    };
    if molecules.len() != expected.len() {
        return Some(false);
    }
    // Each expected axis with the label the returned drawing shows on its bond.
    let mut shown = Vec::new();
    for (atoms, axes_) in molecules.iter().zip(expected) {
        for (a, b, stereo, label) in axes_ {
            let (a, b) = (*atoms.get(*a)?, *atoms.get(*b)?);
            let bond = doc
                .bonds
                .iter()
                .find(|bond| (bond.a, bond.b) == (a, b) || (bond.a, bond.b) == (b, a))?;
            let (a, b) = (*state_index.get(&a)?, *state_index.get(&b)?);
            let axis = (a.min(b), a.max(b), *stereo, label.clone());
            shown.push((axis, bond.cip_label.clone()));
        }
    }
    let wanted: BTreeSet<_> = shown.iter().map(|(axis, _)| axis.clone()).collect();
    let actual = axes(&serde_json::to_value(&molecule.state).ok()?)?;
    if !may_lose {
        return Some(shown.iter().all(|(axis, label)| *label == axis.3) && actual == wanted);
    }
    let axial = |label: &Option<String>| matches!(label.as_deref(), Some("M" | "P"));
    Some(
        actual.is_subset(&wanted)
            && shown.iter().all(|(axis, label)| {
                *label == axis.3 || (!actual.contains(axis) && label.is_none())
            })
            && doc.bonds.iter().filter(|b| axial(&b.cip_label)).count()
                == shown.iter().filter(|(_, label)| axial(label)).count(),
    )
}

/// Every axis of a state, labelled by the native CIP labeler.
fn axes(state: &Value) -> Option<BTreeSet<Axis>> {
    let parsed: State = serde_json::from_value(state.clone()).ok()?;
    let options = label::Options {
        atoms: None,
        bonds: None,
        max_iterations: 0,
    };
    let labels: HashMap<usize, &str> = label::assign(&parsed, &options)
        .ok()?
        .labels
        .iter()
        .filter_map(|l| match (l.target, l.descriptor) {
            (Target::Bond(i), Descriptor::M) => Some((i, "M")),
            (Target::Bond(i), Descriptor::P) => Some((i, "P")),
            _ => None,
        })
        .collect();
    Some(
        parsed
            .metadata
            .bonds
            .iter()
            .zip(&parsed.graph.bonds)
            .enumerate()
            .filter(|(_, (meta, _))| matches!(meta.stereo, 6 | 7))
            .map(|(i, (meta, bond))| {
                (
                    bond.a.min(bond.b),
                    bond.a.max(bond.b),
                    u64::from(meta.stereo),
                    labels.get(&i).map(|l| (*l).to_owned()),
                )
            })
            .collect(),
    )
}

type Helper = Mutex<Option<(Child, ChildStdin, BufReader<ChildStdout>)>>;

fn query(helper: &Helper, script: &str, request: Value) -> anyhow::Result<String> {
    let mut helper = helper
        .lock()
        .map_err(|_| anyhow::anyhow!("RDKit helper failed"))?;
    if helper.is_none() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut child = Command::new(root.join(if cfg!(windows) {
            ".venv/Scripts/python.exe"
        } else {
            ".venv/bin/python"
        }))
        .arg(root.join(script))
        .env("PYTHONUTF8", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
        let stdin = child.stdin.take().context("Missing RDKit input")?;
        let stdout = BufReader::new(child.stdout.take().context("Missing RDKit output")?);
        *helper = Some((child, stdin, stdout));
    }
    let (_, stdin, stdout) = helper.as_mut().context("Missing RDKit helper")?;
    writeln!(stdin, "{request}")?;
    let mut line = String::new();
    ensure!(stdout.read_line(&mut line)? > 0, "{script} stopped");
    Ok(line)
}

fn extension(kind: &str, text: &str) -> anyhow::Result<Option<Value>> {
    static HELPER: Helper = Mutex::new(None);
    let line = query(
        &HELPER,
        "reference/support/drawing_extensions.py",
        json!({"kind": kind, "text": text}),
    )?;
    Ok(serde_json::from_str(&line)?)
}

/// The strict drawing API can retain a complete coordination configuration.
/// It still refuses an RXN projection that loses an axis.
#[allow(dead_code)]
pub fn coordination_drawing(failure: Option<&str>, text: &str) -> anyhow::Result<Option<Value>> {
    if failure == Some("This stereochemistry class is not supported yet.") && text.contains("3D") {
        extension("drawing", text)
    } else {
        Ok(None)
    }
}

/// Only the engine has a warning channel for lost RXN axes and MOL query
/// assumptions. Predict the full response from the input, never from a native
/// drawing or its warnings. Keep the corresponding strict refusals covered.
#[allow(dead_code)]
pub fn import_expectation(
    format: &str,
    failure: Option<&str>,
    text: &str,
) -> anyhow::Result<Option<Response>> {
    let kind = match (format, failure) {
        ("rxn", Some("This bond stereochemistry is not supported yet.")) if text.contains("3D") => {
            "axes"
        }
        ("rxn", Some("This stereochemistry class is not supported yet."))
            if text.contains("3D") =>
        {
            "coordination"
        }
        ("mol", Some("This bond type is not supported yet."))
            if text.contains("V2000") || text.contains(" FIELDNAME=HYD FIELDDATA=0\n") =>
        {
            "query"
        }
        _ => return Ok(None),
    };
    let Some(value) = extension(kind, text)? else {
        return Ok(None);
    };
    if kind == "axes" {
        let read = reaction::read_rxn(text)?;
        ensure!(
            matches!(read.drawing(), Err(reaction::Error::Invalid(reason)) if reason == "The drawing cannot keep this reaction's atropisomer axes"),
            "Expected the strict drawing to refuse lost RXN axes"
        );
    } else if kind == "query" {
        ensure!(
            matches!(
                molfile::read(text),
                Err(molfile::ReadError::Unsupported(
                    "query or unspecified bond order"
                ))
            ),
            "Expected the strict reader to refuse a MOL query bond"
        );
    }
    Ok(Some(serde_json::from_value(value)?))
}

/// RDKit's axes per molecule, from a persistent helper process.
fn rdkit(format: &str, text: &str) -> Option<Vec<BTreeSet<Axis>>> {
    static HELPER: Helper = Mutex::new(None);
    let line = query(
        &HELPER,
        "reference/atropisomer_axes.py",
        json!({"format": format, "text": text}),
    )
    .ok()?;
    let molecules: Vec<Vec<Value>> = serde_json::from_str(&line).ok()?;
    molecules
        .iter()
        .map(|axes_| {
            axes_
                .iter()
                .map(|axis| {
                    Some((
                        usize::try_from(axis["atoms"][0].as_u64()?).ok()?,
                        usize::try_from(axis["atoms"][1].as_u64()?).ok()?,
                        axis["stereo"].as_u64()?,
                        axis["label"].as_str().map(str::to_owned),
                    ))
                })
                .collect()
        })
        .collect()
}
