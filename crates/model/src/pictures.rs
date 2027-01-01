//! Self-contained pictures with a portable PNG preview. Windows EMF imports
//! additionally retain their original vectors. Storage is shared across Undo.
pub mod exchange;
use crate::{
    document::{Document, Point},
    graphics::{Graphic, GraphicKind},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use iced_core::Bytes;
use iced_core::image::Handle;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use reshiki_qcdata::compact::worker::{Base64, opened_bytes};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    io::{Cursor, Read as _},
    path::Path,
    sync::{Arc, OnceLock},
};

pub use reshiki_metafile::validate as emf_dimensions;
pub use reshiki_metafile::{MAX_BYTES, MAX_PIXELS, MAX_SIDE};
#[derive(Clone)]
pub struct Picture(Arc<Data>);
struct Data {
    png: Bytes,
    /// Original vector picture; PNG remains the portable viewing preview.
    emf: Option<(Bytes, reshiki_metafile::Dimensions)>,
    width: u32,
    height: u32,
    handle: Handle,
    flipped: OnceLock<Result<Handle, String>>,
}
impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("width", &self.0.width)
            .field("height", &self.0.height)
            .field("bytes", &self.0.png.len())
            .finish()
    }
}
impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.png == other.0.png && self.emf() == other.emf()
    }
}
impl Serialize for Picture {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some((emf, _)) = &self.0.emf {
            StoredMetafile {
                png: Base64(&self.0.png),
                emf: Base64(emf),
            }
            .serialize(serializer)
        } else {
            Base64(&self.0.png).serialize(serializer)
        }
    }
}
impl<'de> Deserialize<'de> for Picture {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (text, metafile) = match Stored::deserialize(deserializer)? {
            Stored::Png(text) => (text, None),
            Stored::Metafile(source) => (source.png, Some(source.emf)),
        };
        // Check the preview first, before allocating or decoding its metafile.
        let (png, from_worker) = match opened_bytes(&text, MAX_BYTES) {
            Some(png) => (png, true),
            None => (
                decode_base64_limited(&text).map_err(serde::de::Error::custom)?,
                false,
            ),
        };
        let metafile = metafile
            .as_deref()
            .map(|text| {
                opened_bytes(text, MAX_BYTES).map_or_else(|| decode_base64_limited(text), Ok)
            })
            .transpose()
            .map_err(serde::de::Error::custom)?;
        if from_worker {
            // The worker already decoded the source and wrote our canonical
            // PNG. Only read its dimensions when creating the editor handle.
            let (width, height) = ImageReader::with_format(Cursor::new(&png), ImageFormat::Png)
                .into_dimensions()
                .map_err(serde::de::Error::custom)?;
            let picture = Self::stored(png, width, height);
            return match metafile {
                Some(emf) => {
                    let dimensions = emf_dimensions(&emf).map_err(serde::de::Error::custom)?;
                    picture
                        .with_metafile(emf, dimensions)
                        .map_err(serde::de::Error::custom)
                }
                None => Ok(picture),
            };
        }
        if let Some(emf) = metafile {
            return Self::from_emf(&emf, &png).map_err(serde::de::Error::custom);
        }
        let (decoded, format) = decode(&png).map_err(serde::de::Error::custom)?;
        if format != ImageFormat::Png {
            return Err(serde::de::Error::custom("Stored pictures must be PNG"));
        }
        Self::from_decoded(decoded).map_err(serde::de::Error::custom)
    }
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Png(String),
    Metafile(StoredMetafile),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredMetafile<T = String> {
    png: T,
    emf: T,
}

/// The pictures of a drawing may store at most this many bytes and pixels.
pub const DRAWING_BYTES: usize = 64 * 1024 * 1024;
pub const DRAWING_PIXELS: u64 = 64_000_000;
pub(crate) const OVER_DRAWING_BUDGET: &str = "Drawing pictures exceed 64 MB or 64 million pixels";

