//! Resolve existing OLE and picture placements without following external links or modifying XML.
//! Both a relationship and every use of its owner-local ID must belong to a
//! supported placement before the caller can replace a storage or preview.
use super::office_record::{valid_control_id, valid_id};
use roxmltree::{Document, Node};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WORD_DOC: &str = "word/document.xml";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const X: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const A14: &str = "http://schemas.microsoft.com/office/drawing/2010/main";
const SVG: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";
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

/// Picture paths are candidates only. The caller must verify the embedded
/// drawing and regenerate both representations of an SVG picture together.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Placement {
    Ole(EmbeddedDrawing),
    Word {
        image: String,
        record_id: String,
        control_id: i64,
    },
    // Another use prevents replacing this part. Only a native drawing
    // warrants a warning; the package reader checks the bytes.
    Protected(String),
    Picture {
        image: String,
        fallback: Option<String>,
        shared: bool,
    },
}

struct Rel {
    kind: String,
    target: Option<String>,
    references: Cell<usize>,
    accepted: Cell<usize>,
}

type Links = HashMap<String, HashMap<String, Rel>>;
pub(super) type Xml = BTreeMap<String, String>;

pub(super) fn parse<'a>(xml: &'a Xml, name: &str) -> Result<Document<'a>, String> {
    let text = xml
        .get(name)
        .ok_or_else(|| format!("Missing Office XML part {name}"))?;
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
fn order<'a>(
    xml: &Xml,
    links: &'a Links,
    hidden: &mut HashSet<&'a str>,
) -> Result<Vec<&'a str>, String> {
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
        let owner = resolve(links, main, id, kind)?;
        if item.0 == X && matches!(node.attribute("state"), Some("hidden" | "veryHidden")) {
            hidden.insert(owner);
        }
        owners.push(owner);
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

// Looking at foreign pictures must never mark a reference as accepted for OLE.
fn internal<'a>(links: &'a Links, owner: &str, id: Option<&str>, kind: &str) -> Option<&'a str> {
    let rel = links.get(owner)?.get(id?)?;
    if rel.kind == kind {
        rel.target.as_deref()
    } else {
        None
    }
}

fn picture<'a>(
    links: &'a Links,
    owner: &str,
    node: Node<'_, '_>,
) -> Option<(&'a str, Option<&'a str>)> {
    let ns = node.tag_name().namespace()?;
    let parent = node.parent_element()?;
    let plain = match ns {
        PIC => {
            parent.has_tag_name((A, "graphicData"))
                && node.ancestors().any(|n| n.has_tag_name((W, "drawing")))
        }
        P => parent.has_tag_name((P, "spTree")),
        XDR => {
            parent.tag_name().namespace() == Some(XDR)
                && matches!(
                    parent.tag_name().name(),
                    "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor"
                )
        }
        _ => false,
    };
    let hidden = |n: Node<'_, '_>| matches!(n.attribute("hidden"), Some("1" | "true" | "on"));
    // Skip Word content controls (including the add-in), historical versions,
    // and alternate branches whose other rendering could otherwise go stale.
    if !plain
        || node.ancestors().any(|n| {
            n.has_tag_name((MC, "AlternateContent"))
                || (n.has_tag_name((W, "r"))
                    && n.first_element_child().is_some_and(|props| {
                        props.has_tag_name((W, "rPr"))
                            && props.children().any(|prop| {
                                (prop.has_tag_name((W, "vanish"))
                                    || prop.has_tag_name((W, "webHidden")))
                                    && !matches!(
                                        prop.attribute((W, "val")),
                                        Some("0" | "false" | "off")
                                    )
                            })
                    }))
                || (matches!(n.tag_name().name(), "inline" | "anchor")
                    && n.children()
                        .any(|c| c.tag_name().name() == "docPr" && hidden(c)))
                || (n.tag_name().namespace() == Some(W)
                    && matches!(n.tag_name().name(), "del" | "moveFrom" | "sdt" | "object"))
        })
        || node.descendants().any(|n| {
            n.has_tag_name((MC, "AlternateContent"))
                || n.has_tag_name((P, "custDataLst"))
                || n.has_attribute((R, "link"))
                || (n.tag_name().name() == "cNvPr"
                    && (hidden(n)
                        || n.attribute("name")
                            .is_some_and(|s| s.starts_with("ReShiki_"))
                        || n.attribute("descr")
                            .is_some_and(|s| s.contains("[ReShiki data:"))))
                || n.has_tag_name((A, "tile"))
                || n.has_tag_name((A, "custGeom"))
                || (n.has_tag_name((A, "prstGeom")) && n.attribute("prst") != Some("rect"))
                || ((n.has_tag_name((A, "srcRect")) || n.has_tag_name((A, "fillRect")))
                    && n.attributes().any(|a| a.value() != "0"))
        })
    {
        return None;
    }

    let fill = one(node.children().filter(|n| n.has_tag_name((ns, "blipFill"))))?;
    let blip = one(node.descendants().filter(|n| n.has_tag_name((A, "blip"))))?;
    if blip.parent_element() != Some(fill) {
        return None;
    }
    let base = internal(links, owner, blip.attribute((R, "embed")), "image")?;
    let mut svg = None;
    for extra in blip.descendants().skip(1).filter(Node::is_element) {
        // Accept the standard SVG plus PNG fallback and Office's DPI flag,
        // never an unknown embedded rendition or layered editing data.
        if extra.has_tag_name((SVG, "svgBlip"))
            && svg.is_none()
            && extra.parent_element()?.has_tag_name((A, "ext"))
        {
            svg = Some(internal(
                links,
                owner,
                extra.attribute((R, "embed")),
                "image",
            )?);
        } else if extra.has_attribute((R, "embed"))
            || !(extra.has_tag_name((A, "ext"))
                || extra.has_tag_name((A, "extLst"))
                || extra.has_tag_name((A14, "useLocalDpi")))
        {
            return None;
        }
    }
    Some(match svg {
        Some(path) => (path, Some(base)),
        None => (base, None),
    })
}

