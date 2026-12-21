use super::{
    Preparation, Request, State,
    chain_layout::{
        self,
        clearance::{self, Quality},
    },
    depict, molecular, prepare, smiles,
};
use crate::{
    cleanup::{Layout, Options, Orientation, Scope},
    document::Document,
    engine::native_cleanup,
};

// Erythromycin A (PubChem CID 12560). The canonical order reproduces the
// overlapping OH and glycosidic O. The second order has a severely shortened bond.
const ERYTHROMYCIN: &str = "CC[C@H]1OC(=O)[C@H](C)[C@@H](O[C@H]2C[C@@](C)(OC)[C@@H](O)[C@H](C)O2)[C@H](C)[C@@H](O[C@@H]2O[C@H](C)C[C@H](N(C)C)[C@H]2O)[C@](C)(O)C[C@@H](C)C(=O)[C@H](C)[C@@H](O)[C@]1(C)O";
const PUBCHEM: &str = "CC[C@@H]1[C@@]([C@@H]([C@H](C(=O)[C@@H](C[C@@]([C@@H]([C@H]([C@@H]([C@H](C(=O)O1)C)O[C@H]2C[C@@]([C@H]([C@@H](O2)C)O)(C)OC)C)O[C@H]3[C@@H]([C@H](C[C@H](O3)C)N(C)C)O)(C)O)C)C)O)(C)O";

// Clarithromycin (PubChem CID 84029) has a methoxy group in place of one OH.
const CLARITHROMYCIN: &str = "CC[C@@H]1[C@@]([C@@H]([C@H](C(=O)[C@@H](C[C@@]([C@@H]([C@H]([C@@H]([C@H](C(=O)O1)C)O[C@H]2C[C@@]([C@H]([C@@H](O2)C)O)(C)OC)C)O[C@H]3[C@@H]([C@H](C[C@H](O3)C)N(C)C)O)(C)OC)C)C)O)(C)O";

fn check(molecule: &molecular::Molecule, doc: &Document, expected: &str) -> anyhow::Result<()> {
    let state = &molecule.state;
    let points = &molecule.positions;
    assert_eq!(clearance::geometry(state, points), Quality::Clear);
    assert_eq!(clearance::labels(state, points, doc), Quality::Clear);
    for b in &state.graph.bonds {
        let (p, q) = (points[b.a], points[b.b]);
        assert!(((p.x - q.x).hypot(p.y - q.y) - 1.5).abs() < 0.01, "{b:?}");
    }
    // Read back from the wedges alone. Cached stereo would conceal any
    // inverted or lost centre when the sugar rings change sides.
    let mut visible = doc.clone();
    for atom in &mut visible.atoms {
        atom.stereo = None;
    }
    for bond in &mut visible.bonds {
        bond.stereo = None;
        bond.stereo_atoms.clear();
    }
    let perceived = molecular::prepare(&visible)?;
    assert_eq!(
        smiles::write::write(&perceived.state, Default::default())?.text,
        expected
    );
    Ok(())
}

fn crowded_drawing(state: &State) -> anyhow::Result<Document> {
    let ranks = vec![None; state.graph.atoms.len()];
    let old = depict::compute(state, &ranks, None, Default::default())?;
    Ok(chain_layout::label_document(state, &old.positions).unwrap())
}

#[test]
fn macrolide_import_and_cleanup_separate_the_sugars_and_keep_visible_stereo() -> anyhow::Result<()>
{
    for text in [ERYTHROMYCIN, PUBCHEM, CLARITHROMYCIN] {
        let state = smiles::read(text)?.prepared.state;
        let expected = smiles::write::write(&state, Default::default())?.text;
        let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("deferred import");
        };
        assert!(imported.warnings.is_empty());
        check(&imported.molecule, &imported.document, &expected)?;
        let original = crowded_drawing(&state)?;
        for (source, orientation) in [
            (&original, Orientation::Keep),
            (&original, Orientation::Free),
            (&original, Orientation::Iupac),
            (&imported.document, Orientation::Keep),
        ] {
            let mut request = Request::molecule("clean", source.clone());
            let mut options = Options::default();
            options.set_orientation(orientation);
            request.cleanup = Some(options);
            let cleaned = native_cleanup::prepare(&request)?;
            assert!(cleaned.warnings.is_empty());
            check(
                cleaned.molecule.as_ref().unwrap(),
                &cleaned.document,
                &expected,
            )?;
        }
    }
    Ok(())
}

