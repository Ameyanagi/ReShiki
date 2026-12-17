//! Edit only verified ReShiki drawings. Word add-in controls also need new
//! immutable records and links. Raw-copy every unrelated package entry.
use super::{office_objects, office_picture, office_record, office_storage, office_word};
use reshiki::document::{Document, View};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Cursor, Read, Write};
use zip::{ZipArchive, ZipWriter};

pub(super) const MAX_PACKAGE: usize = 128 * 1024 * 1024;
const MAX_PART: u64 = 64 * 1024 * 1024;
const MAX_EXPANDED: u64 = 256 * 1024 * 1024;
const TYPES: &str = "[Content_Types].xml";
const CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn zip_error(error: impl std::fmt::Display) -> String {
    format!("Cannot process the Office ZIP package: {error}")
}

#[derive(Debug, PartialEq)]
enum Image {
    Png,
    Emf,
    Wmf,
}

#[derive(Debug)]
struct Target {
    storage: String,
    previews: Vec<(String, Image)>,
}

#[derive(Debug)]
enum Candidate {
    Ole(Target),
    Protected(String),
    Word {
        image: String,
        record: Box<office_record::Record>,
    },
    Picture {
        image: String,
        mime: &'static str,
        fallback: Option<String>,
        shared: bool,
    },
}

// One drawing can occur in several stories or slides. Visit its first
// placement once and keep every associated fallback image up to date.
fn targets(xml: &office_objects::Xml, parts: &HashSet<String>) -> Result<Vec<Candidate>, String> {
    let manifest = office_objects::parse(xml, TYPES)?;
    let root = manifest.root_element();
    if !root.has_tag_name((CONTENT_TYPES, "Types")) {
        return Err("Invalid Office content type manifest".into());
    }
    let mut defaults = HashMap::new();
    let mut overrides = HashMap::new();
    for node in root.children().filter(|n| n.is_element()) {
        let mime = node
            .attribute("ContentType")
            .ok_or("Missing Office content type")?
            .to_ascii_lowercase();
        if mime.contains("digital-signature")
            || mime.contains("macroenabled")
            || mime.contains("vbaproject")
        {
            return Err("Signed or macro-enabled Office documents cannot be renumbered".into());
        }
        let duplicate = if node.has_tag_name((CONTENT_TYPES, "Default")) {
            let ext = node
                .attribute("Extension")
                .ok_or("Missing Office extension")?;
            defaults.insert(ext.to_ascii_lowercase(), mime)
        } else if node.has_tag_name((CONTENT_TYPES, "Override")) {
            let part = node
                .attribute("PartName")
                .and_then(|p| p.strip_prefix('/'))
                .ok_or("Missing Office part name")?;
            overrides.insert(part.to_ascii_lowercase(), mime)
        } else {
            return Err("Invalid Office content type declaration".into());
        };
        if duplicate.is_some() {
            return Err("Ambiguous Office content types".into());
        }
    }
    let mime = |path: &str| {
        overrides
            .get(&path.to_ascii_lowercase())
            .or_else(|| defaults.get(&path.rsplit_once('.')?.1.to_ascii_lowercase()))
            .map(String::as_str)
    };

    let mut result: Vec<Candidate> = Vec::new();
    let mut positions = HashMap::new();
    let mut owners = HashMap::new();
    let (placements, record_paths) = office_objects::placements(xml, parts)?;
    let mut records = HashMap::new();
    if placements
        .iter()
        .any(|p| matches!(p, office_objects::Placement::Word { .. }))
    {
        // Past revisions can have incomplete owner information. They are
        // immutable and never participate in numbering or document matching.
        for path in record_paths {
            let part = office_objects::parse(xml, &path)?;
            let root = part.root_element();
            if root.tag_name().namespace() != Some(office_record::NS) {
                continue;
            }
            let id = root
                .attribute("record-id")
                .filter(|id| office_record::valid_id(id))
                .ok_or("Invalid Word add-in record ID")?;
            if records.insert(id.to_owned(), path).is_some() {
                return Err("Duplicate Word add-in record ID".into());
            }
            if records.len() > 256 {
                return Err("Word add-in history exceeds the 256-record limit".into());
            }
        }
    }
    for placement in placements {
        let object = match placement {
            office_objects::Placement::Ole(object) => object,
            office_objects::Placement::Word {
                image,
                record_id,
                control_id,
            } => {
                let path = records
                    .get(&record_id)
                    .ok_or("Missing active Word add-in drawing")?;
                let part = office_objects::parse(xml, path)?;
                let record = office_record::decode(part.root_element())?;
                if record.control_id != control_id || mime(&image) != Some(office_picture::PNG) {
                    return Err("The Word control no longer matches its ReShiki drawing".into());
                }
                result.push(Candidate::Word {
                    image,
                    record: Box::new(record),
                });
                continue;
            }
            office_objects::Placement::Protected(path) => {
                if matches!(mime(&path), Some(office_picture::PNG | office_picture::SVG)) {
                    result.push(Candidate::Protected(path));
                }
                continue;
            }
            office_objects::Placement::Picture {
                image,
                fallback,
                shared,
            } => {
                // Do not open arbitrary media or treat an unrecognized
                // metafile as a ReShiki drawing.
                let kind = match mime(&image) {
                    Some(office_picture::PNG) if fallback.is_none() => office_picture::PNG,
                    Some(office_picture::SVG)
                        if fallback
                            .as_deref()
                            .is_none_or(|p| mime(p) == Some(office_picture::PNG)) =>
                    {
                        office_picture::SVG
                    }
                    _ => continue,
                };
                result.push(Candidate::Picture {
                    image,
                    mime: kind,
                    fallback,
                    shared,
                });
                continue;
            }
        };
        if mime(&object.storage) != Some("application/vnd.openxmlformats-officedocument.oleobject")
        {
            return Err(format!(
                "Unexpected Office object type at {}",
                object.storage
            ));
        }
        let index = *positions
            .entry(object.storage.clone())
            .or_insert(result.len());
        let mut unique = Vec::new();
        for path in object.previews {
            let kind = match mime(&path) {
                Some("image/emf" | "image/x-emf") => Image::Emf,
                Some("image/wmf" | "image/x-wmf") => Image::Wmf,
                Some("image/png") => Image::Png,
                _ => return Err(format!("Unsupported Office preview type at {path}")),
            };
            match owners.insert(path.clone(), index) {
                Some(owner) if owner != index => {
                    return Err(format!("Different drawings share the preview at {path}"));
                }
                Some(_) => (),
                None => unique.push((path, kind)),
            }
        }
        if let Some(Candidate::Ole(existing)) = result.get_mut(index) {
            existing.previews.extend(unique);
        } else {
            result.push(Candidate::Ole(Target {
                storage: object.storage,
                previews: unique,
            }));
        }
    }
    Ok(result)
}

// Normalize only the in-memory copy used for relationship lookups. Keep
// the original XML (including its declaration and byte order) in the ZIP.
fn utf16_little_endian(bytes: &[u8]) -> Option<bool> {
    match bytes {
        [0xff, 0xfe, ..] | [b'<', 0, ..] => Some(true),
        [0xfe, 0xff, ..] | [0, b'<', ..] => Some(false),
        _ => None,
    }
}