fn word_record_paths(links: &Links) -> Vec<String> {
    // A save can renumber both relationships and items. Only the main
    // document's custom XML relationships establish the record inventory.
    let mut paths: Vec<_> = links
        .get(WORD_DOC)
        .into_iter()
        .flat_map(|m| m.values())
        .filter(|r| r.kind == "customXml")
        .filter_map(|r| r.target.clone())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

fn child<'a, 'i>(node: Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    one(node.children().filter(|n| n.has_tag_name((ns, name))))
}

// Keep the same narrow rich-text picture contract as the Word add-in.
// Never descend through a group, tracked revision or alternate rendering.
fn word_image<'a>(links: &'a Links, control: Node<'_, '_>) -> Option<&'a str> {
    let parent = control.parent_element()?;
    let body = if parent.has_tag_name((W, "p")) {
        parent.parent_element()?
    } else {
        parent
    };
    if !body.has_tag_name((W, "body"))
        || body.parent_element()? != control.document().root_element()
    {
        return None;
    }
    let content = child(control, W, "sdtContent")?;
    let line = one(content.children().filter(Node::is_element))?;
    let run = if line.has_tag_name((W, "p")) {
        child(line, W, "r")?
    } else {
        line
    };
    if !run.has_tag_name((W, "r")) {
        return None;
    }
    let drawing = child(run, W, "drawing")?;
    let inline = child(drawing, WP, "inline")?;
    let extent = child(inline, WP, "extent")?;
    let data = child(child(inline, A, "graphic")?, A, "graphicData")?;
    let pic = child(data, PIC, "pic")?;
    let blip = child(child(pic, PIC, "blipFill")?, A, "blip")?;
    if data.attribute("uri") != Some(PIC)
        || !["cx", "cy"].iter().all(|&k| {
            extent
                .attribute(k)
                .and_then(|v| v.parse::<u64>().ok())
                .is_some_and(|v| v > 0)
        })
    {
        return None;
    }

    // Mac Word saves a placeholder reference even for a populated control.
    // w:showingPlcHdr would mean the placeholder itself is displayed.
    let placeholder = child(child(control, W, "sdtPr")?, W, "placeholder");
    // Accept only the original, whole picture and ordinary Word formatting.
    // Word adds useLocalDpi metadata, but picture effects use extLst too.
    for n in control.descendants().skip(1) {
        if n.is_text() && n.text().is_some_and(|s| !s.trim().is_empty()) {
            return None;
        }
        if !n.is_element() {
            continue;
        }
        if n.attributes()
            .any(|a| a.namespace() == Some(R) && (n != blip || a.name() != "embed"))
        {
            return None;
        }
        let ok = match (n.tag_name().namespace(), n.tag_name().name()) {
            (
                Some(W),
                "sdtPr" | "sdtEndPr" | "alias" | "tag" | "id" | "richText" | "sdtContent" | "p"
                | "pPr" | "r" | "rPr" | "rFonts" | "lang" | "noProof" | "rStyle" | "drawing",
            ) => true,
            (Some(W), "lock") => n.attribute((W, "val")) == Some("unlocked"),
            (Some(W), "placeholder") => {
                Some(n) == placeholder
                    && one(n.children().filter(Node::is_element))?.has_tag_name((W, "docPart"))
            }
            (Some(W), "docPart") => {
                n.parent_element() == placeholder
                    && n.attribute((W, "val")).is_some_and(|v| !v.is_empty())
                    && n.first_element_child().is_none()
            }
            (Some(WP), "inline" | "extent" | "effectExtent" | "cNvGraphicFramePr") => true,
            (Some(WP), "docPr") | (Some(PIC), "cNvPr") => {
                matches!(n.attribute("hidden"), None | Some("0" | "false"))
            }
            (Some(PIC), "pic" | "nvPicPr" | "cNvPicPr" | "blipFill" | "spPr") => true,
            (Some(A), "graphic" | "graphicData" | "stretch" | "avLst") => true,
            (Some(A), "graphicFrameLocks" | "picLocks") => n
                .attributes()
                .all(|a| a.name() == "noChangeAspect" || matches!(a.value(), "0" | "false")),
            (Some(A), "blip") => n == blip,
            (Some(A), "xfrm") => {
                matches!(n.attribute("rot"), None | Some("0"))
                    && ["flipH", "flipV"]
                        .iter()
                        .all(|&k| matches!(n.attribute(k), None | Some("0" | "false")))
            }
            (Some(A), "srcRect" | "fillRect" | "off") => n.attributes().all(|a| a.value() == "0"),
            (Some(A), "prstGeom") => n.attribute("prst") == Some("rect"),
            (Some(A), "extLst") => {
                n.parent_element() == Some(blip)
                    && n.attributes().len() == 0
                    && child(blip, A, "extLst") == Some(n)
                    && n.children().filter(Node::is_element).count() <= 1
            }
            (Some(A), "ext") if n.parent_element()?.has_tag_name((A, "xfrm")) => true,
            (Some(A), "ext") => {
                n.parent_element()?.has_tag_name((A, "extLst"))
                    && n.attributes().len() == 1
                    && matches!(
                        n.attribute("uri")?.to_ascii_lowercase().as_str(),
                        "28a0092b-c50c-407e-a947-70e740481c1c"
                            | "{28a0092b-c50c-407e-a947-70e740481c1c}"
                    )
                    && one(n.children().filter(Node::is_element))?
                        .has_tag_name((A14, "useLocalDpi"))
            }
            (Some(A14), "useLocalDpi") => {
                n.parent_element()?.has_tag_name((A, "ext"))
                    && n.attributes().all(|a| {
                        a.namespace().is_none()
                            && a.name() == "val"
                            && matches!(a.value(), "0" | "1" | "true" | "false")
                    })
                    && n.first_element_child().is_none()
            }
            _ => false,
        };
        if !ok {
            return None;
        }
    }
    let image = internal(links, WORD_DOC, blip.attribute((R, "embed")), "image")?;
    let (_, ext) = image.rsplit_once('.')?;
    ext.eq_ignore_ascii_case("png").then_some(image)
}

