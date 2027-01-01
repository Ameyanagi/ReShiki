use super::*;

#[test]
fn ring_predicates_survive_native_save_and_edit() -> Result<(), String> {
    for predicate in ["[#6;R]", "[#6;!R]"] {
        let doc = read(&format!("{predicate}(=[#8])"))?;
        assert_eq!(doc.atoms.len(), 2);
        assert!(doc.atoms.iter().all(|atom| atom.element == "*"));
        assert_eq!(doc.atoms[0].smarts.as_deref(), Some(predicate));
        assert_eq!(doc.atoms[1].smarts.as_deref(), Some("[#8]"));
        assert_eq!(doc.bonds[0].order, 2);
        let (a, b) = crate::scene::atom_label_bounds(&doc.atoms[0], &doc).unwrap();
        let (c, d) = crate::scene::atom_label_bounds(&doc.atoms[1], &doc).unwrap();
        assert!(b.x < c.x || d.x < a.x || b.y < c.y || d.y < a.y);
        let refresh = crate::atom_labels::refresh::Refresh::calculate(&doc, &Default::default())?;
        assert_eq!(refresh.notice, None);
        let reopened = Document::from_native_file(&doc.file_json()?)?;
        assert_eq!(write(&reopened)?, format!("{predicate}=[#8]"));
        let edited = crate::atom_text::apply(
            &reopened,
            reopened.atoms[0].id,
            "[#6;R2]",
            Default::default(),
        )?;
        assert_eq!(write(&edited)?, "[#6;R2]=[#8]");
    }
    Ok(())
}

#[test]
fn implicit_bonds_branches_and_recursive_predicates_are_distinct() -> Result<(), String> {
    let text = "c1cc(-[#6;!R](=[#8])[O,N])ccc1.[$([#6]#[#7]);!R:2]";
    let doc = read(text)?;
    assert_eq!(doc.atoms.len(), 10);
    assert_eq!(doc.bonds[0].smarts.as_deref(), Some(""));
    assert_eq!(doc.bonds[2].smarts.as_deref(), Some("-"));
    assert_eq!(write(&doc)?, text);
    Ok(())
}

#[test]
fn numbered_ring_bond_uses_either_end_and_rejects_conflicts() -> Result<(), String> {
    for text in ["C=%12CCC%12", "C1CCC=1", "C=1CCC=1"] {
        let doc = read(text)?;
        assert_eq!(doc.bonds[3].order, 2);
        assert_eq!(write(&doc)?, "C1CCC=1");
    }
    assert!(read("C=1CCC-1").is_err());
    Ok(())
}

#[test]
fn new_atoms_and_bonds_export_from_the_live_query_graph() -> Result<(), String> {
    let mut doc = read("[#6]#[#7]")?;
    let start = doc.atoms[0].id;
    let end = doc.add_atom("O", Point::new(0., 100.));
    doc.add_bond(start, end, 1, "plain");
    assert_eq!(write(&doc)?, "[#6](#[#7])-O");
    doc.delete(&[doc.atoms[1].id]);
    assert_eq!(write(&doc)?, "[#6]-O");
    doc.add_bond(start, end, 2, "plain");
    assert_eq!(doc.bonds[0].smarts.as_deref(), Some("="));
    assert_eq!(write(&doc)?, "[#6]=O");
    assert!(document::prepare(&doc).is_err());
    doc.version = SMARTS_QUERIES - 1;
    assert!(doc.validate().unwrap_err().contains("version"));
    Ok(())
}

#[test]
fn ordinary_molecules_export_as_readable_queries() -> Result<(), String> {
    let mut doc = Document::default();
    let carbon = doc.add_atom("C", Point::new(0., 0.));
    for (element, x, y, order) in [("C", -36., 21., 1), ("O", 0., -42., 2), ("C", 36., 21., 1)] {
        let id = doc.add_atom(element, Point::new(x, y));
        doc.add_bond(carbon, id, order, "plain");
    }
    let query = read(&write(&doc)?)?;
    assert_eq!(query.atoms.len(), 4);
    assert!(query.bonds.iter().any(|b| b.smarts.as_deref() == Some("=")));
    Ok(())
}

#[test]
fn unsupported_predicates_and_multiple_records_fail_instead_of_being_dropped() {
    for text in [
        "",
        "C~C",
        "C:C",
        "C!@N",
        "C-,=N",
        "F/C=C/F",
        "[C@H](O)N",
        "C\nO",
        "C name",
        "C |$foo$|",
        "C1CC",
        "[#6;]",
    ] {
        assert!(read(text).is_err(), "{text:?}");
    }
    let long = format!("O[{}C]", "!".repeat(126));
    assert!(read(&long).unwrap_err().contains("atom 2"));
    assert_eq!(smarts::validate("C~C").unwrap(), 2);
}