fn decode_xml(bytes: Vec<u8>, name: &str) -> Result<String, String> {
    let invalid = || format!("Invalid or unsupported XML encoding in {name}");
    let (text, encoding) = match utf16_little_endian(&bytes) {
        Some(little) => {
            let (pairs, rest) = bytes.as_chunks::<2>();
            if !rest.is_empty() {
                return Err(invalid());
            }
            let words = pairs.iter().map(|&pair| {
                if little {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            });
            let text = char::decode_utf16(words)
                .collect::<Result<String, _>>()
                .map_err(|_| invalid())?;
            (text, if little { "UTF-16LE" } else { "UTF-16BE" })
        }
        None => (String::from_utf8(bytes).map_err(|_| invalid())?, "UTF-8"),
    };
    // roxmltree accepts an encoding attribute but expects UTF-8 input.
    if let Some(prolog) = text.trim_start_matches('\u{feff}').strip_prefix("<?xml")
        && prolog.starts_with(char::is_whitespace)
        && let Some((declaration, _)) = prolog.split_once("?>")
        && let Some((_, value)) = declaration.split_once("encoding")
    {
        let value = value
            .trim_start()
            .strip_prefix('=')
            .ok_or_else(invalid)?
            .trim_start();
        let quote = if value.starts_with('"') { '"' } else { '\'' };
        let declared = value
            .strip_prefix(quote)
            .and_then(|v| v.split_once(quote))
            .ok_or_else(invalid)?
            .0;
        if !declared.eq_ignore_ascii_case(encoding)
            && !(encoding.starts_with("UTF-16") && declared.eq_ignore_ascii_case("UTF-16"))
        {
            return Err(invalid());
        }
    }
    Ok(text)
}

#[derive(Debug)]
struct WordParts {
    xml: office_objects::Xml,
    names: HashSet<String>,
    utf16: HashMap<String, bool>,
}

#[derive(Debug)]
struct Scan<'a> {
    archive: Archive<'a>,
    objects: Vec<Candidate>,
    word: Option<WordParts>,
}

fn inspect(bytes: &[u8]) -> Result<Scan<'_>, String> {
    if bytes.len() > MAX_PACKAGE || !bytes.starts_with(b"PK\x03\x04") {
        return Err("Choose an unencrypted DOCX, PPTX or XLSX no larger than 128 MB".into());
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
    if archive.offset() != 0 || archive.len() > 16_384 {
        return Err("Unsupported or oversized Office package".into());
    }
    archive.validate_header_consistency().map_err(zip_error)?;
    let mut xml = office_objects::Xml::new();
    let mut utf16 = HashMap::new();
    let mut names = HashSet::new();
    let (mut expanded, mut xml_size) = (0, 0);
    for i in 0..archive.len() {
        let file = archive.by_index(i).map_err(zip_error)?;
        let name = file.name().map_err(zip_error)?.into_owned();
        let lower = name.to_ascii_lowercase();
        let size = file.size();
        if file.encrypted()
            || file.is_symlink()
            || file.name_raw() != name.as_bytes()
            || name.contains(['\\', ':', '\0'])
            || name.len() > 1024
            || name
                .strip_suffix('/')
                .unwrap_or(&name)
                .split('/')
                .any(|s| matches!(s, "" | "." | ".."))
            || lower.starts_with("_xmlsignatures/")
            || lower.ends_with("/vbaproject.bin")
        {
            return Err(format!("Unsafe, encrypted or signed Office part {name}"));
        }
        if size > MAX_PART || expanded + size > MAX_EXPANDED {
            return Err("Office package exceeds the expanded size limit".into());
        }
        expanded += size;
        let is_xml = lower.ends_with(".xml") || lower.ends_with(".rels") || lower.ends_with(".vml");
        if is_xml && xml_size + size > MAX_PART {
            return Err("Office XML exceeds 64 MB".into());
        }
        let directory = file.is_dir();
        // Verify actual sizes and CRCs even for parts that will be raw-copied.
        let mut reader = file.take(size + 1);
        let mut buffer = Vec::new();
        let count = if is_xml {
            io::copy(&mut reader, &mut buffer)
        } else {
            io::copy(&mut reader, &mut io::sink())
        }
        .map_err(zip_error)?;
        if count != size || (directory && count != 0) {
            return Err(format!("Invalid Office part size at {name}"));
        }
        if is_xml {
            if let Some(little) = utf16_little_endian(&buffer) {
                utf16.insert(name.clone(), little);
            }
            let text = decode_xml(buffer, &name)?;
            xml_size += size.max(text.len() as u64);
            if xml_size > MAX_PART {
                return Err("Office XML exceeds 64 MB".into());
            }
            xml.insert(name.clone(), text);
        }
        if !directory && !names.insert(name.clone()) {
            return Err(format!("Duplicate Office part {name}"));
        }
    }
    let objects = targets(&xml, &names)?;
    let word = objects
        .iter()
        .any(|p| matches!(p, Candidate::Word { .. }))
        .then_some(WordParts { xml, names, utf16 });
    Ok(Scan {
        archive,
        objects,
        word,
    })
}