/// Refuse a stored drawing whose pictures are over the drawing's budget from
/// their stored size and PNG headers alone, before any picture is decoded.
/// This reads the pictures and skips the rest of the drawing. A header it
/// cannot read, and a picture over its own limits, are left for the full read
/// to refuse: it stops there, so it decodes no more than the budget.
pub(crate) fn check_stored(json: &[u8]) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Drawing {
        #[serde(default)]
        graphics: Vec<Graphic>,
    }
    #[derive(Deserialize)]
    struct Graphic {
        #[serde(default)]
        picture: Option<Stored>,
    }
    let drawing: Drawing = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let (mut bytes, mut pixels) = (0_usize, 0_u64);
    for picture in drawing.graphics.iter().filter_map(|g| g.picture.as_ref()) {
        let (png, emf) = match picture {
            Stored::Png(png) => (png, ""),
            Stored::Metafile(stored) => (&stored.png, stored.emf.as_str()),
        };
        bytes += [png, emf]
            .map(|text| text.trim_end_matches('=').len() * 3 / 4)
            .iter()
            .sum::<usize>();
        // The signature and the size at the start of the first chunk.
        let header = png.get(..32).and_then(|head| STANDARD.decode(head).ok());
        if let Some(header) = header.filter(|h| h.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")) {
            let side = |at| {
                header
                    .get(at..at + 4)
                    .map_or(0, |b| b.iter().fold(0_u64, |n, b| n << 8 | u64::from(*b)))
            };
            let (width, height) = (side(16), side(20));
            // A picture over its own limits is refused, unread, by decoding.
            if width.max(height) <= u64::from(MAX_SIDE) && width * height <= MAX_PIXELS {
                pixels += width * height;
            }
        }
        if bytes > DRAWING_BYTES || pixels > DRAWING_PIXELS {
            return Err(OVER_DRAWING_BUDGET.into());
        }
    }
    Ok(())
}
fn decode_base64_limited(text: &str) -> Result<Vec<u8>, String> {
    if text.len() > MAX_BYTES.div_ceil(3) * 4 {
        return Err("Picture exceeds 16 MB".to_owned());
    }
    STANDARD.decode(text).map_err(|error| error.to_string())
}

