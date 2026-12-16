//! Resolve existing OLE placements without following external links or modifying XML.
//! Both a relationship and every use of its owner-local ID must belong to a
//! supported placement before the caller can replace a storage or preview.
use roxmltree::{Document, Node};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};

const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const V: &str = "urn:schemas-microsoft-com:vml";
const O: &str = "urn:schemas-microsoft-com:office:office";
const PROG_ID: &str = "ReShiki.EmbeddedDrawing.1";

#[derive(Debug, PartialEq, Eq)]
pub(super) struct EmbeddedDrawing {
    pub(super) owner: String,
    pub(super) storage: String,
    pub(super) previews: Vec<String>,
}

struct Rel {
    kind: String,
    target: Option<String>,
    references: Cell<usize>,
    accepted: Cell<usize>,
}

type Links = HashMap<String, HashMap<String, Rel>>;
type Xml = BTreeMap<String, Vec<u8>>;

pub(super) fn parse<'a>(xml: &'a Xml, name: &str) -> Result<Document<'a>, String> {
    let data = xml
        .get(name)
        .ok_or_else(|| format!("Missing Office XML part {name}"))?;
    let text = std::str::from_utf8(data).map_err(|_| format!("Expected UTF-8 XML in {name}"))?;
    Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
        },
    )
    .map_err(|err| format!("Invalid Office XML in {name}: {err}"))
}

fn unique<T>(mut iter: impl Iterator<Item = T>) -> Result<Option<T>, &'static str> {
    let first = iter.next();
    if iter.next().is_some() {
        return Err("Ambiguous Office drawing or preview");
    }
    Ok(first)
}

fn one<T>(iter: impl Iterator<Item = T>) -> Option<T> {
    unique(iter).ok().flatten()
}

// OPC part names use URI paths relative to the source part, never OS paths.
fn path(owner: &str, target: &str) -> Option<String> {
    if target.contains(['\\', ':', '?', '#', '%']) || target.starts_with("//") {
        return None;
    }
    let mut names = Vec::new();
    if !target.starts_with('/')
        && let Some((parent, _)) = owner.rsplit_once('/')
    {
        names.extend(parent.split('/'));
    }
    for segment in target.trim_start_matches('/').split('/') {
        match segment {
            "" => return None,
            "." => (),
            ".." => {
                names.pop()?;
            }
            name => names.push(name),
        }
    }
    Some(names.join("/"))
}

fn relationships(xml: &Xml, parts: &HashSet<String>) -> Result<Links, String> {
    // OPC compares part names without ASCII case. Keep the actual ZIP spelling
    // for both reads and replacements, and refuse two equivalent entries.
    let inventory: HashMap<_, _> = parts.iter().map(|p| (p.to_ascii_lowercase(), p)).collect();
    if inventory.len() != parts.len() {
        return Err("Ambiguous case-equivalent Office part names".into());
    }
    let mut links = Links::new();
    for name in xml.keys() {
        let lower = name.to_ascii_lowercase();
        let Some(base) = lower.strip_suffix(".rels") else {
            continue;
        };
        let (dir, file) = base
            .rsplit_once("_rels/")
            .filter(|(dir, file)| (dir.is_empty() || dir.ends_with('/')) && !file.contains('/'))
            .ok_or_else(|| format!("Invalid relationship part {name}"))?;
        let key = format!("{dir}{file}");
        let owner = inventory.get(&key).copied().unwrap_or(&key);
        let rels = links.entry(owner.clone()).or_default();
        let doc = parse(xml, name)?;
        if !doc.root_element().has_tag_name((PKG, "Relationships")) {
            return Err(format!("Invalid relationships in {name}"));
        }
        for node in doc.root_element().children().filter(Node::is_element) {
            let id = node.attribute("Id").unwrap_or("");
            if !node.has_tag_name((PKG, "Relationship")) || id.is_empty() || rels.contains_key(id) {
                return Err(format!("Invalid or duplicate relationship {id} in {name}"));
            }
            let relation = node.attribute("Type").unwrap_or("");
            if relation
                .to_ascii_lowercase()
                .contains("/digital-signature/")
            {
                return Err("Signed Office documents cannot be renumbered".into());
            }
            let kind = relation
                .strip_prefix(R)
                .and_then(|s| s.strip_prefix('/'))
                .unwrap_or("");
            let target = if matches!(node.attribute("TargetMode"), None | Some("Internal")) {
                let target = node.attribute("Target").and_then(|t| path(owner, t));
                if target.is_none() && matches!(kind, "image" | "oleObject" | "vmlDrawing") {
                    return Err(format!("Unsupported {kind} target in {name}"));
                }
                target.and_then(|t| inventory.get(&t.to_ascii_lowercase()).copied().cloned())
            } else {
                None
            };
            rels.insert(
                id.into(),
                Rel {
                    kind: kind.into(),
                    target,
                    references: Cell::default(),
                    accepted: Cell::default(),
                },
            );
        }
    }
    Ok(links)
}

