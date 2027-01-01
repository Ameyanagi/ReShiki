//! Append immutable Word add-in records without reserializing Office markup.
use super::{
    office_objects::{Xml, parse},
    office_record::NS,
};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap, HashSet};

const DOC: &str = "word/document.xml";
const RELS: &str = "word/_rels/document.xml.rels";
const TYPES: &str = "[Content_Types].xml";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const DS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/customXml";
const CONFLICT: &str = "Conflicting Word add-in record or content control";
const INVALID: &str = "Cannot safely update the Word add-in package";

pub(super) struct Update {
    pub(super) old_id: String,
    pub(super) new_id: String,
    pub(super) xml: Vec<u8>,
}

// Bound the search to the parsed root. A closing tag in a trailing comment
// must not move the insertion point outside the document element.
fn extend(root: Node<'_, '_>, children: &str) -> Result<Vec<u8>, String> {
    let input = root.document().input_text();
    let at = input
        .get(root.range())
        .and_then(|s| s.rfind("</"))
        .ok_or(INVALID)?;
    let mut text = input.to_owned();
    text.insert_str(root.range().start + at, children);
    Ok(text.into_bytes())
}

// Discovery already checked each control and encode_next validated its new ID.
// Edits use the same decoded XML representation as Xml until ZIP assembly.
pub(super) fn append(
    xml: &Xml,
    parts: &HashSet<String>,
    updates: Vec<Update>,
    edits: &mut HashMap<String, Vec<u8>>,
    added: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    if updates.is_empty() {
        return Ok(());
    }
    let rel_name = xml
        .keys()
        .find(|name| name.eq_ignore_ascii_case(RELS))
        .ok_or(INVALID)?;
    if edits.keys().chain(added.keys()).any(|name| {
        [DOC, RELS, TYPES]
            .iter()
            .any(|p| name.eq_ignore_ascii_case(p))
    }) {
        return Err(INVALID.into());
    }
    let mut ids = HashSet::new();
    let mut pending = HashMap::new();
    for u in &updates {
        if !ids.insert(u.new_id.as_str())
            || pending
                .insert(u.old_id.as_str(), Some(u.new_id.as_str()))
                .is_some()
        {
            return Err(CONFLICT.into());
        }
    }
    // Use each fresh UUID as the new datastore GUID too. An unrelated custom
    // XML store can have a GUID even when it has no ReShiki record.
    for (name, text) in xml {
        if text.contains(DS) || text.contains(NS) {
            let part = parse(xml, name)?;
            let root = part.root_element();
            if root.attribute((DS, "itemID")).is_some_and(|s| {
                ids.contains(s.trim_matches(['{', '}']).to_ascii_lowercase().as_str())
            }) || (root.has_tag_name((NS, "reshiki-object"))
                && root
                    .attribute("record-id")
                    .is_some_and(|id| ids.contains(id)))
            {
                return Err(CONFLICT.into());
            }
        }
    }

    let doc = parse(xml, DOC)?;
    let mut body = doc.input_text().to_owned();
    for tag in doc.descendants().filter(|n| n.has_tag_name((W, "tag"))) {
        let Some(val) = tag.attribute_node((W, "val")) else {
            continue;
        };
        let Some(old) = val.value().strip_prefix("reshiki:") else {
            continue;
        };
        if ids.contains(old) {
            return Err(CONFLICT.into());
        }
        let Some(change) = pending.get_mut(old) else {
            continue;
        };
        let new_id = change.take().ok_or(CONFLICT)?;
        let range = val.range_value();
        if !tag
            .parent_element()
            .is_some_and(|p| p.has_tag_name((W, "sdtPr")))
            || body.get(range.clone()) != Some(val.value())
            || old.len() != new_id.len()
        {
            return Err(INVALID.into());
        }
        // Fixed-length replacements keep all subsequent attribute offsets valid.
        body.replace_range(range, &format!("reshiki:{new_id}"));
    }
    if pending.values().any(Option::is_some) {
        return Err(CONFLICT.into());
    }

    let rels = parse(xml, rel_name)?;
    let types = parse(xml, TYPES)?;
    if !rels.root_element().has_tag_name((PKG, "Relationships"))
        || !types.root_element().has_tag_name((CT, "Types"))
    {
        return Err(INVALID.into());
    }
    let rels = rels.root_element();
    let types = types.root_element();
    let taken: HashSet<_> = rels.children().filter_map(|n| n.attribute("Id")).collect();
    // A manifest override or a dangling document relationship may reserve a
    // name that is absent from the ZIP. Compare OPC names without ASCII case.
    let reserved: HashSet<_> = parts
        .iter()
        .chain(added.keys())
        .chain(edits.keys())
        .map(String::as_str)
        .chain(types.children().filter_map(|n| n.attribute("PartName")))
        .chain(rels.children().filter_map(|n| n.attribute("Target")))
        .filter_map(|s| s.rsplit('/').next())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut fresh = BTreeMap::new();
    let mut new_rels = String::new();
    let mut new_types = String::new();
    let mut next = 0_usize;
    for update in updates {
        let (item, props, id) = loop {
            next += 1;
            let item = format!("item{next}.xml");
            let props = format!("itemProps{next}.xml");
            let id = format!("rId{next}");
            if !taken.contains(id.as_str())
                && !reserved.contains(&item)
                && !reserved.contains(&props.to_ascii_lowercase())
                && !reserved.contains(&format!("{item}.rels"))
            {
                break (item, props, id);
            }
        };
        let guid = update.new_id.to_ascii_uppercase();
        let properties = format!(
            r#"<ds:datastoreItem xmlns:ds="{DS}" ds:itemID="{{{guid}}}"><ds:schemaRefs><ds:schemaRef ds:uri="{NS}"/></ds:schemaRefs></ds:datastoreItem>"#
        );
        let relationships = format!(
            r#"<Relationships xmlns="{PKG}"><Relationship Id="rId1" Type="{R}/customXmlProps" Target="{props}"/></Relationships>"#
        );
        fresh.insert(format!("customXml/{item}"), update.xml);
        fresh.insert(format!("customXml/{props}"), properties.into_bytes());
        fresh.insert(
            format!("customXml/_rels/{item}.rels"),
            relationships.into_bytes(),
        );
        new_rels.push_str(&format!(r#"<Relationship xmlns="{PKG}" Id="{id}" Type="{R}/customXml" Target="../customXml/{item}"/>"#));
        for (file, mime) in [
            (item, "application/xml"),
            (
                props,
                "application/vnd.openxmlformats-officedocument.customXmlProperties+xml",
            ),
            (
                format!("_rels/item{next}.xml.rels"),
                "application/vnd.openxmlformats-package.relationships+xml",
            ),
        ] {
            let ext = file.rsplit('.').next().ok_or(INVALID)?;
            if !types.children().any(|node| {
                node.has_tag_name((CT, "Default"))
                    && node
                        .attribute("Extension")
                        .is_some_and(|v| v.eq_ignore_ascii_case(ext))
                    && node
                        .attribute("ContentType")
                        .is_some_and(|v| v.eq_ignore_ascii_case(mime))
            }) {
                new_types.push_str(&format!(
                    r#"<Override xmlns="{CT}" PartName="/customXml/{file}" ContentType="{mime}"/>"#
                ));
            }
        }
    }
    let links = extend(rels, &new_rels)?;
    let manifest = extend(types, &new_types)?;
    edits.insert(DOC.into(), body.into_bytes());
    edits.insert(rel_name.clone(), links);
    edits.insert(TYPES.into(), manifest);
    added.extend(fresh);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "661c7854-7aac-4c51-8e76-46f3fcfe4341";
    const NEW: &str = "842cf544-1859-4dad-803c-334101d37ced";

    fn fixture() -> Xml {
        Xml::from([
            (
                DOC.into(),
                format!(
                    "\u{feff}<?xml version='1.0' encoding='UTF-16'?><x:document xmlns:x='{W}'><x:body><x:sdt><x:sdtPr><x:tag x:val = 'reshiki:{OLD}'/></x:sdtPr><x:sdtContent/></x:sdt><x:p><x:r><x:t>\u{5408}\u{6210} \u{1f604} reshiki:{OLD}</x:t></x:r></x:p></x:body></x:document>"
                ),
            ),
            (
                RELS.into(),
                format!(
                    r#"<p:Relationships xmlns:p="{PKG}"><p:Relationship Id="rId1" Type="{R}/customXml" Target="../customXml/item3.xml"/></p:Relationships><!-- </p:Relationships> -->"#
                ),
            ),
            (
                TYPES.into(),
                format!(
                    r#"<t:Types xmlns:t="{CT}"><t:Override PartName="/customXml/itemProps4.xml" ContentType="application/xml"/></t:Types>"#
                ),
            ),
        ])
    }

    fn update() -> Update {
        Update {
            old_id: OLD.into(),
            new_id: NEW.into(),
            xml: b"<record/>".to_vec(),
        }
    }

    #[test]
    fn word_append_only_changes_the_selected_tag_and_avoids_occupied_names() -> Result<(), String> {
        let xml = fixture();
        let parts = HashSet::from(["CUSTOMXML/_RELS/ITEM2.XML.RELS".to_string()]);
        let mut edits = HashMap::new();
        let mut added = BTreeMap::new();
        append(&xml, &parts, vec![update()], &mut edits, &mut added)?;
        assert_eq!(edits.len(), 3);
        assert_eq!(edits[DOC], xml[DOC].replacen(OLD, NEW, 1).as_bytes());
        assert_eq!(added.len(), 3);
        assert_eq!(added["customXml/item5.xml"], b"<record/>");
        let edited: Xml = edits
            .into_iter()
            .chain(added)
            .map(|(k, v)| (k, String::from_utf8(v).unwrap()))
            .collect();
        let links = parse(&edited, RELS)?;
        let rel = links
            .descendants()
            .find(|n| n.attribute("Id") == Some("rId5"))
            .unwrap();
        assert!(rel.has_tag_name((PKG, "Relationship")));
        assert_eq!(rel.attribute("Target"), Some("../customXml/item5.xml"));
        assert!(edited[RELS].ends_with("<!-- </p:Relationships> -->"));
        let props = parse(&edited, "customXml/itemProps5.xml")?;
        assert_eq!(
            props.root_element().attribute((DS, "itemID")),
            Some("{842CF544-1859-4DAD-803C-334101D37CED}")
        );
        assert!(
            parse(&edited, TYPES)?
                .descendants()
                .any(|n| n.has_tag_name((CT, "Override"))
                    && n.attribute("PartName") == Some("/customXml/itemProps5.xml"))
        );
        Ok(())
    }

    #[test]
    fn word_append_rejects_duplicate_or_missing_targets_and_datastore_collisions() {
        for bad in [
            vec![update(), update()],
            vec![Update {
                old_id: NEW.into(),
                ..update()
            }],
        ] {
            assert!(
                append(
                    &fixture(),
                    &HashSet::new(),
                    bad,
                    &mut HashMap::new(),
                    &mut BTreeMap::new()
                )
                .is_err()
            );
        }
        let mut xml = fixture();
        xml.insert(
            "customXml/itemProps1.xml".into(),
            format!(r#"<ds:datastoreItem xmlns:ds="{DS}" ds:itemID="{{{NEW}}}"/>"#),
        );
        let mut edits = HashMap::new();
        let mut added = BTreeMap::new();
        assert!(
            append(
                &xml,
                &HashSet::new(),
                vec![update()],
                &mut edits,
                &mut added
            )
            .is_err()
        );
        assert!(edits.is_empty() && added.is_empty());
    }
}