fn rewrite(
    mut archive: Archive<'_>,
    mut edits: HashMap<String, Vec<u8>>,
    added: BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, String> {
    if edits.is_empty() && added.is_empty() {
        return Ok(archive.into_inner().into_inner().to_vec());
    }
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    out.set_raw_comment(archive.comment().into())
        .map_err(zip_error)?;
    let mut expanded = 0;
    for i in 0..archive.len() {
        let file = archive.by_index_raw(i).map_err(zip_error)?;
        let name = file.name().map_err(zip_error)?;
        let edit = edits.remove(name.as_ref());
        expanded += edit
            .as_ref()
            .map_or(file.size(), |bytes| bytes.len() as u64);
        if expanded > MAX_EXPANDED {
            return Err("Updated Office document exceeds the expanded size limit".into());
        }
        if let Some(bytes) = edit {
            out.start_file(name, file.options()).map_err(zip_error)?;
            out.write_all(&bytes).map_err(zip_error)?;
        } else {
            out.raw_copy_file(file).map_err(zip_error)?;
        }
    }
    if !edits.is_empty() {
        return Err("A required Office part is missing".into());
    }
    let changed_controls = !added.is_empty();
    for (name, bytes) in added {
        expanded += bytes.len() as u64;
        if expanded > MAX_EXPANDED {
            return Err("Updated Office document exceeds the expanded size limit".into());
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .map_err(zip_error)?;
        out.write_all(&bytes).map_err(zip_error)?;
    }
    let bytes = out.finish().map_err(zip_error)?.into_inner();
    if bytes.len() > MAX_PACKAGE {
        return Err("Updated Office document exceeds 128 MB".into());
    }
    // A Word control edit grows the package. Recheck the record, part and XML
    // budgets and resolve active relationships before publishing the copy.
    if changed_controls {
        inspect(&bytes)?;
    }
    Ok(bytes)
}

enum Source {
    Word {
        image: String,
        record: Box<office_record::Record>,
        picture: office_picture::Picture,
    },
    Ole {
        target: Target,
        frame_pt: [f32; 2],
    },
    Picture {
        image: String,
        fallback: Option<String>,
        picture: office_picture::Picture,
    },
}

struct Original {
    source: Source,
    view: Option<View>,
    digest: [u8; 32],
}

pub(super) struct Package<'a> {
    archive: Archive<'a>,
    word: Option<WordParts>,
    originals: Vec<Original>,
    documents: Vec<Document>,
    pub(super) unverified_pictures: usize,
    /// One-based drawing numbers, in the same order as the change report.
    pub(super) native_only: Vec<usize>,
}

fn storage(archive: &mut Archive<'_>, path: &str) -> Result<Vec<u8>, String> {
    let file = archive.by_name(path).map_err(zip_error)?;
    let mut bytes = Vec::new();
    file.take(MAX_PART)
        .read_to_end(&mut bytes)
        .map_err(zip_error)?;
    Ok(bytes)
}

// A skipped shared drawing could retain a label assigned to a different
// structure later in this file. Report that file at preview, without
// rejecting routine shared bitmaps that carry no ReShiki snapshot.
fn check_shared(path: &str, bytes: &[u8]) -> Result<(), String> {
    if let Some(Ok(_)) = reshiki::payload::read(bytes) {
        return Err(format!(
            "Cannot safely update shared ReShiki picture {path}. Check for hidden, cropped or conflicting copies."
        ));
    }
    Ok(())
}

pub(super) fn read(bytes: &[u8]) -> Result<Package<'_>, String> {
    let Scan {
        mut archive,
        objects: targets,
        word,
    } = inspect(bytes)?;
    let mut documents = Vec::with_capacity(targets.len());
    let mut originals = Vec::with_capacity(targets.len());
    let mut unverified_pictures = 0;
    let mut native_only = Vec::new();
    for candidate in targets {
        let (mut document, view, source) = match candidate {
            Candidate::Ole(target) => {
                let original = storage(&mut archive, &target.storage)?;
                let (native, frame) = office_storage::unpack(&original)
                    .map_err(|error| format!("Cannot read {}: {error}", target.storage))?;
                let document = Document::from_json(&native)?;
                let frame_pt =
                    frame.unwrap_or_else(|| reshiki::export::office_frame_points(&document));
                (
                    document,
                    View::read(&native),
                    Source::Ole { target, frame_pt },
                )
            }
            Candidate::Word { image, record } => {
                let (document, picture, source) =
                    office_picture::record_picture(&record, &storage(&mut archive, &image)?)?;
                if source == office_picture::WordSource::NativeOnly {
                    native_only.push(documents.len() + 1);
                }
                (
                    document,
                    View::read(&record.native),
                    Source::Word {
                        image,
                        record,
                        picture,
                    },
                )
            }
            Candidate::Protected(path) => {
                check_shared(&path, &storage(&mut archive, &path)?)?;
                continue;
            }
            Candidate::Picture {
                image,
                mime,
                fallback,
                shared,
            } => {
                let bytes = storage(&mut archive, &image)?;
                // Editable ReShiki SVGs start with a short root tag and
                // immediately carry the snapshot. Avoid inflating a separate
                // compatibility PNG just to reject a foreign SVG.
                if mime == office_picture::SVG {
                    let marker = b"<metadata><reshiki:drawing ";
                    let head = bytes.get(..1024).unwrap_or(&bytes);
                    if !head.windows(marker.len()).any(|window| window == marker) {
                        unverified_pictures += 1;
                        if shared {
                            check_shared(&image, &bytes)?;
                            if let Some(path) = &fallback {
                                check_shared(path, &storage(&mut archive, path)?)?;
                            }
                        }
                        continue;
                    }
                }
                let png = fallback
                    .as_deref()
                    .map(|name| storage(&mut archive, name))
                    .transpose()?;
                // Foreign pictures and stale or ambiguous snapshots have no
                // authority to change this file or consume a series number.
                let Ok(Some((document, picture))) = office_picture::read(
                    mime,
                    &bytes,
                    png.as_deref().map(|data| (office_picture::PNG, data)),
                ) else {
                    unverified_pictures += 1;
                    if shared {
                        check_shared(&image, &bytes)?;
                        if let (Some(path), Some(bytes)) = (&fallback, &png) {
                            check_shared(path, bytes)?;
                        }
                    }
                    continue;
                };
                (
                    document,
                    None,
                    Source::Picture {
                        image,
                        fallback,
                        picture,
                    },
                )
            }
        };
        // Compare like serializations so migrations or JSON formatting alone
        // never dirty an untouched placement.
        let digest = Sha256::digest(super::files::native_bytes(&mut document, view)?).into();
        documents.push(document);
        originals.push(Original {
            source,
            view,
            digest,
        });
    }
    Ok(Package {
        archive,
        word,
        originals,
        documents,
        unverified_pictures,
        native_only,
    })
}