fn resolve<'a>(
    links: &'a Links,
    owner: &str,
    id: Option<&str>,
    kind: &str,
) -> Result<&'a str, String> {
    let id = id.unwrap_or("");
    let rel = links
        .get(owner)
        .and_then(|rels| rels.get(id))
        .filter(|r| r.kind == kind)
        .ok_or_else(|| {
            format!("Missing, external or invalid {kind} relationship {id} in {owner}")
        })?;
    let target = rel
        .target
        .as_deref()
        .ok_or_else(|| format!("Missing or external {kind} target in {owner}"))?;
    rel.accepted.set(rel.accepted.get() + 1);
    Ok(target)
}

// Use published slide and sheet order. For Word, visit each story only once,
// even when multiple sections point to the same header or footer.
fn order<'a>(xml: &Xml, links: &'a Links) -> Result<Vec<&'a str>, String> {
    let main = one(links
        .get("")
        .into_iter()
        .flat_map(|m| m.values())
        .filter(|r| r.kind == "officeDocument"))
    .and_then(|r| r.target.as_deref())
    .ok_or("Missing or ambiguous Office document relationship")?;
    let doc = parse(xml, main)?;
    let root = doc.root_element();
    if root.has_tag_name((W, "document")) {
        let mut stories: Vec<_> = links
            .get(main)
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(|rel| {
                let index = ["header", "footer", "footnotes", "endnotes"]
                    .iter()
                    .position(|&kind| kind == rel.kind)?;
                Some((index, rel.target.as_deref()?))
            })
            .collect();
        stories.sort_unstable();
        return Ok(std::iter::once(main)
            .chain(stories.into_iter().map(|(_, path)| path))
            .collect());
    }
    let (list, item, kind) = if root.has_tag_name((P, "presentation")) {
        ((P, "sldIdLst"), (P, "sldId"), "slide")
    } else if root.has_tag_name((X, "workbook")) {
        ((X, "sheets"), (X, "sheet"), "worksheet")
    } else {
        return Err("Unsupported Office document type".into());
    };
    let mut owners = Vec::new();
    for node in root
        .children()
        .filter(|n| n.has_tag_name(list))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name(item))
    {
        let id = node.attribute((R, "id"));
        if item.0 == X
            && links
                .get(main)
                .and_then(|m| m.get(id?))
                .is_some_and(|r| r.kind == "chartsheet")
        {
            continue;
        }
        owners.push(resolve(links, main, id, kind)?);
    }
    Ok(owners)
}

fn reshiki(node: Node<'_, '_>) -> bool {
    node.attributes().any(|a| {
        a.namespace().is_none()
            && a.name().eq_ignore_ascii_case("progid")
            && a.value().eq_ignore_ascii_case(PROG_ID)
    })
}