/// Read a picture file with a bound on bytes consumed.
pub fn read_bounded(path: &Path, too_large: &str) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
        return Err(too_large.into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<(DynamicImage, ImageFormat), String> {
    decode_limited(bytes, None, MAX_PIXELS)
}
pub const RASTER_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "tif", "tiff", "webp"];
fn decode_limited(
    bytes: &[u8],
    expected: Option<ImageFormat>,
    remaining_pixels: u64,
) -> Result<(DynamicImage, ImageFormat), String> {
    if bytes.len() > MAX_BYTES {
        return Err("Picture exceeds 16 MB".into());
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let format = reader
        .format()
        .ok_or("Choose a PNG, JPEG, TIFF or WebP picture")?;
    if let Some(expected) = expected {
        if format != expected {
            return Err("Embedded picture bytes do not match their declared format".into());
        }
    } else if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Tiff | ImageFormat::WebP
    ) {
        return Err("Choose a PNG, JPEG, TIFF or WebP picture".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("Pictures can contain at most 16 million pixels".into());
    }
    if u64::from(width) * u64::from(height) > remaining_pixels {
        return Err("A drawing can contain at most 64 million picture pixels".into());
    }
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    image.apply_orientation(orientation);
    Ok((image, format))
}
impl Picture {
    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = read_bounded(path, "Choose a picture file no larger than 16 MB")?;
        Self::import(&bytes)
    }
    fn stored(bytes: Vec<u8>, width: u32, height: u32) -> Self {
        let png = Bytes::from(bytes.into_boxed_slice());
        let handle = Handle::from_bytes(png.clone());
        Self(Arc::new(Data {
            png,
            emf: None,
            width,
            height,
            handle,
            flipped: OnceLock::new(),
        }))
    }
    pub fn import(bytes: &[u8]) -> Result<Self, String> {
        let (image, _) = decode(bytes)?;
        Self::from_decoded(image)
    }
    /// Retain validated original EMF and the bounded native-playback preview.
    /// New EMF input is decoded by the isolated Windows worker; stored drawings
    /// can be reopened using their PNG preview on every platform.
    pub fn from_emf(emf: &[u8], png: &[u8]) -> Result<Self, String> {
        let dimensions = reshiki_metafile::validate(emf)?;
        if emf.len().saturating_add(png.len()) > MAX_BYTES {
            return Err("EMF and its preview exceed the 16 MB picture storage limit".into());
        }
        let (image, _) = decode_limited(png, Some(ImageFormat::Png), MAX_PIXELS)?;
        Self::from_decoded(image)?.with_metafile(emf.to_vec(), dimensions)
    }
    fn with_metafile(
        mut self,
        emf: Vec<u8>,
        dimensions: reshiki_metafile::Dimensions,
    ) -> Result<Self, String> {
        let data = Arc::get_mut(&mut self.0).ok_or("Picture storage is shared")?;
        if emf.len().saturating_add(data.png.len()) > MAX_BYTES {
            return Err("EMF and its preview exceed the 16 MB picture storage limit".into());
        }
        data.emf = Some((Bytes::from(emf), dimensions));
        Ok(self)
    }
    fn from_decoded(image: DynamicImage) -> Result<Self, String> {
        let (width, height) = (image.width(), image.height());
        let mut png = Cursor::new(Vec::new());
        image
            .into_rgba8()
            .write_to(&mut png, ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        let bytes = png.into_inner();
        if bytes.len() > MAX_BYTES {
            return Err("Decoded picture exceeds the 16 MB storage limit".into());
        }
        Ok(Self::stored(bytes, width, height))
    }
    pub fn width(&self) -> u32 {
        self.0.width
    }
    pub fn height(&self) -> u32 {
        self.0.height
    }
    pub fn png(&self) -> &[u8] {
        &self.0.png
    }
    pub fn emf(&self) -> Option<&[u8]> {
        self.0.emf.as_ref().map(|(bytes, _)| &**bytes)
    }
    pub fn stored_bytes(&self) -> usize {
        self.0.png.len() + self.0.emf.as_ref().map_or(0, |(bytes, _)| bytes.len())
    }
    /// Original insertion dimensions in world units, including an EMF's physical frame.
    pub fn intrinsic_size(&self) -> (f32, f32) {
        // Start at 300 dpi, capped at 100 mm wide/tall; handles change size later.
        let scale = (crate::style::DEFAULT.world(72. / 300.)).min(
            crate::style::DEFAULT.world(100. * 72. / 25.4)
                / (self.width().max(self.height()) as f32),
        );
        self.0
            .emf
            .as_ref()
            .map(|(_, size)| {
                (
                    crate::style::DEFAULT.world(size.width_pt),
                    crate::style::DEFAULT.world(size.height_pt),
                )
            })
            .unwrap_or((self.width() as f32 * scale, self.height() as f32 * scale))
    }
    /// Fit the preview's pixel aspect ratio within these dimensions.
    /// This uses preview pixels, including for pictures with retained EMF vectors.
    pub fn fit_within(&self, width: f32, height: f32) -> (f32, f32) {
        let scale = (width / self.width() as f32).min(height / self.height() as f32);
        (self.width() as f32 * scale, self.height() as f32 * scale)
    }
    /// An opaque copy for consumers that may discard alpha. Composite before
    /// encoding RGB so transparent black backgrounds cannot swallow line art.
    /// The stored picture (including its transparency) stays unchanged.
    pub fn png_on_white(&self) -> Result<Vec<u8>, String> {
        let (decoded, _) = decode(self.png())?;
        let rgba = decoded.into_rgba8();
        let rgb = image::RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
            let [r, g, b, a] = rgba.get_pixel(x, y).0;
            let alpha = u32::from(a);
            image::Rgb([r, g, b].map(|channel| {
                ((u32::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
            }))
        });
        let mut png = Cursor::new(Vec::new());
        rgb.write_to(&mut png, ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        let bytes = png.into_inner();
        if bytes.len() > MAX_BYTES {
            return Err("Opaque picture exceeds the 16 MB storage limit".into());
        }
        Ok(bytes)
    }
    pub fn handle(&self, flip: bool) -> Option<Handle> {
        if !flip {
            return Some(self.0.handle.clone());
        }
        self.0
            .flipped
            .get_or_init(|| {
                let (mut pixels, _) = decode(&self.0.png)?;
                pixels.apply_orientation(image::metadata::Orientation::FlipVertical);
                Ok(Handle::from_rgba(
                    self.width(),
                    self.height(),
                    pixels.into_rgba8().into_raw(),
                ))
            })
            .as_ref()
            .ok()
            .cloned()
    }
    pub fn graphic(&self, id: u64, center: Point) -> Graphic {
        let (width, height) = self.intrinsic_size();
        let mut graphic = Graphic::dragged(
            id,
            GraphicKind::Picture,
            center.offset(-width / 2., -height / 2.),
            center.offset(width / 2., height / 2.),
            Default::default(),
            Default::default(),
            false,
        );
        graphic.origin = center.offset(-width / 2., -height / 2.);
        graphic.axis_x = Point::new(width, 0.);
        graphic.axis_y = Point::new(0., height);
        graphic.picture = Some(self.clone());
        graphic
    }
    pub fn document(&self) -> Document {
        let mut doc = Document::default();
        doc.graphics.push(self.graphic(1, Point::default()));
        doc
    }
}

/// Resize around the picture's center, retaining rotation and reflection.
pub fn resize(graphic: &mut Graphic, width: f32, height: f32) -> Result<(), String> {
    graphic.validate()?;
    if graphic.picture.is_none()
        || !(0.01..=1_000_000.).contains(&width)
        || !(0.01..=1_000_000.).contains(&height)
    {
        return Err("Picture dimensions must be positive and finite".into());
    }
    let center = graphic.origin.offset(
        (graphic.axis_x.x + graphic.axis_y.x) / 2.,
        (graphic.axis_x.y + graphic.axis_y.y) / 2.,
    );
    let x = width / graphic.axis_x.distance(Point::default());
    let y = height / graphic.axis_y.distance(Point::default());
    let mut next = graphic.clone();
    next.axis_x = Point::new(graphic.axis_x.x * x, graphic.axis_x.y * x);
    next.axis_y = Point::new(graphic.axis_y.x * y, graphic.axis_y.y * y);
    next.origin = center.offset(
        -(next.axis_x.x + next.axis_y.x) / 2.,
        -(next.axis_x.y + next.axis_y.y) / 2.,
    );
    next.validate()?;
    *graphic = next;
    Ok(())
}

/// PNG clipboard images may carry publication resolution. Honor it instead of
/// treating a high-resolution drawing as a low-resolution photograph.
pub fn clipboard_document(bytes: &[u8]) -> Result<Document, String> {
    let picture = Picture::import(bytes)?;
    let mut doc = picture.document();
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        // Text chunks, such as an embedded ReShiki drawing, never affect size.
        decoder.set_ignore_text_chunk(true);
        let reader = decoder.read_info().map_err(|e| e.to_string())?;
        if let Some(dims) = reader
            .info()
            .pixel_dims
            .filter(|d| d.unit == png::Unit::Meter && d.xppu > 0 && d.yppu > 0)
            && let Some(g) = doc.graphics.first_mut()
        {
            let width = crate::style::DEFAULT
                .world(picture.width() as f32 * 72. / (dims.xppu as f32 * 0.0254));
            let height = crate::style::DEFAULT
                .world(picture.height() as f32 * 72. / (dims.yppu as f32 * 0.0254));
            resize(g, width, height)?;
        }
    }
    doc.validate()?;
    Ok(doc)
}

#[cfg(test)]
mod tests;