fn word_control(links: &Links, tag: Node<'_, '_>, record_id: &str) -> Result<Placement, String> {
    if !valid_id(record_id) {
        return Err("Invalid ReShiki Word record identifier".into());
    }
    let invalid = "Missing or ambiguous ReShiki Word control identifier";
    let props = tag.parent_element().ok_or(invalid)?;
    let control = props.parent_element().ok_or(invalid)?;
    if !control.has_tag_name((W, "sdt"))
        || child(control, W, "sdtPr") != Some(props)
        || child(props, W, "tag") != Some(tag)
    {
        return Err(invalid.into());
    }
    let id = child(props, W, "id")
        .and_then(|n| n.attribute((W, "val")))
        .ok_or(invalid)?;
    let control_id = id
        .parse::<i64>()
        .ok()
        .filter(|&v| valid_control_id(v) && v.to_string() == id)
        .ok_or(invalid)?;
    let image = word_image(links, control).ok_or_else(|| format!(
        "Unsupported ReShiki Word control {control_id}. Use one unlocked, unmodified inline PNG in the document body."
    ))?;
    Ok(Placement::Word {
        image: image.into(),
        record_id: record_id.into(),
        control_id,
    })
}

pub(super) fn placements(
    xml: &Xml,
    parts: &HashSet<String>,
) -> Result<(Vec<Placement>, Vec<String>), String> {
    let links = relationships(xml, parts)?;
    let mut hidden = HashSet::new();
    let order = order(xml, &links, &mut hidden)?;
    let ranks: HashMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(i, &name)| (name, i))
        .collect();
    let mut ordered = Vec::new();
    let mut pictures = Vec::new();
    let mut control_ids = HashMap::new();
    let mut drawings = HashMap::new();
    let mut sheet_objects = HashSet::new();
    let mut legacy_parts = HashSet::new();
    for name in xml
        .keys()
        .filter(|name| !name.to_ascii_lowercase().ends_with(".rels"))
    {
        let doc = parse(xml, name)?;
        let root = doc.root_element();
        let rels = links.get(name);
        let rank = ranks.get(name.as_str()).copied();
        let picture_ns = match root.tag_name().namespace() {
            Some(W) if rank.is_some() => Some(PIC),
            Some(P)
                if rank.is_some()
                    && root.has_tag_name((P, "sld"))
                    && !matches!(root.attribute("show"), Some("0" | "false" | "off")) =>
            {
                Some(P)
            }
            Some(XDR) if root.has_tag_name((XDR, "wsDr")) => Some(XDR),
            _ => None,
        };
        if let Some(rank) = rank
            && !hidden.contains(name.as_str())
            && root.has_tag_name((X, "worksheet"))
            && let Some(n) = one(root.children().filter(|n| n.has_tag_name((X, "drawing"))))
            && let Some(target) = internal(&links, name, n.attribute((R, "id")), "drawing")
        {
            drawings.insert(target, (rank, n.range().start));
        }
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
            // A foreign content control with the same numeric ID also makes
            // Word's getById ambiguous. Ignore its contents, but count its ID.
            if n.has_tag_name((W, "id"))
                && n.parent_element()
                    .is_some_and(|p| p.has_tag_name((W, "sdtPr")))
                && let Some(id) = n.attribute((W, "val")).and_then(|s| s.parse::<i64>().ok())
            {
                *control_ids.entry(id).or_insert(0usize) += 1;
            }
            if n.has_tag_name((W, "tag"))
                && let Some(record_id) = n
                    .attribute((W, "val"))
                    .and_then(|v| v.strip_prefix("reshiki:"))
            {
                if name != WORD_DOC || rank != Some(0) || !root.has_tag_name((W, "document")) {
                    return Err(format!(
                        "Unsupported ReShiki Word control location in {name}"
                    ));
                }
                ordered.push(((0, n.range().start, 0), word_control(&links, n, record_id)?));
            }
            if picture_ns.is_some_and(|ns| n.has_tag_name((ns, "pic")))
                && let Some((image, fallback)) = picture(&links, name, n)
            {
                let shape = n
                    .descendants()
                    .find(|d| d.has_tag_name((XDR, "cNvPr")))
                    .and_then(|d| d.attribute("id")?.parse::<u32>().ok());
                pictures.push((name.as_str(), n.range().start, image, fallback, shape));
            } else if let Some(rank) = rank
                && n.has_tag_name((X, "oleObject"))
                && let Some(id) = n.attribute("shapeId").and_then(|s| s.parse::<u32>().ok())
            {
                // Includes foreign OLE shapes with their own DrawingML preview.
                sheet_objects.insert((rank, id));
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
        let Some(rank) = rank else {
            return Err(format!("Unsupported ReShiki object location in {name}"));
        };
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
            let object = placement(&links, name, node, vml, &foreign_shapes)?;
            ordered.push(((rank, node.range().start, 0), Placement::Ole(object)));
        }
    }
    let mut targets = HashSet::new();
    for (_, entry) in &ordered {
        if let Placement::Ole(object) = entry {
            targets.insert(&object.storage);
            targets.extend(&object.previews);
        }
    }
    let mut references = HashMap::new();
    for rel in links.values().flat_map(|m| m.values()) {
        let Some(target) = &rel.target else {
            continue;
        };
        // Include every reference, even from hidden or unsupported content.
        // An unused relationship to the same part is also an unexplained use.
        *references.entry(target.as_str()).or_insert(0usize) += rel.references.get().max(1);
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
    let mut records = HashSet::new();
    for (_, entry) in &ordered {
        if let Placement::Word {
            image,
            record_id,
            control_id,
        } = entry
        {
            if control_ids.get(control_id) != Some(&1) || !records.insert(record_id) {
                return Err("Duplicate ReShiki Word control or record identifier".into());
            }
            if references.get(image.as_str()) != Some(&1) {
                return Err(format!(
                    "Cannot replace shared ReShiki Word picture at {image}"
                ));
            }
        }
    }
    // A repeated ordinary picture is one drawing only when every use of
    // each part belongs to the very same (primary, optional fallback) pair.
    let mut groups = HashMap::new();
    let mut protected = BTreeSet::new();
    for (owner, pos, image, fallback, shape) in pictures {
        let key = if let Some(&rank) = ranks.get(owner) {
            (rank, pos, 0)
        } else if let Some(&(rank, anchor)) = drawings.get(owner)
            && !shape.is_some_and(|id| sheet_objects.contains(&(rank, id)))
        {
            if references.get(owner) != Some(&1) {
                // Sharing a worksheet's drawing part also shares all its
                // shape IDs, so individual picture ownership is ambiguous.
                protected.insert(image);
                protected.extend(fallback);
                continue;
            }
            (rank, anchor, pos)
        } else {
            continue;
        };
        let (first, count) = groups.entry((image, fallback)).or_insert((key, 0usize));
        *first = key.min(*first);
        *count += 1;
    }
    for ((image, fallback), (first, count)) in groups {
        if references.get(image) != Some(&count)
            || fallback.is_some_and(|path| references.get(path) != Some(&count))
        {
            protected.insert(image);
            protected.extend(fallback);
            continue;
        }
        ordered.push((
            first,
            Placement::Picture {
                image: image.into(),
                fallback: fallback.map(str::to_owned),
                shared: count > 1,
            },
        ));
    }
    ordered.sort_by_key(|(key, _)| *key);
    let placements = ordered
        .into_iter()
        .map(|(_, placement)| placement)
        .chain(
            protected
                .into_iter()
                .map(|path| Placement::Protected(path.into())),
        )
        .collect();
    Ok((placements, word_record_paths(&links)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rels(rows: &[(&str, &str, &str)]) -> String {
        let mut body = format!(r#"<Relationships xmlns="{PKG}">"#);
        for &(id, kind, target) in rows {
            body.push_str(&format!(
                r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#
            ));
        }
        format!("{body}</Relationships>")
    }

    fn part(root: &str, content: &str) -> String {
        format!(
            r#"<{root} xmlns:w="{W}" xmlns:o="{O}" xmlns:v="{V}" xmlns:r="{R}" xmlns:x="{X}" xmlns:p="{P}" xmlns:a="{A}" xmlns:mc="{MC}" xmlns:pic="{PIC}" xmlns:xdr="{XDR}" xmlns:asvg="{SVG}">{content}</{root}>"#
        )
    }

    fn all(xml: &Xml, files: &[&str]) -> Result<Vec<Placement>, String> {
        let parts = xml
            .keys()
            .cloned()
            .chain(files.iter().map(|s| s.to_string()))
            .collect();
        placements(xml, &parts).map(|(items, _)| items)
    }

    fn read(xml: &Xml, files: &[&str]) -> Result<Vec<EmbeddedDrawing>, String> {
        Ok(all(xml, files)?
            .into_iter()
            .filter_map(|p| match p {
                Placement::Ole(obj) => Some(obj),
                Placement::Word { .. } | Placement::Picture { .. } | Placement::Protected(_) => {
                    None
                }
            })
            .collect())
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

    fn plain(image: &str, fallback: Option<&str>) -> Placement {
        Placement::Picture {
            image: image.into(),
            fallback: fallback.map(str::to_owned),
            shared: false,
        }
    }

    const INLINE: &str = r#"<w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="base"><a:extLst><a:ext><a14:useLocalDpi xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" val="0"/></a:ext></a:extLst></a:blip></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#;

    const ACTIVE: &str = "661c7854-7aac-4c51-8e76-46f3fcfe4341";
    const SECOND: &str = "8aa4de70-1c92-40ef-a1b0-4e02ea051518";
    const IMAGE: &str = "word/media/first.png";

    fn control(record: &str, id: &str, image: &str) -> String {
        let drawing = INLINE
            .replace("base", image)
            .replace(
                "<a:graphic>",
                r#"<wp:extent cx="854820" cy="1015200"/><a:graphic>"#,
            )
            .replace(
                "<a:graphicData>",
                &format!(r#"<a:graphicData uri="{PIC}">"#),
            )
            .replace(
                "<a:ext>",
                r#"<a:ext uri="{28A0092B-C50C-407E-A947-70E740481C1C}">"#,
            )
            .replace(
                "</pic:pic>",
                r#"<pic:spPr><a:xfrm/><a:prstGeom prst="rect"/></pic:spPr></pic:pic>"#,
            );
        format!(
            r#"<w:sdt><w:sdtPr><w:tag w:val="reshiki:{record}"/><w:id w:val="{id}"/></w:sdtPr><w:sdtContent><w:r>{drawing}</w:r></w:sdtContent></w:sdt>"#
        )
    }

    fn with_controls(body: &str) -> Xml {
        let mut xml = word(&format!("<w:body><w:p>{body}</w:p></w:body>"));
        xml.insert(
            "word/_rels/document.xml.rels".into(),
            rels(&[
                ("other", "image", "media/other.png"),
                ("third", "image", "media/third.png"),
                ("ole", "oleObject", "embeddings/a.bin"),
                ("pic", "image", "media/a.emf"),
                ("base", "image", "media/first.png"),
            ]),
        );
        xml
    }

    #[test]
    fn mac_word_keeps_a_placeholder_reference_on_the_populated_picture() {
        // The adapter's reduced Flat OPC retains the control from a saved Mac DOCX.
        let saved = include_str!(
            "../../../integrations/office/host-adapters/tests/fixtures/word-plain-picture-theme.xml"
        );
        let doc = Document::parse(saved).unwrap();
        let sdt = one(doc.descendants().filter(|n| n.has_tag_name((W, "sdt")))).unwrap();
        let body = &saved[sdt.range()];
        let mut xml = with_controls(body);
        xml.insert(
            "word/_rels/document.xml.rels".into(),
            rels(&[("rId6", "image", "media/first.png")]),
        );
        assert_eq!(
            all(&xml, &[IMAGE]).unwrap(),
            [Placement::Word {
                image: IMAGE.into(),
                record_id: "23a276c1-0c12-4c2b-a7a8-f81510c05cb8".into(),
                control_id: 399796563,
            }]
        );
        for extra in [
            "<w:showingPlcHdr/>",
            "<w:placeholder/>",
            r#"<w:docPart w:val="stray"/>"#,
        ] {
            let modified = body.replace("</w:sdtPr>", &format!("{extra}</w:sdtPr>"));
            xml.insert(
                WORD_DOC.into(),
                part(
                    "w:document",
                    &format!("<w:body><w:p>{modified}</w:p></w:body>"),
                ),
            );
            assert!(all(&xml, &[IMAGE]).is_err(), "{extra}");
        }
    }

    #[test]
    fn word_controls_never_alias_signed_and_positive_host_ids() {
        for (left, right) in [(-1_i64, 4_294_967_295_i64), (0, 9_007_199_254_740_991)] {
            let first = control(ACTIVE, &left.to_string(), "base");
            let second = control(SECOND, &right.to_string(), "other");
            let xml = with_controls(&format!("{first}{second}"));
            let placements = all(&xml, &[IMAGE, "word/media/other.png"]).unwrap();
            assert!(matches!(placements.as_slice(), [
                Placement::Word { control_id: a, .. },
                Placement::Word { control_id: b, .. },
            ] if (*a, *b) == (left, right)));
            let duplicate = format!(r#"<w:sdt><w:sdtPr><w:id w:val="{right}"/></w:sdtPr></w:sdt>"#);
            let xml = with_controls(&format!("{second}{duplicate}"));
            assert!(
                all(&xml, &["word/media/other.png"])
                    .unwrap_err()
                    .contains("Duplicate")
            );
        }
    }

    #[test]
    fn word_controls_keep_signed_ids_and_follow_body_order() {
        let first = control(ACTIVE, "-107780402", "base");
        let second = control(SECOND, "107780401", "other");
        let plain_pic = INLINE.replace("base", "third");
        let xml = with_controls(&format!("{first}{WORD}{plain_pic}{second}"));
        let other = "word/media/other.png";
        let third = "word/media/third.png";
        assert_eq!(
            all(&xml, &[FILES[0], FILES[1], IMAGE, other, third]).unwrap(),
            [
                Placement::Word {
                    image: IMAGE.into(),
                    record_id: ACTIVE.into(),
                    control_id: -107780402
                },
                Placement::Ole(EmbeddedDrawing {
                    owner: WORD_DOC.into(),
                    storage: FILES[1].into(),
                    previews: vec![FILES[0].into()]
                }),
                plain(third, None),
                Placement::Word {
                    image: other.into(),
                    record_id: SECOND.into(),
                    control_id: 107780401
                },
            ]
        );
    }

    #[test]
    fn word_controls_require_unique_identity_and_exclusive_media() {
        let first = control(ACTIVE, "-7", "base");
        for extra in [
            control(ACTIVE, "8", "other"),
            control(SECOND, "-7", "other"),
            control(SECOND, "8", "base"),
            r#"<w:sdt><w:sdtPr><w:id w:val="-7"/></w:sdtPr></w:sdt>"#.into(),
            format!("<w:del>{INLINE}</w:del>"),
        ] {
            let xml = with_controls(&format!("{first}{extra}"));
            assert!(
                all(&xml, &[IMAGE, "word/media/other.png"]).is_err(),
                "{extra}"
            );
        }
        let mut header = word("");
        header.insert("word/header1.xml".into(), part("w:hdr", &first));
        assert!(all(&header, &[IMAGE]).unwrap_err().contains("location"));
        let mut external = with_controls(&first);
        external.insert(
            "word/_rels/document.xml.rels".into(),
            rels(&[("base", "image", r#"media/first.png" TargetMode="External"#)]),
        );
        assert!(all(&external, &[IMAGE]).is_err());
        let mut xml = with_controls(&first);
        xml.insert(
            "word/_rels/header1.xml.rels".into(),
            rels(&[("also", "image", "media/first.png")]),
        );
        assert!(all(&xml, &[IMAGE]).unwrap_err().contains("shared"));
    }

    #[test]
    fn word_controls_fail_closed_for_unsupported_content() {
        let valid = control(ACTIVE, "-7", "base");
        for modified in [
            control(ACTIVE, "-2147483649", "base"),
            control(ACTIVE, "9007199254740992", "base"),
            control(ACTIVE, "-07", "base"),
            control(ACTIVE, "+7", "base"),
            control(&format!("{ACTIVE}x"), "8", "base"),
            valid.replace(r#"<w:id w:val="-7"/>"#, ""),
            valid.replace("<w:tag", r#"<w:lock w:val="contentLocked"/><w:tag"#),
            valid.replace("<w:drawing>", "<w:t>Note</w:t><w:drawing>"),
            valid.replace("<a:xfrm/>", r#"<a:xfrm rot="900000"/>"#),
            valid.replace("<a:xfrm/>", r#"<a:xfrm flipV="1"/>"#),
            valid.replace("</pic:blipFill>", r#"<a:srcRect l="50"/></pic:blipFill>"#),
            valid.replace(
                "<pic:spPr>",
                "<pic:spPr><a:effectLst><a:glow/></a:effectLst>",
            ),
            valid.replace("wp:inline", "wp:anchor"),
            valid.replace("r:embed", "r:link"),
            valid.replace("base", "pic"),
            valid.replace("base", "missing"),
            valid.replace("28A0092B", "88A0092B"),
            valid.replace("</w:r>", &format!("{INLINE}</w:r>")),
            format!("<w:ins>{valid}</w:ins>"),
            format!("<w:del>{valid}</w:del>"),
            format!("<w:sdt><w:sdtContent>{valid}</w:sdtContent></w:sdt>"),
        ] {
            assert!(
                all(&with_controls(&modified), &[IMAGE, FILES[0]]).is_err(),
                "{modified}"
            );
        }
    }

    #[test]
    fn word_records_follow_existing_main_document_relationships_only() {
        let mut xml = word("");
        xml.insert(
            "word/_rels/document.xml.rels".into(),
            rels(&[
                ("late", "customXml", "../customXml/item9.xml"),
                ("same", "customXml", "/customXml/item9.xml"),
                ("gone", "customXml", "../customXml/item3.xml"),
                ("else", "image", "../customXml/item4.xml"),
                (
                    "outside",
                    "customXml",
                    r#"../customXml/item4.xml" TargetMode="External"#,
                ),
            ]),
        );
        xml.insert(
            "word/_rels/header1.xml.rels".into(),
            rels(&[("also", "customXml", "../customXml/item4.xml")]),
        );
        for i in [4, 9] {
            xml.insert(format!("customXml/item{i}.xml"), "<item/>".into());
        }
        let parts = xml.keys().cloned().collect();
        assert_eq!(
            word_record_paths(&relationships(&xml, &parts).unwrap()),
            ["customXml/item9.xml"]
        );
    }

    #[test]
    fn word_mixes_plain_images_ole_and_svg_pairs_in_story_order() {
        let svg = INLINE.replace("base", "png").replace(
            "</a:extLst>",
            r#"<a:ext><asvg:svgBlip r:embed="svg"/></a:ext></a:extLst>"#,
        );
        let mut xml = word(&format!(
            "<w:ins>{INLINE}</w:ins>{WORD}<w:moveTo>{svg}</w:moveTo>"
        ));
        xml.insert(
            "word/_rels/document.xml.rels".into(),
            rels(&[
                ("svg", "image", "media/chem.svg"),
                ("png", "image", "media/chem.png"),
                ("ole", "oleObject", "embeddings/a.bin"),
                ("pic", "image", "media/a.emf"),
                ("base", "image", "media/plain.emf"),
                ("header", "header", "header.xml"),
            ]),
        );
        xml.insert("word/header.xml".into(), part("w:hdr", INLINE));
        xml.insert(
            "word/_rels/header.xml.rels".into(),
            rels(&[("base", "image", "media/header.png")]),
        );
        let files = [
            FILES[0],
            FILES[1],
            "word/media/plain.emf",
            "word/media/chem.svg",
            "word/media/chem.png",
            "word/media/header.png",
        ];
        let result = all(&xml, &files).unwrap();
        assert_eq!(result.len(), 4);
        assert_eq!(result[0], plain(files[2], None));
        assert!(matches!(&result[1],Placement::Ole(obj) if obj.previews == [FILES[0]]));
        assert_eq!(result[2], plain(files[3], Some(files[4])));
        assert_eq!(result[3], plain(files[5], None));

        // Sharing just the PNG is enough to disqualify the entire pair.
        xml.insert(
            "word/_rels/header.xml.rels".into(),
            rels(&[
                ("base", "image", "media/header.png"),
                ("alias", "image", "media/CHEM.PNG"),
            ]),
        );
        let safe = all(&xml, &files).unwrap();
        assert_eq!(
            safe[..3].iter().collect::<Vec<_>>(),
            [&result[0], &result[1], &result[3]]
        );
        assert_eq!(
            safe[3..],
            [
                Placement::Protected(files[4].into()),
                Placement::Protected(files[3].into())
            ]
        );
    }

    #[test]
    fn only_whole_current_pictures_can_share_one_image() {
        for extra in [
            format!("<w:del>{INLINE}</w:del>"),
            format!("<w:moveFrom>{INLINE}</w:moveFrom>"),
            format!("<w:r><w:rPr><w:vanish/></w:rPr>{INLINE}</w:r>"),
            format!("<w:sdt><w:sdtContent>{INLINE}</w:sdtContent></w:sdt>"),
            INLINE.replace("</pic:blipFill>", r#"<a:srcRect l="500"/></pic:blipFill>"#),
            r#"<a:blip r:embed="base"/>"#.into(),
        ] {
            let mut xml = word(&format!("{INLINE}{extra}"));
            xml.insert(
                "word/_rels/document.xml.rels".into(),
                rels(&[("base", "image", "media/plain.png")]),
            );
            let path = "word/media/plain.png";
            assert_eq!(
                all(&xml, &[path]).unwrap(),
                [Placement::Protected(path.into())],
                "{extra}"
            );
        }
    }

    #[test]
    fn skipped_picture_references_cannot_authorize_a_shared_ole_preview() {
        let shadow = INLINE.replace("base", "pic");
        assert!(
            all(&word(&format!("{WORD}{shadow}")), FILES)
                .unwrap_err()
                .contains("shared")
        );
    }

    #[test]
    fn foreign_and_unreplaceable_pictures_leave_independent_ole_available() {
        for body in [
            format!("<w:del>{INLINE}</w:del>"),
            format!("<w:moveFrom>{INLINE}</w:moveFrom>"),
            format!(
                r#"<w:sdt><w:sdtPr><w:tag w:val="unrelated-control"/></w:sdtPr><w:sdtContent>{INLINE}</w:sdtContent></w:sdt>"#
            ),
            format!(
                "<mc:AlternateContent><mc:Choice>{INLINE}</mc:Choice><mc:Fallback/></mc:AlternateContent>"
            ),
            INLINE.replace("base", "external"),
            INLINE.replace("base", "missing"),
            INLINE.replace("r:embed=", r#"r:link="external" r:embed="#),
            INLINE.replace(
                "</a:extLst>",
                r#"<a:ext><asvg:svgBlip r:embed="external"/></a:ext></a:extLst>"#,
            ),
            INLINE.replace("</pic:blipFill>", r#"<a:srcRect l="500"/></pic:blipFill>"#),
        ] {
            let mut xml = word(&format!("{WORD}{body}"));
            xml.insert(
                "word/_rels/document.xml.rels".into(),
                rels(&[
                    ("ole", "oleObject", "embeddings/a.bin"),
                    ("pic", "image", "media/a.emf"),
                    ("base", "image", "media/chart.png"),
                    (
                        "external",
                        "image",
                        r#"https://example.org/remote.png" TargetMode="External"#,
                    ),
                ]),
            );
            let p = all(&xml, &[FILES[0], FILES[1], "word/media/chart.png"]).unwrap();
            assert!(matches!(p.as_slice(), [Placement::Ole(_)]), "{body}");
        }
    }

    #[test]
    fn sheet_drawing_images_use_published_order_and_skip_add_in_shapes() {
        let mut xml = Xml::from([
            (
                "_rels/.rels".into(),
                rels(&[("main", "officeDocument", "xl/workbook.xml")]),
            ),
            (
                "xl/workbook.xml".into(),
                part(
                    "x:workbook",
                    r#"<x:sheets><x:sheet r:id="s2"/><x:sheet r:id="s1"/></x:sheets>"#,
                ),
            ),
            (
                "xl/_rels/workbook.xml.rels".into(),
                rels(&[("s1", "worksheet", "s1.xml"), ("s2", "worksheet", "s2.xml")]),
            ),
        ]);
        for i in 1..=2 {
            xml.insert(
                format!("xl/s{i}.xml"),
                part("x:worksheet", r#"<x:drawing r:id="d"/>"#),
            );
            xml.insert(
                format!("xl/_rels/s{i}.xml.rels"),
                rels(&[("d", "drawing", &format!("drawings/d{i}.xml"))]),
            );
            xml.insert(format!("xl/drawings/d{i}.xml"),part("xdr:wsDr",r#"
                <xdr:twoCellAnchor><xdr:pic><xdr:nvPicPr><xdr:cNvPr id="2" descr="Label [ReShiki data:23a276c1-0c12-4c2b-a7a8-f81510c05cb8]"/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="addin"/></xdr:blipFill></xdr:pic></xdr:twoCellAnchor>
                <xdr:oneCellAnchor><xdr:pic><xdr:nvPicPr><xdr:cNvPr id="3"/></xdr:nvPicPr><xdr:blipFill><a:blip r:embed="img"/></xdr:blipFill></xdr:pic></xdr:oneCellAnchor>"#));
            xml.insert(
                format!("xl/drawings/_rels/d{i}.xml.rels"),
                rels(&[
                    ("img", "image", &format!("../media/p{i}.emf")),
                    ("addin", "image", &format!("../media/a{i}.png")),
                ]),
            );
        }
        let files = [
            "xl/media/p1.emf",
            "xl/media/p2.emf",
            "xl/media/a1.png",
            "xl/media/a2.png",
        ];
        assert_eq!(
            all(&xml, &files).unwrap(),
            [plain(files[1], None), plain(files[0], None)]
        );
        xml.insert("xl/s2.xml".into(),part("x:worksheet",r#"<x:drawing r:id="d"/><x:oleObjects><x:oleObject progId="Foreign" shapeId="3"/></x:oleObjects>"#));
        assert_eq!(all(&xml, &files).unwrap(), [plain(files[0], None)]);
        xml.insert(
            "xl/s2.xml".into(),
            part("x:worksheet", r#"<x:drawing r:id="d"/>"#),
        );
        xml.insert(
            "xl/_rels/s1.xml.rels".into(),
            rels(&[("d", "drawing", "drawings/d2.xml")]),
        );
        assert_eq!(
            all(&xml, &files).unwrap(),
            [Placement::Protected(files[1].into())]
        );
    }

    #[test]
    fn repeated_media_across_sheets_and_slides_keeps_first_publication_order() {
        for excel in [false, true] {
            let mut xml = Xml::from([
                (
                    "_rels/.rels".into(),
                    rels(&[("m", "officeDocument", "main.xml")]),
                ),
                (
                    "_rels/main.xml.rels".into(),
                    rels(&[
                        ("p1", if excel { "worksheet" } else { "slide" }, "p1.xml"),
                        ("p2", if excel { "worksheet" } else { "slide" }, "p2.xml"),
                        ("p3", if excel { "worksheet" } else { "slide" }, "p3.xml"),
                    ]),
                ),
            ]);
            let main = if excel {
                part(
                    "x:workbook",
                    r#"<x:sheets><x:sheet r:id="p3"/><x:sheet r:id="p2"/><x:sheet r:id="p1"/></x:sheets>"#,
                )
            } else {
                part(
                    "p:presentation",
                    r#"<p:sldIdLst><p:sldId r:id="p3"/><p:sldId r:id="p2"/><p:sldId r:id="p1"/></p:sldIdLst>"#,
                )
            };
            xml.insert("main.xml".into(), main);
            for i in 1..=3 {
                let image = if i == 1 { "b.png" } else { "a.png" };
                if excel {
                    xml.insert(
                        format!("p{i}.xml"),
                        part("x:worksheet", r#"<x:drawing r:id="d"/>"#),
                    );
                    xml.insert(
                        format!("_rels/p{i}.xml.rels"),
                        rels(&[("d", "drawing", &format!("d{i}.xml"))]),
                    );
                    xml.insert(format!("d{i}.xml"),part("xdr:wsDr",r#"<xdr:twoCellAnchor><xdr:pic><xdr:blipFill><a:blip r:embed="i"/></xdr:blipFill></xdr:pic></xdr:twoCellAnchor>"#));
                    xml.insert(
                        format!("_rels/d{i}.xml.rels"),
                        rels(&[("i", "image", image)]),
                    );
                } else {
                    xml.insert(format!("p{i}.xml"),part("p:sld",r#"<p:cSld><p:spTree><p:pic><p:blipFill><a:blip r:embed="i"/></p:blipFill></p:pic></p:spTree></p:cSld>"#));
                    xml.insert(
                        format!("_rels/p{i}.xml.rels"),
                        rels(&[("i", "image", image)]),
                    );
                }
            }
            let files = ["a.png", "b.png"];
            assert_eq!(
                all(&xml, &files).unwrap(),
                [
                    Placement::Picture {
                        image: files[0].into(),
                        fallback: None,
                        shared: true
                    },
                    plain(files[1], None)
                ]
            );
            let (name, old, new) = if excel {
                (
                    "main.xml",
                    r#"<x:sheet r:id="p2""#,
                    r#"<x:sheet state="veryHidden" r:id="p2""#,
                )
            } else {
                ("p2.xml", "<p:sld ", r#"<p:sld show="0" "#)
            };
            let content = xml.remove(name).unwrap();
            xml.insert(name.into(), content.replace(old, new));
            assert_eq!(
                all(&xml, &files).unwrap(),
                [plain(files[1], None), Placement::Protected(files[0].into())]
            );
        }
    }

    #[test]
    fn slide_pictures_exclude_ole_previews_and_tagged_shapes() {
        let pic = r#"<p:pic><p:blipFill><a:blip r:embed="img"/></p:blipFill></p:pic>"#;
        let tagged = pic.replace("img", "tagged").replace(
            "<p:pic>",
            "<p:pic><p:nvPicPr><p:nvPr><p:custDataLst/></p:nvPr></p:nvPicPr>",
        );
        let ole = format!(
            r#"<p:oleObj progId="{PROG_ID}" r:id="obj"><p:embed/>{}</p:oleObj>"#,
            pic.replace("img", "ole")
        );
        let xml = Xml::from([
            (
                "_rels/.rels".into(),
                rels(&[("main", "officeDocument", "ppt/presentation.xml")]),
            ),
            (
                "ppt/presentation.xml".into(),
                part(
                    "p:presentation",
                    r#"<p:sldIdLst><p:sldId r:id="s"/></p:sldIdLst>"#,
                ),
            ),
            (
                "ppt/_rels/presentation.xml.rels".into(),
                rels(&[("s", "slide", "slide.xml")]),
            ),
            (
                "ppt/slide.xml".into(),
                part(
                    "p:sld",
                    &format!("<p:cSld><p:spTree>{tagged}{ole}{pic}</p:spTree></p:cSld>"),
                ),
            ),
            (
                "ppt/_rels/slide.xml.rels".into(),
                rels(&[
                    ("obj", "oleObject", "o.bin"),
                    ("img", "image", "a.emf"),
                    ("tagged", "image", "b.png"),
                    ("ole", "image", "o.emf"),
                ]),
            ),
        ]);
        let p = all(&xml, &["ppt/o.bin", "ppt/a.emf", "ppt/b.png", "ppt/o.emf"]).unwrap();
        assert!(
            matches!(&p[..],[Placement::Ole(obj),Placement::Picture{image,fallback:None,..}] if obj.previews==["ppt/o.emf"] && image=="ppt/a.emf")
        );
    }
}