fn vml_image<'a>(
    links: &'a Links,
    owner: &str,
    parent: Node<'_, '_>,
    shape: &str,
) -> Result<&'a str, String> {
    let word = parent.has_tag_name((W, "object"));
    let image = one(parent.descendants().filter(|n| {
        n.has_tag_name((V, "shape"))
            && if word {
                n.parent() == Some(parent) && n.attribute("id") == Some(shape)
            } else {
                n.attribute("id") == Some(shape) || n.attribute((O, "spid")) == Some(shape)
            }
    }))
    .and_then(|n| one(n.children().filter(|c| c.has_tag_name((V, "imagedata")))))
    .filter(|n| !n.has_attribute("src"))
    .ok_or_else(|| format!("Missing or ambiguous ReShiki preview for {shape} in {owner}"))?;
    let id = one([image.attribute((R, "id")), image.attribute((O, "relid"))]
        .into_iter()
        .flatten());
    resolve(links, owner, id, "image")
}

fn placement(
    links: &Links,
    owner: &str,
    node: Node<'_, '_>,
    vml: Option<(&str, Node<'_, '_>)>,
    foreign_shapes: &HashSet<String>,
) -> Result<EmbeddedDrawing, String> {
    let unsupported = || format!("Unsupported or ambiguous ReShiki object in {owner}");
    let mut out = EmbeddedDrawing {
        owner: owner.into(),
        storage: String::new(),
        previews: Vec::new(),
    };
    let mut add = |path: &str| {
        if !out.previews.iter().any(|p| p == path) {
            out.previews.push(path.into());
        }
    };
    let mut key: Option<String> = None;

    // AlternateContent describes one placement. Never pair two independent
    // objects by storage alone, since a package can reuse an embedding.
    let mut variants = vec![node];
    if let Some(alt) = node
        .ancestors()
        .find(|n| n.has_tag_name((MC, "AlternateContent")))
    {
        variants.clear();
        for branch in alt.children().filter(Node::is_element) {
            if !branch.has_tag_name((MC, "Choice")) && !branch.has_tag_name((MC, "Fallback")) {
                return Err(unsupported());
            }
            let variant = one(branch
                .descendants()
                .filter(|n| n.tag_name() == node.tag_name()))
            .filter(|n| reshiki(*n))
            .ok_or_else(unsupported)?;
            variants.push(variant);
        }
    }
    for object in variants {
        let storage = resolve(links, owner, object.attribute((R, "id")), "oleObject")?;
        if !out.storage.is_empty() && out.storage != storage {
            return Err(unsupported());
        }
        out.storage = storage.into();
        if object.has_tag_name((O, "OLEObject")) {
            let parent = object
                .parent_element()
                .filter(|p| p.has_tag_name((W, "object")))
                .ok_or_else(unsupported)?;
            if object.attribute("Type") != Some("Embed")
                || object
                    .attribute("DrawAspect")
                    .is_some_and(|v| v != "Content")
                || parent
                    .children()
                    .filter(|n| n.has_tag_name((O, "OLEObject")))
                    .count()
                    != 1
            {
                return Err(unsupported());
            }
            let id = object
                .attribute("ShapeID")
                .filter(|s| !s.is_empty())
                .ok_or_else(unsupported)?;
            add(vml_image(links, owner, parent, id)?);
            continue;
        }
        let shape = if object.has_tag_name((X, "oleObject")) {
            if object.has_attribute("link")
                || object
                    .attribute("dvAspect")
                    .is_some_and(|v| v != "DVASPECT_CONTENT")
            {
                return Err(unsupported());
            }
            let shape = object
                .attribute("shapeId")
                .and_then(|id| id.parse::<u32>().ok())
                .ok_or_else(unsupported)?;
            if let Some(props) = unique(object.children().filter(Node::is_element))? {
                if !props.has_tag_name((X, "objectPr")) {
                    return Err(unsupported());
                }
                add(resolve(links, owner, props.attribute((R, "id")), "image")?);
            }
            format!("_x0000_s{shape}")
        } else if object.has_tag_name((P, "oleObj")) {
            if !object.children().any(|n| n.has_tag_name((P, "embed")))
                || object.children().any(|n| n.has_tag_name((P, "link")))
                || !matches!(object.attribute("showAsIcon"), None | Some("0" | "false"))
            {
                return Err(unsupported());
            }
            if let Some(pic) = unique(object.children().filter(|n| n.has_tag_name((P, "pic"))))? {
                let blip = one(pic.descendants().filter(|n| n.has_tag_name((A, "blip"))))
                    .filter(|n| {
                        !n.has_attribute((R, "link"))
                            && !n
                                .descendants()
                                .skip(1)
                                .any(|d| d.has_attribute((R, "embed")))
                    })
                    .ok_or_else(unsupported)?;
                add(resolve(
                    links,
                    owner,
                    blip.attribute((R, "embed")),
                    "image",
                )?);
            }
            object.attribute("spid").unwrap_or("").to_owned()
        } else {
            return Err(unsupported());
        };
        if !shape.is_empty() {
            if key.as_ref().is_some_and(|old| old != &shape) {
                return Err(unsupported());
            }
            key = Some(shape);
        }
    }
    if let (Some(shape), Some((name, root))) = (key, vml) {
        if foreign_shapes.contains(&shape) {
            return Err(unsupported());
        }
        add(vml_image(links, name, root, &shape)?);
    }
    if out.previews.is_empty() || out.previews.contains(&out.storage) {
        return Err(unsupported());
    }
    Ok(out)
}