impl Package<'_> {
    pub(super) fn has_objects(&self) -> bool {
        self.originals
            .iter()
            .any(|o| matches!(o.source, Source::Ole { .. }))
    }

    pub(super) fn documents_mut(&mut self) -> &mut [Document] {
        &mut self.documents
    }

    pub(super) fn write(
        mut self,
        settings: &crate::appearance::Settings,
    ) -> Result<Vec<u8>, String> {
        let mut edits = HashMap::new();
        let mut updates = Vec::new();
        let mut total = 0;
        let mut replace = |path: String, bytes: &[u8]| -> Result<(), String> {
            total += bytes.len() as u64;
            if bytes.len() as u64 > MAX_PART || total > MAX_EXPANDED {
                return Err("Updated Office drawings exceed the size limit".into());
            }
            edits.insert(path, bytes.to_vec());
            Ok(())
        };
        for (mut doc, original) in self.documents.into_iter().zip(self.originals) {
            let native = super::files::native_bytes(&mut doc, original.view)?;
            let digest: [u8; 32] = Sha256::digest(&native).into();
            if digest == original.digest {
                continue;
            }
            match original.source {
                Source::Word {
                    image,
                    record,
                    picture,
                } => {
                    let png = picture.write_record_png(&doc)?;
                    replace(image, &png)?;
                    // A deterministic UUIDv8 for this revision. Include the prior
                    // immutable record so returning to an old label creates a new ID.
                    let mut key = Sha256::new()
                        .chain_update(b"ReShiki Word numbering v1")
                        .chain_update(record.id.as_bytes())
                        .chain_update(digest)
                        .finalize();
                    let bytes: &mut [u8; 32] = key.as_mut();
                    bytes[6] = (bytes[6] & 0x0f) | 0x80;
                    bytes[8] = (bytes[8] & 0x3f) | 0x80;
                    let id = format!("{key:x}");
                    let new_id = format!(
                        "{}-{}-{}-{}-{}",
                        &id[..8],
                        &id[8..12],
                        &id[12..16],
                        &id[16..20],
                        &id[20..32]
                    );
                    let xml = record.encode_next(&new_id, &native, &png)?;
                    updates.push(office_word::Update {
                        old_id: record.id,
                        new_id,
                        xml,
                    });
                }
                Source::Picture {
                    image,
                    fallback,
                    picture,
                } => {
                    let (main, png) = picture.write(&doc)?;
                    replace(image, &main)?;
                    if let Some(name) = fallback {
                        replace(name, &png.ok_or("Missing Office PNG fallback")?)?;
                    }
                }
                Source::Ole { target, frame_pt } => {
                    let preview = reshiki::export::office_file_preview(
                        &doc,
                        settings.copy_paper(),
                        settings.copy_dpi.get(),
                        frame_pt,
                    )?;
                    let embedded = office_storage::repack(
                        &storage(&mut self.archive, &target.storage)?,
                        &native,
                        &preview.png,
                        &preview.metafile,
                        &preview.wmf,
                    )?;
                    replace(target.storage, &embedded)?;
                    for (name, kind) in target.previews {
                        let image = match kind {
                            Image::Emf => &preview.metafile,
                            Image::Png => &preview.png,
                            Image::Wmf => &preview.wmf,
                        };
                        replace(name, image)?;
                    }
                }
            }
        }
        let mut added = BTreeMap::new();
        if !updates.is_empty() {
            let word = self.word.ok_or("Missing Word document parts")?;
            office_word::append(&word.xml, &word.names, updates, &mut edits, &mut added)?;
            for (name, little) in word.utf16 {
                if let Some(bytes) = edits.get_mut(&name) {
                    // The leading BOM, if present, was retained by decode_xml.
                    *bytes = std::str::from_utf8(bytes)
                        .map_err(zip_error)?
                        .encode_utf16()
                        .flat_map(|c| {
                            if little {
                                c.to_le_bytes()
                            } else {
                                c.to_be_bytes()
                            }
                        })
                        .collect();
                }
            }
        }
        rewrite(self.archive, edits, added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use zip::write::SimpleFileOptions;

    fn scan(bytes: &[u8]) -> Result<(Archive<'_>, Vec<Candidate>), String> {
        inspect(bytes).map(|s| (s.archive, s.objects))
    }

    fn rewrite(archive: Archive<'_>, edits: HashMap<String, Vec<u8>>) -> Result<Vec<u8>, String> {
        super::rewrite(archive, edits, BTreeMap::new())
    }

    const A: &str = "word/embeddings/a.bin";
    const B: &str = "word/embeddings/b.bin";
    const PIC: &str = "word/media/first.wmf";
    const DOC: &str = "word/document.xml";
    const RELS: &str = "word/_rels/document.xml.rels";

    fn fixture(edit: impl FnOnce(&mut BTreeMap<&'static str, String>)) -> Vec<u8> {
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let pkg = "http://schemas.openxmlformats.org/package/2006/relationships";
        let mut doc = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{rel}" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:v="urn:schemas-microsoft-com:vml"><w:body>"#
        );
        for (shape, name) in [(1, "b"), (2, "a"), (3, "b")] {
            doc.push_str(&format!(r#"<w:object><v:shape id="s{shape}"><v:imagedata r:id="p{shape}"/></v:shape><o:OLEObject Type="Embed" ProgID="ReShiki.EmbeddedDrawing.1" ShapeID="s{shape}" r:id="{name}"/></w:object>"#));
        }
        doc.push_str("</w:body></w:document>");
        let mut parts = BTreeMap::from([
            (
                TYPES,
                format!(
                    r#"<Types xmlns="{CONTENT_TYPES}">
            <Default Extension="bin" ContentType="application/vnd.openxmlformats-officedocument.oleObject"/>
            <Default Extension="wmf" ContentType="image/x-wmf"/>
            <Default Extension="emf" ContentType="image/emf"/>
            <Default Extension="png" ContentType="image/png"/>
            <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
            </Types>"#
                ),
            ),
            (
                "_rels/.rels",
                format!(
                    r#"<Relationships xmlns="{pkg}"><Relationship Id="r1" Type="{rel}/officeDocument" Target="word/document.xml"/></Relationships>"#
                ),
            ),
            (DOC, doc),
            (
                RELS,
                format!(
                    r#"<Relationships xmlns="{pkg}">
                <Relationship Id="b" Type="{rel}/oleObject" Target="embeddings/b.bin"/>
                <Relationship Id="a" Type="{rel}/oleObject" Target="embeddings/a.bin"/>
                <Relationship Id="p1" Type="{rel}/image" Target="media/first.wmf"/>
                <Relationship Id="p2" Type="{rel}/image" Target="media/second.emf"/>
                <Relationship Id="p3" Type="{rel}/image" Target="media/third.png"/>
            </Relationships>"#
                ),
            ),
            (A, "untouched".into()),
            (B, "drawing".into()),
            (PIC, "wmf".into()),
            ("word/media/second.emf", "emf".into()),
            ("word/media/third.png", "png".into()),
            ("other.dat", "metadata".repeat(100)),
        ]);
        edit(&mut parts);
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer.set_comment("Example").unwrap();
        for (path, data) in parts {
            writer
                .start_file(
                    path,
                    SimpleFileOptions::default()
                        .compression_method(zip::CompressionMethod::Deflated),
                )
                .unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn compressed(archive: &mut Archive<'_>, name: &str) -> Vec<u8> {
        let i = archive.index_for_name(name).unwrap();
        let mut data = Vec::new();
        archive
            .by_index_raw(i)
            .unwrap()
            .read_to_end(&mut data)
            .unwrap();
        data
    }

    #[test]
    fn utf16_document_relationships_and_custom_parts_stay_byte_identical() {
        let input = fixture(|parts| {
            parts.insert(
                "customXml/item1.xml",
                "<entry>\u{5408}\u{6210} \u{1f604}</entry>".into(),
            );
        });
        let (mut archive, _) = scan(&input).unwrap();
        let mut changed = HashMap::new();
        for (path, encoding, little) in [
            (DOC, "UTF-16", true),
            (RELS, "utf-16be", false),
            ("customXml/item1.xml", "UTF-16", false),
        ] {
            let mut xml = format!("\u{feff}<?xml version=\"1.0\" encoding=\"{encoding}\"?>");
            archive
                .by_name(path)
                .unwrap()
                .read_to_string(&mut xml)
                .unwrap();
            let data = xml
                .encode_utf16()
                .flat_map(|word| {
                    if little {
                        word.to_le_bytes()
                    } else {
                        word.to_be_bytes()
                    }
                })
                .collect();
            changed.insert(path.to_owned(), data);
        }
        let input = rewrite(archive, changed.clone()).unwrap();
        let (archive, targets) = scan(&input).unwrap();
        assert_eq!(targets.len(), 2);
        assert!(matches!(&targets[0], Candidate::Ole(first) if first.storage == B));
        let output = rewrite(
            archive,
            HashMap::from([(B.to_owned(), b"replacement".to_vec())]),
        )
        .unwrap();
        let (mut output, _) = scan(&output).unwrap();
        for (name, bytes) in changed {
            let mut saved = Vec::new();
            output
                .by_name(&name)
                .unwrap()
                .read_to_end(&mut saved)
                .unwrap();
            assert_eq!(saved, bytes);
        }
    }

    #[test]
    fn invalid_utf16_and_mismatched_xml_declarations_are_rejected() {
        let xml = r#"<?xml version="1.0" encoding='UTF-16LE'?><entry/>"#;
        let encoded = xml.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode_xml(encoded, DOC).unwrap(), xml);
        assert!(decode_xml(xml.as_bytes().to_vec(), DOC).is_err());
        assert!(decode_xml(vec![0xfe, 0xff, 0], DOC).is_err());
        assert!(decode_xml(vec![0xff, 0xfe, 0, 0xd8], DOC).is_err());
    }

    #[test]
    fn unique_storages_in_published_order_and_raw_copy_of_all_other_parts() {
        let bytes = fixture(|_| {});
        let (mut original, objects) = scan(&bytes).unwrap();
        let [Candidate::Ole(first), Candidate::Ole(second)] = objects.as_slice() else {
            panic!("Expected two unique OLE drawings");
        };
        assert_eq!(first.storage, B);
        assert_eq!(second.storage, A);
        assert_eq!(
            first.previews,
            [
                (PIC.to_owned(), Image::Wmf),
                ("word/media/third.png".into(), Image::Png)
            ]
        );
        assert_eq!(second.previews[0].1, Image::Emf);
        assert_eq!(rewrite(original.clone(), HashMap::new()).unwrap(), bytes);
        let edits = HashMap::from([
            (B.into(), b"updated drawing".to_vec()),
            (PIC.into(), b"new wmf".to_vec()),
            ("word/media/third.png".into(), b"new png".to_vec()),
        ]);
        let updated = rewrite(original.clone(), edits.clone()).unwrap();
        let (mut output, _) = scan(&updated).unwrap();
        assert_eq!(original.comment(), output.comment());
        assert_eq!(original.len(), output.len());
        for i in 0..original.len() {
            let name = original.name_for_index(i).unwrap().unwrap().into_owned();
            if let Some(expected) = edits.get(&name) {
                let mut data = Vec::new();
                output
                    .by_name(&name)
                    .unwrap()
                    .read_to_end(&mut data)
                    .unwrap();
                assert_eq!(&data, expected);
            } else {
                assert_eq!(
                    compressed(&mut original, &name),
                    compressed(&mut output, &name)
                );
            }
        }
    }

    const WORD: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/office-numbering/two-figures.docx"
    ));

    const CONTROLS: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/office-numbering/word-addin.docx"
    ));

    #[test]
    fn word_addin_edits_only_active_drawings_and_preserves_history_and_frames() {
        let settings = crate::appearance::Settings::default();
        let mut package = read(CONTROLS).unwrap();
        assert!(!package.has_objects());
        assert_eq!(package.documents.len(), 2);
        assert_eq!(package.unverified_pictures, 0);
        assert!(package.native_only.is_empty());
        let mut series = reshiki::compound_numbers::CompoundSeries::new(1).unwrap();
        for (doc, old) in package.documents_mut().iter_mut().zip(["2", "1"]) {
            assert_eq!(doc.compound_numbers[0].text, old);
            assert_eq!(
                series
                    .apply(doc, Default::default(), Default::default())
                    .unwrap()
                    .updated,
                1
            );
        }
        let output = package.write(&settings).unwrap();
        let mut before = read(CONTROLS).unwrap();
        let mut after = read(&output).unwrap();
        assert_eq!(after.originals.len(), 2);
        assert_eq!(after.native_only, [1, 2]);
        assert_eq!(before.archive.len() + 6, after.archive.len());
        let mut expected = decode_xml(storage(&mut before.archive, DOC).unwrap(), DOC).unwrap();
        for (i, (old, new)) in before.originals.iter().zip(&after.originals).enumerate() {
            let (
                Source::Word {
                    record: a,
                    image: old_path,
                    ..
                },
                Source::Word {
                    record: b, image, ..
                },
            ) = (&old.source, &new.source)
            else {
                panic!("Expected Word add-in controls")
            };
            assert_eq!(old_path, image);
            assert_ne!(a.id, b.id);
            assert_eq!(a.object_id, b.object_id);
            assert_eq!(a.control_id, b.control_id);
            assert_ne!(a.png, b.png);
            assert_eq!(&a.png[16..24], &b.png[16..24]);
            assert_eq!(storage(&mut after.archive, image).unwrap(), b.png);
            assert_eq!(
                after.documents[i].compound_numbers[0].text,
                (i + 1).to_string()
            );
            expected = expected.replace(&a.id, &b.id);
        }
        assert_eq!(
            storage(&mut after.archive, DOC).unwrap(),
            expected.as_bytes()
        );
        for i in 0..before.archive.len() {
            let name = before
                .archive
                .name_for_index(i)
                .unwrap()
                .unwrap()
                .into_owned();
            if !matches!(
                name.as_str(),
                TYPES | RELS | DOC | "word/media/image1.png" | "word/media/image2.png"
            ) {
                assert_eq!(
                    compressed(&mut before.archive, &name),
                    compressed(&mut after.archive, &name),
                    "{name}"
                );
            }
        }
        let mut same = reshiki::compound_numbers::CompoundSeries::new(1).unwrap();
        for doc in after.documents_mut() {
            assert_eq!(
                same.apply(doc, Default::default(), Default::default())
                    .unwrap()
                    .updated,
                0
            );
        }
        assert_eq!(after.write(&settings).unwrap(), output);
    }

    #[test]
    fn word_addin_rejects_moved_owner_stale_picture_and_wrong_revision() {
        let (mut archive, _) = scan(CONTROLS).unwrap();
        let body = decode_xml(storage(&mut archive, DOC).unwrap(), DOC).unwrap();
        let active = read(CONTROLS).unwrap();
        let Source::Word { record, .. } = &active.originals[0].source else {
            panic!()
        };
        let record_path = active
            .word
            .as_ref()
            .unwrap()
            .xml
            .iter()
            .find(|(name, text)| name.starts_with("customXml/") && text.contains(&record.id))
            .unwrap();
        let wrong_revision = record_path.1.replace("revision=\"", "revision=\"0");
        let other = storage(&mut archive, "word/media/image2.png").unwrap();
        for (name, bytes, reason) in [
            (
                DOC,
                body.replace("107780401", "107780499").into_bytes(),
                "control no longer matches",
            ),
            ("word/media/image1.png", other, "differs from"),
            (
                record_path.0.as_str(),
                wrong_revision.into_bytes(),
                "ReShiki",
            ),
        ] {
            let input =
                rewrite(archive.clone(), HashMap::from([(name.to_owned(), bytes)])).unwrap();
            let error = read(&input)
                .err()
                .expect("An uncertain drawing must not claim a number");
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn word_addin_edits_preserve_utf16_and_inactive_unowned_records() {
        let (mut archive, _) = scan(CONTROLS).unwrap();
        let mut changes = HashMap::new();
        for (name, little) in [(DOC, true), (RELS, false), (TYPES, false)] {
            let xml = decode_xml(storage(&mut archive, name).unwrap(), name).unwrap();
            let text = format!("\u{feff}{}", xml.replace("UTF-8", "UTF-16"));
            let bytes = text
                .encode_utf16()
                .flat_map(|code| {
                    if little {
                        code.to_le_bytes()
                    } else {
                        code.to_be_bytes()
                    }
                })
                .collect();
            changes.insert(name.to_owned(), bytes);
        }
        let history = "customXml/item1.xml";
        let mut inactive = decode_xml(storage(&mut archive, history).unwrap(), history).unwrap();
        let range = roxmltree::Document::parse(&inactive)
            .unwrap()
            .root_element()
            .attribute_node("owner")
            .unwrap()
            .range_value();
        inactive.replace_range(range, "");
        changes.insert(history.into(), inactive.as_bytes().to_vec());
        let input = rewrite(archive, changes).unwrap();
        let mut package = read(&input).unwrap();
        let mut series = reshiki::compound_numbers::CompoundSeries::new(11).unwrap();
        series
            .apply(
                &mut package.documents[0],
                Default::default(),
                Default::default(),
            )
            .unwrap();
        let output = package
            .write(&crate::appearance::Settings::default())
            .unwrap();
        let mut updated = read(&output).unwrap();
        assert_eq!(updated.documents[0].compound_numbers[0].text, "11");
        assert_eq!(updated.documents[1].compound_numbers[0].text, "1");
        assert_eq!(
            storage(&mut updated.archive, history).unwrap(),
            inactive.as_bytes()
        );
        for (name, little) in [(DOC, true), (RELS, false), (TYPES, false)] {
            let part = storage(&mut updated.archive, name).unwrap();
            assert_eq!(utf16_little_endian(&part), Some(little));
            assert!(decode_xml(part, name).unwrap().starts_with('\u{feff}'));
        }
    }

    fn ole(original: &Original) -> (&Target, [f32; 2]) {
        let Source::Ole { target, frame_pt } = &original.source else {
            panic!("Expected a Windows OLE drawing");
        };
        (target, *frame_pt)
    }

    #[test]
    fn windows_object_keeps_its_frame_and_refreshes_all_caches_offline() {
        let settings = crate::appearance::Settings::default();
        let mut package = read(WORD).unwrap();
        assert_eq!(package.documents.len(), 2);
        let (target, frame) = ole(&package.originals[1]);
        let embedded = target.storage.clone();
        let media = target.previews[0].0.clone();
        let mut series = reshiki::compound_numbers::CompoundSeries::new(11).unwrap();
        let moved = series
            .apply(
                &mut package.documents[1],
                Default::default(),
                Default::default(),
            )
            .unwrap();
        assert_eq!(moved.updated, 2);
        let output = package.write(&settings).unwrap();
        let (mut before, _) = scan(WORD).unwrap();
        let (mut after, _) = scan(&output).unwrap();
        assert_eq!(before.len(), after.len());
        // Includes the body, VML frames, relationship IDs, the other object
        // and its preview. Unedited parts retain their compressed bytes.
        for i in 0..before.len() {
            let name = before.name_for_index(i).unwrap().unwrap().into_owned();
            let same = compressed(&mut before, &name) == compressed(&mut after, &name);
            assert_eq!(same, name != embedded && name != media, "{name}");
        }
        let old = storage(&mut before, &embedded).unwrap();
        let new = storage(&mut after, &embedded).unwrap();
        let stream = |bytes: &[u8], name: &str| {
            let mut file = cfb::CompoundFile::open_strict(Cursor::new(bytes)).unwrap();
            let mut buffer = Vec::new();
            file.open_stream(name)
                .unwrap()
                .read_to_end(&mut buffer)
                .unwrap();
            buffer
        };
        for name in [
            "ReShiki.Drawing",
            "ReShiki.Preview",
            "ReShiki.Metafile",
            "\x02OlePres000",
        ] {
            assert_ne!(stream(&old, name), stream(&new, name), "{name}");
        }
        assert_eq!(stream(&old, "\x01CompObj"), stream(&new, "\x01CompObj"));
        let old_image = storage(&mut before, &media).unwrap();
        let new_image = storage(&mut after, &media).unwrap();
        assert_eq!(&old_image[24..40], &new_image[24..40]);
        assert_eq!(stream(&new, "ReShiki.Metafile"), new_image);
        let (native, extent) = office_storage::unpack(&new).unwrap();
        assert_eq!(extent, Some(frame));
        assert_eq!(
            Document::from_json(&native).unwrap().compound_numbers.len(),
            2
        );
        assert_eq!(read(&output).unwrap().write(&settings).unwrap(), output);
    }

    #[test]
    fn office_file_updates_only_the_edited_drawing_and_its_sidecars() {
        use reshiki::document::Point;
        let mut doc = Document::default();
        let a = doc.add_atom("C", Point::default());
        let b = doc.add_atom("C", Point::new(84., 0.));
        doc.add_bond(a, b, 1, "plain");
        let view = Some(View {
            center: Point::new(1., 2.),
            zoom: 1.25,
        });
        let native = doc.file_json_with_view(view).unwrap();
        let settings = crate::appearance::Settings::default();
        let mut base = read(WORD).unwrap();
        let (target, frame) = ole(&base.originals[0]);
        let raw = storage(&mut base.archive, &target.storage).unwrap();
        let preview = reshiki::export::office_file_preview(
            &doc,
            settings.copy_paper(),
            settings.copy_dpi.get(),
            frame,
        )
        .unwrap();
        let storage =
            office_storage::repack(&raw, &native, &preview.png, &preview.metafile, &preview.wmf)
                .unwrap();
        let zip = fixture(|_| {});
        let (archive, _) = scan(&zip).unwrap();
        let input = rewrite(
            archive,
            HashMap::from([(A.into(), storage.clone()), (B.into(), storage.clone())]),
        )
        .unwrap();
        assert_eq!(read(&input).unwrap().write(&settings).unwrap(), input);
        let mut package = read(&input).unwrap();
        assert_eq!(package.documents_mut().len(), 2);
        let frame = ole(&package.originals[0]).1;
        reshiki::compound_numbers::number(
            &mut package.documents_mut()[0],
            &[a, b],
            Default::default(),
        )
        .unwrap();
        let output = package.write(&settings).unwrap();
        let (mut zip, _) = scan(&output).unwrap();
        let mut part = |name: &str| {
            let mut bytes = Vec::new();
            zip.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
            bytes
        };
        assert_eq!(part(A), storage);
        assert_eq!(part("word/media/second.emf"), b"emf");
        let (updated, saved_frame) = office_storage::unpack(&part(B)).unwrap();
        assert_eq!(saved_frame, Some(frame));
        assert_eq!(ole(&read(&output).unwrap().originals[0]).1, frame);
        assert_eq!(View::read(&updated), view);
        let numbered = Document::from_json(&updated).unwrap();
        assert_eq!(numbered.compound_numbers.len(), 1);
        assert_eq!(numbered.atoms.len(), 2);
        let wmf = part(PIC);
        let png = part("word/media/third.png");
        assert!(wmf.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a]));
        assert!(png.starts_with(b"\x89PNG"));
        // Placeable WMF coordinates and EMF frame are in 0.01 mm for
        // this small drawing. PNG can round each dimension up one pixel.
        assert_eq!(&wmf[10..12], &preview.metafile[32..34]);
        assert_eq!(&wmf[12..14], &preview.metafile[36..38]);
        let px = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as f32;
        assert!((px(16) * frame[1] - px(20) * frame[0]).abs() <= frame[0].max(frame[1]));
    }

    // Start with both real Windows objects. Insert a PNG before the first,
    // an SVG with an untagged fallback between them and a standalone SVG last.
    fn mixed_word() -> Vec<u8> {
        word_with_repeats(false)
    }

    fn word_with_repeats(repeat: bool) -> Vec<u8> {
        use reshiki::{
            document::Point,
            export::{self, Background},
            payload,
        };
        let (mut archive, _) = scan(WORD).unwrap();
        let drawing = |element| {
            let mut doc = Document::default();
            let a = doc.add_atom("C", Point::default());
            let b = doc.add_atom(element, Point::new(42., 0.));
            doc.add_bond(a, b, 1, "plain");
            reshiki::compound_numbers::number(&mut doc, &[a, b], Default::default()).unwrap();
            doc
        };
        let first = drawing("F");
        let other = drawing("Br");
        let picture = |doc: &Document, format: &str, editable: bool| {
            let data = payload::encode(doc).unwrap();
            export::clipboard_figure_with_drawing(
                doc,
                format,
                Background::Transparent,
                144,
                editable.then_some(data.as_slice()),
            )
            .unwrap()
            .bytes
        };
        let media = [
            ("last.svg", picture(&first, "svg", true)),
            ("pair.png", picture(&other, "png", false)),
            ("pair.svg", picture(&other, "svg-office", true)),
            ("ordinary.png", picture(&first, "png", false)),
            ("first.png", picture(&first, "png", true)),
            // A plain picture using an EMF with no associated OLE placement.
            (
                "ordinary.emf",
                storage(&mut archive, "word/media/image1.emf").unwrap(),
            ),
        ];
        let mut text = |name| String::from_utf8(storage(&mut archive, name).unwrap()).unwrap();
        let mut body = text(DOC);
        let mut rels = text(RELS);
        let types=text(TYPES).replace("</Types>",r#"<Default Extension="png" ContentType="image/png"/><Default Extension="svg" ContentType="image/svg+xml"/></Types>"#);
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        for (name, _) in &media {
            rels=rels.replace("</Relationships>",&format!(r#"<Relationship Id="{name}" Type="{rel}/image" Target="media/{name}"/></Relationships>"#));
        }
        let inline = |id, name: &str| {
            let svg = if name == "pair.png" {
                r#"<a:extLst><a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="pair.svg"/></a:ext></a:extLst>"#
            } else {
                ""
            };
            format!(
                r#"<w:p><w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
                <wp:extent cx="958000" cy="850000"/><wp:docPr id="{id}" name="Picture {id}"/>
                <a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
                <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
                <pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
                <pic:nvPicPr><pic:cNvPr id="{id}" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr>
                <pic:blipFill><a:blip r:embed="{name}">{svg}</a:blip><a:stretch><a:fillRect/></a:stretch></pic:blipFill>
                <pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="958000" cy="850000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>
                </pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
            )
        };
        body = body
            .replacen(
                "</w:p>",
                &format!(
                    "</w:p>{}{}",
                    inline(22, "pair.png"),
                    inline(23, "ordinary.emf")
                ),
                1,
            )
            .replace(
                "<w:body>",
                &format!(
                    "<w:body>{}{}",
                    inline(20, "first.png"),
                    inline(21, "ordinary.png")
                ),
            )
            .replace("</w:body>", &format!("{}</w:body>", inline(24, "last.svg")));
        if repeat {
            body = body.replace(
                "</w:body>",
                &format!(
                    "{}{}{}</w:body>",
                    inline(25, "first.png"),
                    inline(26, "pair.png"),
                    inline(27, "ordinary.png")
                ),
            );
        }
        let edited = rewrite(
            archive,
            HashMap::from([
                (DOC.into(), body.into_bytes()),
                (RELS.into(), rels.into_bytes()),
                (TYPES.into(), types.into_bytes()),
            ]),
        )
        .unwrap();
        let mut writer = ZipWriter::new_append(Cursor::new(edited)).unwrap();
        for (name, bytes) in media {
            writer
                .start_file(format!("word/media/{name}"), SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn mixed_word_pictures_and_ole_keep_placement_order_and_frames() {
        // Repeat both a standalone picture and an exact SVG/PNG pair at
        // the end. Their first occurrences must still set series order.
        let input = word_with_repeats(true);
        let settings = crate::appearance::Settings::default();
        assert_eq!(read(&input).unwrap().write(&settings).unwrap(), input);
        let mut package = read(&input).unwrap();
        let mut series = reshiki::compound_numbers::CompoundSeries::new(7).unwrap();
        assert_eq!(package.documents_mut().len(), 5);
        assert_eq!(package.unverified_pictures, 1, "ordinary PNG");
        for doc in package.documents_mut() {
            series
                .apply(doc, Default::default(), Default::default())
                .unwrap();
        }
        let output = package.write(&settings).unwrap();
        let mut reopened = read(&output).unwrap();
        let labels: Vec<_> = reopened
            .documents_mut()
            .iter()
            .map(|d| {
                let mut labels: Vec<_> =
                    d.compound_numbers.iter().map(|c| c.text.as_str()).collect();
                labels.sort_unstable();
                labels
            })
            .collect();
        assert_eq!(
            labels,
            [vec!["7"], vec!["8"], vec!["9"], vec!["10", "8"], vec!["7"]]
        );
        let (mut before, _) = scan(&input).unwrap();
        let (mut after, _) = scan(&output).unwrap();
        for name in [
            DOC,
            RELS,
            TYPES,
            "word/media/ordinary.emf",
            "word/media/ordinary.png",
        ] {
            assert_eq!(
                compressed(&mut before, name),
                compressed(&mut after, name),
                "{name}"
            );
        }
        for name in ["first.png", "pair.svg", "pair.png", "last.svg"] {
            let path = format!("word/media/{name}");
            let new = storage(&mut after, &path).unwrap();
            assert_ne!(storage(&mut before, &path).unwrap(), new);
            let drawing = reshiki::payload::read(&new).unwrap().unwrap();
            assert_eq!(
                drawing.compound_numbers[0].text,
                if name.starts_with("pair") { "9" } else { "7" }
            );
        }
        assert_eq!(reopened.write(&settings).unwrap(), output);
    }

    #[test]
    fn protected_use_of_shared_native_picture_warns_before_numbering() {
        let input = word_with_repeats(true);
        for (id, part) in [(25, "first.png"), (26, "pair.svg"), (27, "ordinary.png")] {
            let (mut archive, _) = scan(&input).unwrap();
            let body = String::from_utf8(storage(&mut archive, DOC).unwrap()).unwrap();
            let body = body.replace(
                &format!(r#"<wp:docPr id="{id}""#),
                &format!(r#"<wp:docPr hidden="1" id="{id}""#),
            );
            let changed =
                rewrite(archive, HashMap::from([(DOC.into(), body.into_bytes())])).unwrap();
            if id == 27 {
                assert_eq!(read(&changed).unwrap().documents.len(), 5);
            } else {
                let warning = read(&changed).err().unwrap();
                assert!(
                    warning.contains("shared ReShiki picture") && warning.contains(part),
                    "{warning}"
                );
            }
        }
    }

    #[tokio::test]
    async fn mixed_file_preview_distinguishes_unchanged_pictures_from_skipped_files() {
        use reshiki::compound_numbers::{CompoundSeries, SeriesScope};
        use std::sync::{Arc, atomic::AtomicBool};

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Mixed.docx");
        let bytes = word_with_repeats(true);
        std::fs::write(&file, &bytes).unwrap();
        let plan = super::super::files::preview(
            vec![file.clone()],
            CompoundSeries::new(7).unwrap(),
            SeriesScope::Existing,
            Default::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .unwrap();
        assert_eq!(plan.summary.drawings, 5);
        assert_eq!(plan.summary.skipped, 0);
        assert_eq!(plan.summary.changed_files, 1);
        assert!(
            plan.details
                .iter()
                .any(|line| line.contains("Mixed.docx · 1 picture left unchanged"))
        );
        assert_eq!(std::fs::read(file).unwrap(), bytes);
    }

    #[test]
    fn a_stale_untagged_fallback_excludes_the_pair_without_losing_ole() {
        let input = mixed_word();
        let (mut archive, _) = scan(&input).unwrap();
        let png = "word/media/pair.png";
        let svg = "word/media/pair.svg";
        let source = storage(&mut archive, png).unwrap();
        let mut reader = png::Decoder::new(source.as_slice()).read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut data).unwrap();
        // Same size, DPI and background, but one independently edited pixel.
        let offset = (data.len() / 8) * 4;
        data[offset..offset + 4].copy_from_slice(&[240, 0, 211, 255]);
        let mut changed = Vec::new();
        let mut encoder = png::Encoder::new(&mut changed, info.width, info.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_pixel_dims(reader.info().pixel_dims);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&data)
            .unwrap();
        let stale = rewrite(archive, HashMap::from([(png.into(), changed)])).unwrap();
        let mut package = read(&stale).unwrap();
        assert_eq!(package.documents_mut().len(), 4);
        assert_eq!(
            package.unverified_pictures, 2,
            "ordinary PNG and stale SVG pair"
        );
        let mut series = reshiki::compound_numbers::CompoundSeries::new(7).unwrap();
        series
            .apply(
                &mut package.documents_mut()[1],
                Default::default(),
                Default::default(),
            )
            .unwrap();
        let output = package
            .write(&crate::appearance::Settings::default())
            .unwrap();
        let (mut before, _) = scan(&stale).unwrap();
        let (mut after, _) = scan(&output).unwrap();
        assert_ne!(stale, output);
        for name in [svg, png] {
            assert_eq!(compressed(&mut before, name), compressed(&mut after, name));
        }
    }

    #[test]
    fn slides_and_sheets_use_published_order_and_refresh_each_content_preview() {
        let slides = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/office-numbering/two-figures.pptx"
        ));
        let sheets = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/office-numbering/two-figures.xlsx"
        ));
        let settings = crate::appearance::Settings::default();
        for (bytes, prefix) in [(slides.as_slice(), "ppt"), (sheets.as_slice(), "xl")] {
            let mut package = read(bytes).unwrap();
            // Owner part 2 appears first in each document. A filename sort
            // accidentally starts with ethylamine, reversing both assignments.
            assert_eq!(package.documents.len(), 2);
            assert_eq!(package.documents[0].compound_numbers.len(), 1);
            assert_eq!(package.documents[1].compound_numbers.len(), 2);
            let (target, frame) = ole(&package.originals[1]);
            assert_eq!(
                target.storage,
                format!("{prefix}/embeddings/oleObject2.bin")
            );
            let mut media = vec![(format!("{prefix}/media/image2.png"), Image::Png)];
            if prefix == "xl" {
                media.push(("xl/media/image2.emf".to_owned(), Image::Emf));
            }
            assert_eq!(target.previews, media);
            let embedded = target.storage.clone();

            let mut series = reshiki::compound_numbers::CompoundSeries::new(11).unwrap();
            for (doc, count) in package.documents_mut().iter_mut().zip([1, 2]) {
                let edits = series
                    .apply(doc, Default::default(), Default::default())
                    .unwrap();
                assert_eq!(edits.updated, count);
            }
            let output = package.write(&settings).unwrap();
            let (mut before, _) = scan(bytes).unwrap();
            let (mut after, _) = scan(&output).unwrap();
            assert_eq!(before.len(), after.len());
            for i in 0..before.len() {
                let name = before.name_for_index(i).unwrap().unwrap().into_owned();
                let edited = name.starts_with(&format!("{prefix}/media/"))
                    || name.starts_with(&format!("{prefix}/embeddings/"));
                assert_eq!(
                    compressed(&mut before, &name) != compressed(&mut after, &name),
                    edited,
                    "{name}"
                );
            }
            let new = storage(&mut after, &embedded).unwrap();
            let (native, saved_frame) = office_storage::unpack(&new).unwrap();
            assert_eq!(saved_frame, Some(frame));
            let parsed: serde_json::Value = serde_json::from_slice(&native).unwrap();
            assert_eq!(parsed["compound_numbers"][0]["text"], "12");
            assert_eq!(parsed["compound_numbers"][1]["text"], "11");
            let mut file = cfb::CompoundFile::open_strict(Cursor::new(&new)).unwrap();
            for (name, kind) in media {
                let stream = if kind == Image::Png {
                    "ReShiki.Preview"
                } else {
                    "ReShiki.Metafile"
                };
                let mut data = Vec::new();
                file.open_stream(stream)
                    .unwrap()
                    .read_to_end(&mut data)
                    .unwrap();
                assert_eq!(data, storage(&mut after, &name).unwrap(), "{name}");
            }
            assert_eq!(read(&output).unwrap().write(&settings).unwrap(), output);
        }
    }

    #[test]
    fn refuses_shared_previews_invalid_paths_and_signed_packages() {
        let bytes = fixture(|files| {
            let rels = files.get_mut(RELS).unwrap();
            *rels = rels.replace("second.emf", "first.wmf");
        });
        assert!(scan(&bytes).unwrap_err().contains("share the preview"));
        for path in [
            "_xmlsignatures/sig1.xml",
            "../hidden",
            "/absolute",
            "word/embeddings/A.bin",
            "word/vbaProject.bin",
        ] {
            assert!(
                scan(&fixture(|files| {
                    files.insert(path, "<x/>".into());
                }))
                .is_err(),
                "{path}"
            );
        }
        for (owner, before, after) in [
            (TYPES, "image/emf", "image/gif"),
            (
                TYPES,
                "image/emf",
                "application/vnd.openxmlformats-package.digital-signature-xmlsignature+xml",
            ),
            (
                "_rels/.rels",
                "/officeDocument",
                "/digital-signature/origin",
            ),
            (
                DOC,
                "<w:document",
                r#"<!DOCTYPE root [<!ENTITY x "foo">]><w:document"#,
            ),
        ] {
            assert!(
                scan(&fixture(|files| {
                    let s = files.get_mut(owner).unwrap();
                    *s = s.replace(before, after);
                }))
                .is_err()
            );
        }
        assert!(scan(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1").is_err());
    }

    #[test]
    fn refuses_encrypted_corrupt_duplicate_and_oversized_entries() {
        let bytes = fixture(|_| {});
        let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let file = archive.by_name(A).unwrap();
        let local = file.header_start() as usize;
        let central = file.central_header_start() as usize;
        let mut encrypted = bytes.clone();
        encrypted[local + 6] |= 1;
        encrypted[central + 8] |= 1;
        assert!(scan(&encrypted).is_err());
        let mut corrupt = bytes.clone();
        corrupt[file.data_start().unwrap() as usize] ^= 255;
        assert!(scan(&corrupt).is_err());
        let mut duplicate = bytes.clone();
        for pos in [local + 30, central + 46] {
            duplicate[pos..pos + A.len()].copy_from_slice(B.as_bytes());
        }
        assert!(scan(&duplicate).is_err());
        let mut huge = bytes.clone();
        for pos in [local + 22, central + 24] {
            huge[pos..pos + 4].copy_from_slice(&(MAX_PART as u32 + 1).to_le_bytes());
        }
        assert!(scan(&huge).is_err());
    }
}