#[test]
fn automatic_layout_handles_a_macrolide_and_counterion_in_either_order() -> anyhow::Result<()> {
    let cation = ERYTHROMYCIN.replace("N(C)C", "[NH+](C)C");
    // Different input order, starting at a sugar.
    let sugar_first = "[C@H]1([C@@H](O)[C@@H](O[C@H](C)C1)O[C@@H]1[C@@H](C)[C@H](O[C@H]2C[C@](C)([C@H]([C@H](C)O2)O)OC)[C@@H](C)C(=O)O[C@@H]([C@@](O)([C@H](O)[C@@H](C)C([C@H](C)C[C@@]1(C)O)=O)C)CC)[NH+](C)C.[Cl-]";
    for text in [
        format!("{cation}.[Cl-]"),
        format!("[Cl-].{cation}"),
        sugar_first.to_owned(),
    ] {
        let state = smiles::read(&text)?.prepared.state;
        let expected = smiles::write::write(&state, Default::default())?.text;
        let Preparation::Complete(imported) = prepare(Request::import_smiles(&text))? else {
            anyhow::bail!("deferred import");
        };
        assert!(imported.warnings.is_empty());
        check(&imported.molecule, &imported.document, &expected)?;
    }
    Ok(())
}

#[test]
fn coordgen_uses_native_for_fixed_atoms_and_explains_why() -> anyhow::Result<()> {
    let drawing = crowded_drawing(&smiles::read(ERYTHROMYCIN)?.prepared.state)?;
    let mut request = Request::molecule("clean", drawing.clone());
    request.cleanup = Some(Options {
        layout: Layout::CoordGen,
        scope: Scope::SelectedAtoms,
        ..Default::default()
    });
    request.selected_ids = Some(vec![drawing.atoms[0].id]);
    let cleaned = native_cleanup::prepare(&request)?;
    assert!(
        cleaned
            .warnings
            .iter()
            .any(|w| w.contains("unselected atoms fixed"))
    );
    for atom in drawing.atoms.iter().skip(1) {
        assert_eq!(
            cleaned.document.atom(atom.id).unwrap().position,
            atom.position
        );
    }
    Ok(())
}

fn inward_turns(molecule: &molecular::Molecule) -> usize {
    molecule
        .state
        .rings
        .atoms
        .iter()
        .map(|ring| {
            let mut positive = 0;
            for i in 0..ring.len() {
                let [a, b, c] =
                    [0, 1, 2].map(|step| molecule.positions[ring[(i + step) % ring.len()]]);
                if (b.x - a.x) * (c.y - b.y) > (b.y - a.y) * (c.x - b.x) {
                    positive += 1;
                }
            }
            positive.min(ring.len() - positive)
        })
        .sum()
}

#[test]
fn automatic_opens_crowns_on_import_and_clean_up_and_native_restores_the_polygon()
-> anyhow::Result<()> {
    for (text, corners) in [
        ("C1COCCOCCOCCO1", 4),
        ("C1COCCOCCOCCOCCO1", 5),
        ("C1COCCOCCOCCOCCOCCO1", 6),
        ("c1ccc2c(c1)OCCOCCOc1ccccc1OCCOCCO2", 6),
    ] {
        let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("deferred import");
        };
        assert_eq!(inward_turns(&imported.molecule), corners, "{text}");
        let mut request = Request::molecule("clean", imported.document.clone());
        if imported.molecule.state.rings.atoms.len() == 1 {
            request.cleanup = Some(Options {
                layout: Layout::Native,
                ..Default::default()
            });
            let native = native_cleanup::prepare(&request)?;
            assert_eq!(inward_turns(native.molecule.as_ref().unwrap()), 0, "{text}");
            request.document = Some(native.document);
        }
        for layout in [Layout::Automatic, Layout::CoordGen] {
            request.cleanup = Some(Options {
                layout,
                ..Default::default()
            });
            let result = native_cleanup::prepare(&request)?;
            assert_eq!(
                inward_turns(result.molecule.as_ref().unwrap()),
                corners,
                "{text}, {layout:?}"
            );
            assert_eq!(result.document.bonds.len(), imported.document.bonds.len());
        }
    }
    Ok(())
}