pub(super) fn objects(
    xml: &BTreeMap<String, Vec<u8>>,
    parts: &HashSet<String>,
) -> Result<Vec<EmbeddedDrawing>, String> {
    let links = relationships(xml, parts)?;
    let order = order(xml, &links)?;
    let ranks: HashMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(i, &name)| (name, i))
        .collect();
    let mut out = Vec::new();
    let mut legacy_parts = HashSet::new();
    for name in xml
        .keys()
        .filter(|name| !name.to_ascii_lowercase().ends_with(".rels"))
    {
        let doc = parse(xml, name)?;
        let root = doc.root_element();
        let rels = links.get(name);
        let mut candidates = Vec::new();
        let mut foreign_shapes = HashSet::new();
        for n in root.descendants().filter(Node::is_element) {
            for attr in n.attributes() {
                if (attr.namespace() == Some(R)
                    || (attr.namespace() == Some(O) && attr.name() == "relid"))
                    && let Some(rel) = rels.and_then(|m| m.get(attr.value()))
                {
                    rel.references.set(rel.references.get() + 1);
                }
            }
            if reshiki(n) {
                // Keep counting all references above. Word retains the old
                // drawing under tracked deletions and moves, but only the
                // current placement should take a number. If both share
                // media, the shared-part check below still blocks writing.
                if n.ancestors()
                    .any(|a| a.has_tag_name((W, "del")) || a.has_tag_name((W, "moveFrom")))
                {
                    continue;
                }
                candidates.push(n);
            } else if n.has_tag_name((X, "oleObject"))
                && let Some(id) = n.attribute("shapeId")
            {
                foreign_shapes.insert(format!("_x0000_s{id}"));
            } else if n.has_tag_name((P, "oleObj"))
                && let Some(id) = n.attribute("spid")
            {
                foreign_shapes.insert(id.to_owned());
            }
        }
        if candidates.is_empty() {
            continue;
        }
        if !ranks.contains_key(name.as_str()) {
            return Err(format!("Unsupported ReShiki object location in {name}"));
        }
        let vml_name = if root.has_tag_name((X, "worksheet")) {
            unique(
                root.children()
                    .filter(|n| n.has_tag_name((X, "legacyDrawing"))),
            )?
            .map(|n| resolve(&links, name, n.attribute((R, "id")), "vmlDrawing"))
            .transpose()?
        } else if root.has_tag_name((P, "sld")) {
            // A slide's VML part is an implicit relationship.
            unique(
                rels.into_iter()
                    .flat_map(|m| m.iter())
                    .filter(|(_, r)| r.kind == "vmlDrawing"),
            )?
            .map(|(id, _)| resolve(&links, name, Some(id), "vmlDrawing"))
            .transpose()?
        } else {
            None
        };
        let vml_doc = vml_name.map(|v| parse(xml, v)).transpose()?;
        if let Some(v) = vml_name {
            legacy_parts.insert(v);
        }
        let vml = vml_name.zip(vml_doc.as_ref().map(Document::root_element));
        let mut groups = HashSet::new();
        for node in candidates {
            let supported = match root.tag_name().namespace() {
                Some(W) => node.has_tag_name((O, "OLEObject")),
                Some(P) => root.has_tag_name((P, "sld")) && node.has_tag_name((P, "oleObj")),
                Some(X) => {
                    root.has_tag_name((X, "worksheet")) && node.has_tag_name((X, "oleObject"))
                }
                _ => false,
            };
            if !supported {
                return Err(format!("Unsupported ReShiki object in {name}"));
            }
            if let Some(alt) = node
                .ancestors()
                .find(|n| n.has_tag_name((MC, "AlternateContent")))
                && !groups.insert(alt.id())
            {
                continue;
            }
            out.push(placement(&links, name, node, vml, &foreign_shapes)?);
        }
    }
    let targets: HashSet<_> = out
        .iter()
        .flat_map(|obj| std::iter::once(&obj.storage).chain(&obj.previews))
        .collect();
    for rel in links.values().flat_map(|m| m.values()) {
        let Some(target) = &rel.target else {
            continue;
        };
        if (targets.contains(target)
            && (!matches!(rel.kind.as_str(), "image" | "oleObject")
                || rel.accepted.get() == 0
                || rel.accepted.get() != rel.references.get()))
            || (legacy_parts.contains(target.as_str())
                && (rel.accepted.get() != 1 || rel.references.get() > 1))
        {
            return Err(format!("Cannot replace shared Office content at {target}"));
        }
    }
    out.sort_by_key(|obj| ranks.get(obj.owner.as_str()).copied());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rels(rows: &[(&str, &str, &str)]) -> Vec<u8> {
        let mut body = format!(r#"<Relationships xmlns="{PKG}">"#);
        for &(id, kind, target) in rows {
            body.push_str(&format!(
                r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#
            ));
        }
        format!("{body}</Relationships>").into_bytes()
    }

    fn part(root: &str, content: &str) -> Vec<u8> {
        format!(r#"<{root} xmlns:w="{W}" xmlns:o="{O}" xmlns:v="{V}" xmlns:r="{R}" xmlns:x="{X}" xmlns:p="{P}" xmlns:a="{A}" xmlns:mc="{MC}">{content}</{root}>"#).into_bytes()
    }

    fn read(xml: &Xml, files: &[&str]) -> Result<Vec<EmbeddedDrawing>, String> {
        let parts = xml
            .keys()
            .cloned()
            .chain(files.iter().map(|s| s.to_string()))
            .collect();
        objects(xml, &parts)
    }

    const WORD: &str = r#"<w:object><v:shape id="_x0000_i1025"><v:imagedata r:id="pic"/></v:shape><o:OLEObject Type="Embed" ProgID="ReShiki.EmbeddedDrawing.1" ShapeID="_x0000_i1025" DrawAspect="Content" r:id="ole"/></w:object>"#;
    const FILES: &[&str] = &["word/media/a.emf", "word/embeddings/a.bin"];

    fn word(body: &str) -> Xml {
        Xml::from([
            (
                "_rels/.rels".into(),
                rels(&[("main", "officeDocument", "word/document.xml")]),
            ),
            ("word/document.xml".into(), part("w:document", body)),
            (
                "word/_rels/document.xml.rels".into(),
                rels(&[
                    ("ole", "oleObject", "embeddings/a.bin"),
                    ("pic", "image", "./media/a.emf"),
                ]),
            ),
        ])
    }

    #[test]
    fn word_skips_tracked_deletions_and_only_counts_the_destination_of_a_move() {
        for (old, new) in [("del", "ins"), ("moveFrom", "moveTo")] {
            let historical = format!("<w:{old}><w:r>{WORD}</w:r></w:{old}>");
            let current = format!("<w:{new}><w:r>{WORD}</w:r></w:{new}>");
            assert!(read(&word(&historical), FILES).unwrap().is_empty());
            assert_eq!(read(&word(&current), FILES).unwrap().len(), 1);

            let shared = read(&word(&format!("{historical}{current}")), FILES).unwrap_err();
            assert!(shared.contains("shared Office content"), "{shared}");

            let current = current
                .replace("r:id=\"pic\"", "r:id=\"livePic\"")
                .replace("r:id=\"ole\"", "r:id=\"liveObj\"")
                .replace("i1025", "i1026");
            let mut xml = word(&format!(
                "<w:body><w:p>{historical}{current}</w:p></w:body>"
            ));
            xml.insert(
                "word/_rels/document.xml.rels".into(),
                rels(&[
                    ("ole", "oleObject", "embeddings/a.bin"),
                    ("pic", "image", "media/a.emf"),
                    ("liveObj", "oleObject", "embeddings/b.bin"),
                    ("livePic", "image", "media/b.emf"),
                ]),
            );
            let live = read(
                &xml,
                &[
                    "word/embeddings/a.bin",
                    "word/media/a.emf",
                    "word/embeddings/b.bin",
                    "word/media/b.emf",
                ],
            )
            .unwrap();
            assert_eq!(live.len(), 1);
            assert_eq!(live[0].storage, "word/embeddings/b.bin");
        }
    }

    #[test]
    fn word_uses_shape_and_owner_local_ids_and_visits_headers_after_the_body() {
        let mut xml = word(&format!(
            r#"<w:body><w:object><o:OLEObject ProgID="Unrelated" r:id="other"/></w:object>{WORD}{WORD}</w:body>"#
        ));
        xml.insert(
            "word/_rels/document.xml.rels".into(),
            rels(&[
                ("ole", "oleObject", "embeddings/a.bin"),
                ("pic", "image", "/word/media/a.emf"),
                ("hdr", "header", "header1.xml"),
            ]),
        );
        xml.insert("word/header1.xml".into(), part("w:hdr", WORD));
        xml.insert(
            "word/_rels/header1.xml.rels".into(),
            rels(&[
                ("ole", "oleObject", "embeddings/b.bin"),
                ("pic", "image", "media/b.emf"),
            ]),
        );
        let drawings = read(
            &xml,
            &[
                FILES[0],
                FILES[1],
                "word/embeddings/b.bin",
                "word/media/b.emf",
            ],
        )
        .unwrap();
        assert_eq!(drawings.len(), 3);
        assert_eq!(drawings[0], drawings[1]);
        assert_eq!(drawings[0].owner, "word/document.xml");
        assert_eq!(drawings[0].previews, [FILES[0]]);
        assert_eq!(drawings[2].storage, "word/embeddings/b.bin");
        assert_eq!(drawings[2].previews, ["word/media/b.emf"]);
    }

    #[test]
    fn reject_unpaired_linked_missing_or_aliased_images() {
        for bad in [
            WORD.replace("ShapeID=", "OtherID="),
            WORD.replace("Embed\"", "Link\""),
            WORD.replace("Content", "Icon"),
            format!(r#"{WORD}<a:blip r:embed="pic"/>"#),
            format!("{WORD}{}", WORD.replace(PROG_ID, "Other.Drawing")),
            WORD.replace("v:shape id=", "v:shape o:spid="),
        ] {
            assert!(read(&word(&bad), FILES).is_err(), "{bad}");
        }
        assert!(read(&word(WORD), &[FILES[1]]).is_err());
        for target in [
            "../../word/media/a.emf",
            "https://example.org/a.emf",
            "media/a.emf\" TargetMode=\"External",
        ] {
            let mut xml = word(WORD);
            xml.insert(
                "word/_rels/document.xml.rels".into(),
                rels(&[
                    ("ole", "oleObject", "embeddings/a.bin"),
                    ("pic", "image", target),
                ]),
            );
            assert!(read(&xml, FILES).is_err(), "{target}");
        }
        let mut xml = word(WORD);
        xml.insert(
            "word/_rels/header1.xml.rels".into(),
            rels(&[("other", "image", "../WORD/Media/A.EMF")]),
        );
        assert!(read(&xml, FILES).unwrap_err().contains("shared"));
        assert!(
            read(&word(&WORD.replace(PROG_ID, "Other.Drawing")), FILES)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn resolve_zip_spelling_and_reject_case_equivalent_duplicates() {
        let xml = word(WORD);
        let drawings = read(&xml, &["word/Media/A.emf", FILES[1]]).unwrap();
        assert_eq!(drawings[0].previews, ["word/Media/A.emf"]);
        assert!(read(&xml, &["word/Media/A.emf", FILES[0], FILES[1]]).is_err());
    }

    #[test]
    fn excel_uses_sheet_order_and_updates_both_vml_and_object_properties() {
        let mut xml = Xml::from([
            (
                "_rels/.rels".into(),
                rels(&[("main", "officeDocument", "xl/workbook.xml")]),
            ),
            (
                "xl/workbook.xml".into(),
                part(
                    "x:workbook",
                    r#"<x:sheets><x:sheet r:id="z"/><x:sheet r:id="a"/></x:sheets>"#,
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels".into(),
                rels(&[
                    ("a", "worksheet", "worksheets/sheet1.xml"),
                    ("z", "worksheet", "worksheets/sheet2.xml"),
                ]),
            ),
        ]);
        let shape = format!(r#"<x:oleObject progId="{PROG_ID}" shapeId="1025" r:id="o""#);
        for i in 1..=2 {
            xml.insert(format!("xl/worksheets/sheet{i}.xml"),part("x:worksheet",&format!(r#"<x:legacyDrawing r:id="v"/><x:oleObjects><mc:AlternateContent><mc:Choice Requires="x">{shape}><x:objectPr r:id="p"/></x:oleObject></mc:Choice><mc:Fallback>{shape}/></mc:Fallback></mc:AlternateContent></x:oleObjects>"#)));
            xml.insert(
                format!("xl/worksheets/_rels/sheet{i}.xml.rels"),
                rels(&[
                    ("o", "oleObject", "../embeddings/a.bin"),
                    ("p", "image", "../media/modern.emf"),
                    ("v", "vmlDrawing", &format!("../drawings/vml{i}.vml")),
                ]),
            );
            xml.insert(format!("xl/drawings/vml{i}.vml"),part("xml",r#"<v:shape id="Picture 1" o:spid="_x0000_s1025"><v:imagedata o:relid="rId1"/></v:shape>"#));
            xml.insert(
                format!("xl/drawings/_rels/vml{i}.vml.rels"),
                rels(&[("rId1", "image", "../media/legacy.emf")]),
            );
        }
        let files = [
            "xl/embeddings/a.bin",
            "xl/media/modern.emf",
            "xl/media/legacy.emf",
        ];
        let result = read(&xml, &files).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].owner, "xl/worksheets/sheet2.xml");
        assert_eq!(result[0].previews, files[1..]);
        xml.remove("xl/drawings/vml2.vml");
        assert!(read(&xml, &files).is_err());
    }

    #[test]
    fn powerpoint_slide_order_and_conflicting_choice_fallback() {
        let mut xml = Xml::from([
            (
                "_rels/.rels".into(),
                rels(&[("main", "officeDocument", "ppt/presentation.xml")]),
            ),
            (
                "ppt/presentation.xml".into(),
                part(
                    "p:presentation",
                    r#"<p:sldIdLst><p:sldId r:id="r2"/><p:sldId r:id="r1"/></p:sldIdLst>"#,
                ),
            ),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels(&[
                    ("r1", "slide", "slides/slide1.xml"),
                    ("r2", "slide", "slides/slide2.xml"),
                ]),
            ),
        ]);
        let ole = format!(
            r#"<p:oleObj progId="{PROG_ID}" r:id="obj"><p:embed/><p:pic><p:blipFill><a:blip r:embed="p"/></p:blipFill></p:pic></p:oleObj>"#
        );
        for i in 1..=2 {
            xml.insert(format!("ppt/slides/slide{i}.xml"), part("p:sld", &ole));
            xml.insert(
                format!("ppt/slides/_rels/slide{i}.xml.rels"),
                rels(&[
                    ("obj", "oleObject", &format!("../embeddings/o{i}.bin")),
                    ("p", "image", "../media/p.emf"),
                ]),
            );
        }
        let files = [
            "ppt/embeddings/o1.bin",
            "ppt/embeddings/o2.bin",
            "ppt/media/p.emf",
        ];
        let result = read(&xml, &files).unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].storage, files[1]);
        assert_eq!(result[1].previews, [files[2]]);
        xml.insert("ppt/slides/slide2.xml".into(),part("p:sld",&format!("<mc:AlternateContent><mc:Choice>{ole}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>",ole.replace("\"obj\"","\"other\""))));
        xml.insert(
            "ppt/slides/_rels/slide2.xml.rels".into(),
            rels(&[
                ("obj", "oleObject", "../embeddings/o2.bin"),
                ("other", "oleObject", "../embeddings/o1.bin"),
                ("p", "image", "../media/p.emf"),
            ]),
        );
        assert!(read(&xml, &files).is_err());
    }

    #[test]
    fn powerpoint_vml_choice_and_fallback_have_one_placement_and_two_previews() {
        let pair = format!(
            r#"<mc:AlternateContent>
          <mc:Choice Requires="v"><p:oleObj progId="{PROG_ID}" r:id="obj" spid="_x0000_s1025"><p:embed/></p:oleObj></mc:Choice>
          <mc:Fallback><p:oleObj progId="{PROG_ID}" r:id="obj"><p:embed/><p:pic><p:blipFill><a:blip r:embed="img"/></p:blipFill></p:pic></p:oleObj></mc:Fallback>
        </mc:AlternateContent>"#
        );
        let mut xml = Xml::from([
            (
                "_rels/.rels".into(),
                rels(&[("main", "officeDocument", "ppt/presentation.xml")]),
            ),
            (
                "ppt/presentation.xml".into(),
                part(
                    "p:presentation",
                    r#"<p:sldIdLst><p:sldId r:id="r1"/></p:sldIdLst>"#,
                ),
            ),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels(&[("r1", "slide", "slides/slide1.xml")]),
            ),
            ("ppt/slides/slide1.xml".into(), part("p:sld", &pair)),
            (
                "ppt/slides/_rels/slide1.xml.rels".into(),
                rels(&[
                    ("obj", "oleObject", "../embeddings/o.bin"),
                    ("img", "image", "../media/a.emf"),
                    ("v", "vmlDrawing", "../drawings/x.vml"),
                ]),
            ),
            (
                "ppt/drawings/x.vml".into(),
                part(
                    "xml",
                    r#"<v:shape id="_x0000_s1025"><v:imagedata r:id="vpic"/></v:shape>"#,
                ),
            ),
            (
                "ppt/drawings/_rels/x.vml.rels".into(),
                rels(&[("vpic", "image", "../media/b.emf")]),
            ),
        ]);
        let files = ["ppt/embeddings/o.bin", "ppt/media/a.emf", "ppt/media/b.emf"];
        let result = read(&xml, &files).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].previews, files[1..]);
        xml.insert(
            "ppt/slides/slide1.xml".into(),
            part(
                "p:sld",
                &format!(r#"{pair}<p:oleObj progId="Other" spid="_x0000_s1025" r:id="other"/>"#),
            ),
        );
        assert!(read(&xml, &files).is_err());
    }
}