#[test]
fn two_crowns_and_counterions_need_no_native_layout_before_packing() -> anyhow::Result<()> {
    let text = "[Na+].C1COCCOCCOCCO1.C1COCCOCCOCCOCCO1.[Cl-]";
    let state = smiles::read(text)?.prepared.state;
    let layout = crate::engine::coordgen::on_import(&state, |_| {
        panic!("both rings have CoordGen coordinates and isolated ions need only packing")
    })?;
    assert!(layout.warnings.is_empty());
    assert_eq!(layout.positions.len(), 29);
    for bond in &state.graph.bonds {
        let (a, b) = (layout.positions[bond.a], layout.positions[bond.b]);
        assert!(((a.x - b.x).hypot(a.y - b.y) - 1.5).abs() < 1e-6);
    }
    let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
        anyhow::bail!("deferred import");
    };
    assert_eq!(
        clearance::geometry(&state, &imported.molecule.positions),
        Quality::Clear
    );
    Ok(())
}

#[test]
fn macrocycle_in_a_mixture_does_not_switch_an_unrelated_component() -> anyhow::Result<()> {
    let Preparation::Complete(imported) =
        prepare(Request::import_smiles("C1CCCCCCCC1.C1COCCOCCOCCOCCOCCO1"))?
    else {
        anyhow::bail!("deferred import")
    };
    assert_eq!(inward_turns(&imported.molecule), 6);
    // CoordGen would vary the nonane bond lengths by more than 10%.
    // A separate crown ether must not change the regular native nonagon.
    let points = &imported.molecule.positions;
    for i in 0..9 {
        let (a, b) = (points[i], points[(i + 1) % 9]);
        assert!(((a.x - b.x).hypot(a.y - b.y) - 1.5).abs() < 1e-6);
    }
    let source = imported.document;
    let mut request = Request::molecule("clean", source.clone());
    request.selected_ids = Some(vec![source.atoms[9].id]);
    request.cleanup = Some(Options {
        layout: Layout::Native,
        scope: Scope::SelectedMolecules,
        ..Default::default()
    });
    let cleaned = native_cleanup::prepare(&request)?;
    for (a, b) in source.atoms.iter().zip(&cleaned.document.atoms).take(9) {
        assert_eq!(a.position, b.position);
    }
    assert_eq!(inward_turns(cleaned.molecule.as_ref().unwrap()), 0);
    Ok(())
}

#[test]
fn long_rings_finish_and_the_size_limit_applies_per_molecule() -> anyhow::Result<()> {
    let ring = |n: usize| format!("C1{}1", "C".repeat(n - 1));
    let limit = crate::engine::coordgen::MAX_ATOMS;
    for size in [60, limit] {
        let state = smiles::read(&ring(size))?.prepared.state;
        let layout = crate::engine::coordgen::on_import(&state, |_| {
            panic!("the unrestrained ring should have a perfect CoordGen shape")
        })?;
        assert_eq!(layout.positions.len(), size);
        assert_eq!(
            clearance::geometry(&state, &layout.positions),
            Quality::Clear
        );
    }
    let oversize = ring(limit + 1);
    let Preparation::Complete(imported) = prepare(Request::import_smiles(&oversize))? else {
        anyhow::bail!("deferred import");
    };
    assert_eq!(inward_turns(&imported.molecule), 0);
    let mut request = Request::molecule("clean", imported.document);
    request.cleanup = Some(Options::default());
    let automatic = native_cleanup::prepare(&request)?.document;
    request.cleanup = Some(Options {
        layout: Layout::Native,
        ..Default::default()
    });
    assert_eq!(automatic, native_cleanup::prepare(&request)?.document);
    request.cleanup = Some(Options {
        layout: Layout::CoordGen,
        ..Default::default()
    });
    assert!(matches!(
        native_cleanup::prepare(&request),
        Err(native_cleanup::Error::CoordGenLimit)
    ));
    let crown = "C1COCCOCCOCCOCCOCCO1";
    for text in [format!("{oversize}.{crown}"), format!("{crown}.{oversize}")] {
        let Preparation::Complete(imported) = prepare(Request::import_smiles(&text))? else {
            anyhow::bail!("deferred import");
        };
        assert_eq!(inward_turns(&imported.molecule), 6);
    }
    Ok(())
}

#[test]
fn only_automatic_falls_back_when_a_partial_bond_cannot_be_laid_out() -> anyhow::Result<()> {
    let Preparation::Complete(imported) = prepare(Request::import_smiles("C1CCCCCCCCCCC1"))? else {
        anyhow::bail!("deferred import");
    };
    // A dashed partial bond has no equivalent in the CoordGen adapter.
    let mut source = imported.document;
    source.bonds[0].order = 7;
    source.bonds[0].display = "dashed".into();
    assert!(crate::engine::coordgen::use_automatically(
        &molecular::prepare(&source)?.state
    ));
    let mut request = Request::molecule("clean", source);
    let mut clean = |layout| {
        request.cleanup = Some(Options {
            layout,
            ..Default::default()
        });
        native_cleanup::prepare(&request)
    };
    let automatic = clean(Layout::Automatic)?.document;
    assert_eq!(automatic.bonds[0].order, 7);
    assert_eq!(automatic, clean(Layout::Native)?.document);
    assert!(matches!(
        clean(Layout::CoordGen),
        Err(native_cleanup::Error::CoordGen)
    ));
    Ok(())
}

#[test]
fn forced_coordgen_rejects_invalid_coordinates_and_reversed_alkene_geometry() -> anyhow::Result<()>
{
    // With no heavy atom to center, CoordGen returns non-finite points.
    // Its small-ring template also draws trans-cyclooctene as cis.
    for text in ["[H][H]", "C1CC/C=C/CCC1"] {
        let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("deferred import");
        };
        let mut request = Request::molecule("clean", imported.document);
        request.cleanup = Some(Options {
            layout: Layout::CoordGen,
            ..Default::default()
        });
        assert!(
            matches!(
                native_cleanup::prepare(&request),
                Err(native_cleanup::Error::CoordGen)
            ),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn explicit_coordgen_retains_dative_directions_and_visible_alkene_stereo() -> anyhow::Result<()> {
    for text in [
        "C[Pt](C)(<-P(C)(C)C)<-P(C)(C)C",
        "Br[Mg]c1ccccc1",
        "C[Zn]C",
        "F/C=C/Cl",
        r"F/C=C\Cl",
        "C1CCCC/C=C/CCCCC1",
        r"C1CCCC/C=C\CCCCC1",
    ] {
        let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("deferred import");
        };
        let state = &imported.molecule.state;
        let expected = smiles::write::write(state, Default::default())?.text;
        let mut request = Request::molecule("clean", imported.document.clone());
        request.cleanup = Some(Options {
            layout: Layout::CoordGen,
            ..Default::default()
        });
        let mut visible = native_cleanup::prepare(&request)?.document;
        for bond in &mut visible.bonds {
            bond.stereo = None;
            bond.stereo_atoms.clear();
        }
        let read = molecular::prepare(&visible)?;
        assert_eq!(
            smiles::write::write(&read.state, Default::default())?.text,
            expected,
            "{text}"
        );
        let dative = |d: &Document| {
            d.bonds
                .iter()
                .filter(|b| b.order == 5)
                .map(|b| (b.a, b.b))
                .collect::<Vec<_>>()
        };
        assert_eq!(dative(&visible), dative(&imported.document));
        if text.contains("[Pt]") {
            assert_eq!(dative(&visible).len(), 2);
        }
    }
    Ok(())
}

#[test]
fn equivalent_crown_bridges_project_outward_and_fused_benzenes_are_level() -> anyhow::Result<()> {
    for text in [
        "C1COCCOCCOCCO1",
        "O1CCOCCOCCOCC1",
        "C1COCCOCCOCCOCCO1",
        "O1CCOCCOCCOCCOCC1",
        "c1ccc2c(c1)OCCOCCOc1ccccc1OCCOCCO2",
        "O1CCOCCOc2ccccc2OCCOCCOc2ccccc21",
    ] {
        let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("deferred import");
        };
        let mut request = Request::molecule("clean", imported.document.clone());
        let mut options = Options::default();
        options.set_orientation(Orientation::Free);
        request.cleanup = Some(options);
        let cleaned = native_cleanup::prepare(&request)?;
        for molecule in [&imported.molecule, cleaned.molecule.as_ref().unwrap()] {
            let state = &molecule.state;
            let points = &molecule.positions;
            let ring = state.rings.atoms.iter().max_by_key(|r| r.len()).unwrap();
            let mean = |ring: &[usize]| {
                let n = ring.len() as f64;
                let x = ring.iter().map(|&i| points[i].x).sum::<f64>() / n;
                let y = ring.iter().map(|&i| points[i].y).sum::<f64>() / n;
                (x, y)
            };
            let (x, y) = mean(ring);
            let radius = |i: usize| (points[i].x - x).hypot(points[i].y - y);
            let oxygen = ring
                .iter()
                .copied()
                .find(|&i| state.graph.atoms[i].atomic_number == 8)
                .unwrap();
            for &i in ring {
                if state.graph.atoms[i].atomic_number == 8 {
                    assert!((radius(i) - radius(oxygen)).abs() < 1e-4, "{text}");
                } else {
                    assert!(radius(i) > radius(oxygen) + 0.2, "{text}");
                }
            }
            let benzenes: Vec<_> = state
                .rings
                .atoms
                .iter()
                .filter(|r| r.len() == 6)
                .map(|r| mean(r))
                .collect();
            if ring.len() == 18 {
                assert_eq!(benzenes.len(), 2);
                assert!(
                    benzenes
                        .iter()
                        .all(|&(bx, by)| (by - y).abs() < 1e-4 && (bx - x).abs() > radius(oxygen))
                );
            } else {
                // One oxygen at the top places a complete bridge in the upper right.
                assert!(ring.iter().any(|&i| state.graph.atoms[i].atomic_number == 8
                    && (points[i].x - x).abs() < 1e-4
                    && points[i].y > y));
            }
        }
    }
    Ok(())
}

#[test]
fn lactone_ester_is_at_the_top_in_either_traversal() -> anyhow::Result<()> {
    for text in ["O=C1OCCCCCCCCCC1", "C1CCCCCCCCCOC1=O", "C1CCCCCCC(=O)OCCC1"] {
        let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("deferred import");
        };
        let mut request = Request::molecule("clean", imported.document.clone());
        let mut options = Options {
            layout: Layout::CoordGen,
            ..Default::default()
        };
        options.set_orientation(Orientation::Free);
        request.cleanup = Some(options);
        let cleaned = native_cleanup::prepare(&request)?;
        for (molecule, drawing) in [
            (&imported.molecule, &imported.document),
            (cleaned.molecule.as_ref().unwrap(), &cleaned.document),
        ] {
            let state = &molecule.state;
            let points = &molecule.positions;
            let ring = &state.rings.atoms[0];
            let x = ring.iter().map(|&i| points[i].x).sum::<f64>() / ring.len() as f64;
            let y = ring.iter().map(|&i| points[i].y).sum::<f64>() / ring.len() as f64;
            let b = state.graph.bonds.iter().find(|b| b.order == 2).unwrap();
            let (c, o) = if ring.contains(&b.a) {
                (points[b.a], points[b.b])
            } else {
                (points[b.b], points[b.a])
            };
            let ester = *ring
                .iter()
                .find(|&&i| state.graph.atoms[i].atomic_number == 8)
                .unwrap();
            assert!(
                o.y > c.y && (o.x - c.x).abs() < 1e-4 && (c.x - x).abs() < 1e-3,
                "{text}"
            );
            assert!(ring.iter().all(|&i| c.y >= points[i].y), "{text}");
            assert!(points[ester].x > x && points[ester].y > y, "{text}");
            assert_eq!(clearance::labels(state, points, drawing), Quality::Clear);
            assert_eq!(clearance::geometry(state, points), Quality::Clear);
        }
    }
    Ok(())
}

#[test]
fn cyclic_tetraglycine_keeps_the_coordgen_contour() -> anyhow::Result<()> {
    for text in [
        "O=C1NCC(=O)NCC(=O)NCC(=O)NC1",
        "C1NC(=O)CNC(=O)CNC(=O)CNC1=O",
    ] {
        let Preparation::Complete(imported) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("deferred import");
        };
        let molecule = &imported.molecule;
        assert_eq!(inward_turns(molecule), 3);
        assert_eq!(
            clearance::labels(&molecule.state, &molecule.positions, &imported.document),
            Quality::Clear
        );
    }
    Ok(())
}
