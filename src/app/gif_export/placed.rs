//! Options, timing and rendering for a placed reaction-path export.
use super::*;
use crate::app::models3d::thumbnail::raster_animation_frame;
use iced::widget::{checkbox, column};
use reshiki::{
    canvas_theme::CanvasTheme,
    document::Point,
    graphics::{
        Graphic,
        path_animation::{frame_primitives, frame_solids, style_growth},
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Background {
    #[default]
    White,
    Dark,
    Transparent,
}
impl Background {
    pub(super) fn rgb(self) -> Option<[u8; 3]> {
        match self {
            Self::White => Some([255; 3]),
            Self::Dark => Some([22, 24, 27]),
            Self::Transparent => None,
        }
    }
    pub(super) fn preferred(self) -> Format {
        if self == Self::Transparent {
            return Format::Glb;
        }
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        return Format::Mp4;
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        return Format::Gif;
    }
}

pub(super) fn edit(
    action: &Action,
    options: &mut Options,
    format: &mut Format,
    source: &PathSource,
    mp4_available: Option<bool>,
) -> bool {
    match *action {
        Action::Background(bg) => {
            options.background = bg;
            *format = if bg != Background::Transparent && mp4_available == Some(false) {
                Format::Gif
            } else {
                bg.preferred()
            };
        }
        Action::Format(f) => {
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            if f == Format::Mp4 && mp4_available != Some(true) {
                return true;
            }
            if f == options.background.preferred() || f == Format::Gif {
                *format = f;
            }
        }
        Action::Turntable(turn) => options.turntable = turn,
        Action::Orbital(on) => options.orbital = on && source.has_orbital(),
        Action::Plot(on) => options.plot = on && source.has_energy(),
        Action::Transparent(_) => {}
        _ => return false,
    }
    true
}

pub(super) fn controls(source: &PathSource, dialog: &Dialog) -> Element<'static, Message> {
    let o = dialog.options;
    let raster = dialog.format != Format::Glb;
    let multi = matches!(dialog.source.motion, Motion::Orbitals(_));
    let mut rows = column![choice(
        "Motion",
        &[
            (
                "path-movie",
                "Reaction path",
                !o.turntable,
                Action::Turntable(false)
            ),
            (
                "path-turn",
                "360° turn",
                o.turntable,
                Action::Turntable(true)
            )
        ]
    )]
    .spacing(10);
    if raster {
        let label = if source.has_orbital() {
            format!("Include orbital ({})", orbital_estimate(source, dialog))
        } else {
            "Include orbital".into()
        };
        let orbital = checkbox(o.orbital && source.has_orbital())
            .label(label)
            .size(15)
            .text_size(12)
            .on_toggle_maybe(
                source
                    .has_orbital()
                    .then_some(|on| Message::GifExport(Action::Orbital(on))),
            );
        let orbital: Element<'static, Message> = if source.has_orbital() {
            crate::app::workspace::hover_hint(
                orbital,
                "Estimated from a 480 px Claisen export. Molecule size and computer speed affect the time.",
                iced::widget::tooltip::Position::Bottom,
            ).into()
        } else {
            orbital.into()
        };
        let has_readout = source.has_energy() && (multi || !o.turntable);
        let energy = checkbox(o.plot && has_readout)
            .label("Energy readout")
            .size(15)
            .text_size(12)
            .on_toggle_maybe(has_readout.then_some(|on| Message::GifExport(Action::Plot(on))));
        let content = row![text("Content").size(12).width(90)];
        let content = if multi {
            content
        } else {
            content.push(orbital)
        };
        rows = rows.push(content.push(energy).spacing(8).align_y(Alignment::Center));
    }
    rows = rows.push(choice(
        "Background",
        &[
            (Background::White, "White", "path-white"),
            (Background::Dark, "Dark", "path-dark"),
            (Background::Transparent, "Transparent", "path-clear"),
        ]
        .map(|(bg, label, id)| (id, label, bg == o.background, Action::Background(bg))),
    ));
    let preferred = o.background.preferred();
    let title = match preferred {
        Format::Glb => "3D model (GLB) ★",
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        Format::Mp4 if dialog.mp4_available == Some(true) => "MP4 ★",
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        Format::Mp4 => "MP4",
        Format::Gif => "GIF",
    };
    let mut formats = vec![(
        preferred.extension(),
        title,
        dialog.format == preferred,
        Action::Format(preferred),
    )];
    if preferred != Format::Gif {
        formats.push((
            "gif",
            "GIF",
            dialog.format == Format::Gif,
            Action::Format(Format::Gif),
        ));
    }
    rows = rows.push(choice_if("Format", &formats, |_action| {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        if matches!(_action, Action::Format(Format::Mp4)) {
            return dialog.mp4_available == Some(true);
        }
        true
    }));
    #[cfg(any(windows, target_os = "linux"))]
    if o.background != Background::Transparent
        && let Some(note) = mp4_availability_note(dialog.mp4_available)
    {
        rows = rows.push(text(note).size(12).style(muted_text));
    }
    if raster {
        rows = rows.push(choice(
            "Size",
            &[
                (480, "480 px", "gif-480"),
                (720, "720 px", "gif-720"),
                (1080, "1080 px", "gif-1080"),
            ]
            .map(|(n, label, id)| (id, label, n == o.size, Action::Size(n))),
        ));
    }
    let summary = if o.turntable {
        let duration = if multi {
            6. / o.multi.speed(&dialog.source)
        } else {
            6.
        };
        format!("One full turn · {duration} s · TS‡")
    } else {
        format!("{} · {} · {FPS} fps", source.route(), dialog.source.mode)
    };
    rows = rows.push(text(summary).size(12).style(muted_text));
    if multi {
        rows = rows.push(text(super::BOX_VIEW).size(12).style(muted_text));
    }
    let note = match dialog.format {
        Format::Glb if multi => "Each model includes its selected orbital.",
        Format::Glb => {
            "Molecule only. PowerPoint: Insert → 3D Models, then 3D Model → Scenes → Scene 1."
        }
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        Format::Mp4 => "H.264 video.",
        Format::Gif if o.background == Background::Transparent && o.orbital => {
            "The orbital is opaque on a transparent GIF background."
        }
        Format::Gif if o.background == Background::Transparent => {
            "GIF uses a transparent background and up to 256 colors per frame."
        }
        Format::Gif => "GIF uses up to 256 colors per frame.",
    };
    rows.push(text(note).size(12).style(muted_text)).into()
}

#[cfg(any(windows, target_os = "linux"))]
pub(super) fn mp4_availability_note(available: Option<bool>) -> Option<&'static str> {
    match available {
        Some(true) => None,
        #[cfg(windows)]
        None => Some("Checking H.264 availability…"),
        #[cfg(target_os = "linux")]
        None => Some("Checking ffmpeg availability…"),
        #[cfg(windows)]
        Some(false) => Some("MP4 needs the Media Feature Pack · use GIF"),
        #[cfg(target_os = "linux")]
        Some(false) => Some("Install ffmpeg to export MP4"),
    }
}

/// Approximate cold-mesh and painting costs from the release Claisen export at 480 px.
/// A turn needs one mesh but a fresh view for each frame. A stationary return pass reuses its ink.
fn orbital_estimate(path: &PathSource, dialog: &Dialog) -> String {
    let options = dialog.options;
    let mut sequence = dialog.source.sequence(options);
    let total = sequence.len();
    sequence.sort_unstable();
    sequence.dedup();
    let distinct = sequence.len();
    let samples = distinct.min(path.orbital_samples());
    let views = if options.turntable || path.animation.turn {
        total
    } else {
        distinct
    };
    let seconds = samples as f32 * 0.9 + views as f32 * 0.4;
    if seconds < 60. {
        format!("≈{} s", ((seconds / 5.).round() as usize).max(1) * 5)
    } else {
        format!("≈{} min", (seconds / 60.).round() as usize)
    }
}

pub(super) fn sequence(
    path: &PathSource,
    turntable: bool,
    mode: PlaybackMode,
    speed: f32,
) -> Vec<usize> {
    let a = &path.animation;
    if turntable {
        return vec![a.ts; 6 * FPS];
    }
    path_sequence(path, mode, speed, FPS)
}

pub(super) fn path_sequence(
    path: &PathSource,
    mode: PlaybackMode,
    speed: f32,
    sample_rate: usize,
) -> Vec<usize> {
    let a = &path.animation;
    let len = a.frames();
    let last = len.saturating_sub(1);
    let ts = if path.reversed() { last - a.ts } else { a.ts };
    let mut frames = encode::irc_frames_at_rate(len, ts, mode, speed, sample_rate);
    if path.reversed() {
        for i in &mut frames {
            *i = last - *i;
        }
    }
    frames
}

pub(super) fn spin(
    path: &PathSource,
    mode: PlaybackMode,
    speed: f32,
    turntable: bool,
    frames: usize,
) -> f32 {
    if turntable {
        60.
    } else if path.animation.turn && mode != PlaybackMode::Once {
        360. * FPS as f32 / frames.max(1) as f32
    } else if path.animation.turn {
        3. * speed / PATH_FRAME_SECONDS
    } else {
        0.
    }
}

pub(super) fn render(
    path: &PathSource,
    source: &Source,
    options: Options,
    format: Format,
    sequence: &[usize],
    work: &Work,
    destination: &Path,
) -> Result<bool, String> {
    let spin = spin(
        path,
        source.mode,
        source.speed,
        options.turntable,
        sequence.len(),
    );
    if format == Format::Glb {
        return save_glb(path, &source.doc, sequence, spin, work, destination);
    }
    let energy = options.plot && !options.turntable;
    let mut draw = artwork(
        path,
        drawing_document(source, options.background),
        options,
        format,
        spin,
        work,
        Point::new(360., if energy { 330. } else { 360. }),
        if energy { 626. } else { 696. },
    );
    let render = |i: usize, index: usize| {
        let artwork = draw(i, index)?;
        #[cfg(test)]
        let start = std::time::Instant::now();
        let annotation = if energy {
            let readout = path.readout(index).ok_or("Missing path energy.")?;
            text_line(&readout, 360., 680., 20., options.background)
        } else {
            String::new()
        };
        let pixels = raster_animation_frame(
            frame_svg(&artwork, options.background, &annotation)?,
            u32::from(options.size),
            720.,
            true,
        );
        #[cfg(test)]
        work.paint_nanos
            .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        pixels
    };
    save_raster(
        source,
        options,
        format,
        sequence,
        spin,
        work,
        destination,
        render,
    )
}

pub(super) fn drawing_document(source: &Source, background: Background) -> Document {
    Document {
        canvas_theme: if background == Background::Dark {
            CanvasTheme::Dark
        } else {
            CanvasTheme::Light
        },
        color_theme: source.doc.color_theme,
        custom_theme: source.doc.custom_theme.clone(),
        drawing_style: source.doc.drawing_style.clone(),
        ..Document::default()
    }
}

/// Prepare one independent orbital/molecule view. Its meshes survive camera
/// turns, while finished encoded frames are reused by the shared frame cache.
pub(super) struct PreparedArtwork {
    pub(super) reach: f32,
    pub(super) orbitals:
        std::collections::HashMap<usize, crate::app::xtb::ts::path_animation::export::Meshes>,
    pub(super) geometry: std::collections::HashMap<usize, reshiki::graphics::EnergyProfileGeometry>,
}

impl PreparedArtwork {
    fn empty(path: &PathSource) -> Self {
        Self {
            reach: path.animation.reach * style_growth(&path.animation),
            orbitals: Default::default(),
            geometry: Default::default(),
        }
    }
}

/// Fit the complete selected trajectory once, including the full orbital
/// surface. A bounding sphere keeps the same scale through every camera turn.
pub(super) fn prepare_artwork(
    path: &PathSource,
    sequence: &[usize],
    work: &Work,
) -> Result<PreparedArtwork, String> {
    let mut prepared = PreparedArtwork::empty(path);
    let indices: std::collections::BTreeSet<_> = sequence.iter().copied().collect();
    for index in indices {
        if work.state.load(Relaxed) == CANCELED {
            return Err("The animation export was canceled.".into());
        }
        let geometry = path.geometry(index)?;
        #[cfg(test)]
        let start = std::time::Instant::now();
        let (_, meshes) = path.orbital(index, &mut prepared.orbitals)?;
        #[cfg(test)]
        work.mesh_nanos
            .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        prepared.reach = prepared
            .reach
            .max(
                reshiki::graphics::path_animation::frame_reach(&geometry, path.animation.style)
                    .ok_or("Invalid orbital-path geometry.")?,
            )
            .max(orbital_reach(&geometry, &meshes)?);
        prepared.geometry.insert(index, geometry);
    }
    Ok(prepared)
}

/// Match the 3D view's heavy-atom center, including the all-hydrogen fallback.
pub(super) fn orbital_reach(
    geometry: &reshiki::graphics::EnergyProfileGeometry,
    meshes: &[reshiki::models3d::surface::mesh::Mesh; 2],
) -> Result<f32, String> {
    let numbers = &geometry.frame.numbers;
    let positions = &geometry.frame.positions_angstrom;
    if numbers.len() != positions.len() || positions.is_empty() {
        return Err("Invalid orbital-path geometry.".into());
    }
    let heavy = numbers.iter().any(|&number| number != 1);
    let count = numbers
        .iter()
        .filter(|&&number| !heavy || number != 1)
        .count() as f32;
    let center = numbers
        .iter()
        .zip(positions)
        .filter(|(number, _)| !heavy || **number != 1)
        .fold([0.; 3], |[cx, cy, cz], (_, point)| {
            let [x, y, z] = point.map(|v| v as f32 / count);
            [cx + x, cy + y, cz + z]
        });
    meshes
        .iter()
        .flat_map(|mesh| &mesh.positions)
        .try_fold(0_f32, |reach, point| {
            let distance = point
                .iter()
                .zip(center)
                .map(|(&a, b)| (a - b).powi(2))
                .sum::<f32>()
                .sqrt();
            if distance.is_finite() {
                Ok(reach.max(distance))
            } else {
                Err("The orbital surface has invalid coordinates.".into())
            }
        })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn artwork<'a>(
    path: &'a PathSource,
    doc: Document,
    options: Options,
    format: Format,
    spin: f32,
    work: &'a Work,
    center: Point,
    side: f32,
) -> impl FnMut(usize, usize) -> Result<Vec<reshiki::scene::Primitive>, String> + 'a {
    artwork_prepared(
        path,
        doc,
        options,
        format,
        spin,
        work,
        center,
        side,
        PreparedArtwork::empty(path),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn artwork_prepared<'a>(
    path: &'a PathSource,
    doc: Document,
    options: Options,
    format: Format,
    spin: f32,
    work: &'a Work,
    center: Point,
    side: f32,
    prepared: PreparedArtwork,
) -> impl FnMut(usize, usize) -> Result<Vec<reshiki::scene::Primitive>, String> + 'a {
    #[cfg(not(test))]
    let _ = work;
    let mut animation = path.animation.clone();
    animation.card = false;
    if !prepared.geometry.is_empty() {
        // The trajectory fit includes the selected style and orbital. Store it
        // in the ball-and-stick units expected by the shared frame renderer.
        animation.reach = prepared.reach / style_growth(&animation);
    }
    animation.reach /= path.zoom;
    let graphic = Graphic::path_animation(1, center, side, side, animation);
    let mut cached = None;
    let mut orbital_cache = prepared.orbitals;
    let mut geometries = prepared.geometry;
    move |i, index| {
        let animation = graphic
            .path_animation
            .as_deref()
            .ok_or("Missing path animation")?;
        if cached.as_ref().is_none_or(|(last, _, _)| *last != index) {
            #[cfg(test)]
            let start = std::time::Instant::now();
            let mut figure = options
                .orbital
                .then(|| path.orbital(index, &mut orbital_cache))
                .transpose()?;
            #[cfg(test)]
            work.mesh_nanos
                .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
            if format == Format::Gif
                && options.background == Background::Transparent
                && let Some((figure, _)) = &mut figure
            {
                figure.look.opacity = 100;
            }
            let geometry = match geometries.remove(&index) {
                Some(geometry) => geometry,
                None => path.geometry(index)?,
            };
            cached = Some((index, geometry, figure));
        }
        #[cfg(test)]
        let start = std::time::Instant::now();
        let (_, geometry, figure) = cached.as_ref().ok_or("Missing geometry.")?;
        let deg = spin * i as f32 / FPS as f32;
        let rotation =
            reshiki::models3d::turn(animation.rotation, deg.to_radians() * 100., 0., false);
        let draw =
            |figure| frame_primitives(&graphic, animation, geometry, rotation, figure, false, &doc);
        let artwork = match figure {
            Some((figure, meshes)) => {
                reshiki::models3d::surface::draw::with_export_meshes(meshes.clone(), || {
                    draw(Some(figure))
                })
            }
            None => draw(None),
        };
        #[cfg(test)]
        work.paint_nanos
            .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        if artwork.is_empty() {
            return Err("The path frame has no visible artwork.".into());
        }
        Ok(artwork)
    }
}

pub(super) fn frame_svg(
    artwork: &[reshiki::scene::Primitive],
    background: Background,
    annotation: &str,
) -> Result<String, String> {
    let theme = if background == Background::Dark {
        CanvasTheme::Dark
    } else {
        CanvasTheme::Light
    };
    let svg = reshiki::scene::svg_part_on(
        artwork,
        Point::new(0., 0.),
        Point::new(720., 720.),
        theme,
        background.rgb(),
    );
    let (tag, body) = svg.split_once('>').ok_or("Invalid path frame SVG.")?;
    let body = body
        .strip_suffix("</svg>")
        .ok_or("Invalid path frame SVG.")?;
    let mut svg = format!("{tag}>");
    if let Some([r, g, b]) = background.rgb() {
        svg.push_str(&format!(
            r##"<rect width="720" height="720" fill="#{r:02x}{g:02x}{b:02x}"/>"##
        ));
    }
    svg.push_str(body);
    svg.push_str(annotation);
    svg.push_str("</svg>");
    Ok(svg)
}

pub(super) fn text_line(text: &str, x: f32, y: f32, size: f32, background: Background) -> String {
    let text = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let fill = if background == Background::Dark {
        "#eeeeee"
    } else {
        "#26282b"
    };
    format!(
        r#"<text x="{x}" y="{y}" font-family="sans-serif" font-size="{size}" text-anchor="middle" fill="{fill}">{text}</text>"#
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn save_raster(
    source: &Source,
    options: Options,
    format: Format,
    sequence: &[usize],
    spin: f32,
    work: &Work,
    destination: &Path,
    render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    // A changing view needs unique ink even when its geometry is held.
    let keys: std::borrow::Cow<'_, [usize]> = if spin == 0. {
        sequence.into()
    } else {
        (0..sequence.len()).collect::<Vec<_>>().into()
    };
    // These readouts follow geometry indices on holds and returns.
    let encoding = Options {
        plot: false,
        ..options
    };
    // The backend receives a unique key for turning frames, so translate it
    // back to the geometry index before invoking the shared drawing callback.
    let mut render = render;
    let render = |i, _key| {
        let &index = sequence.get(i).ok_or("Missing path frame.")?;
        render(i, index)
    };
    match format {
        Format::Gif => encode::save(destination, encoding, source.mode, &keys, work, render),
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        Format::Mp4 => mp4::save(destination, encoding, &keys, work, render),
        Format::Glb => Err("Invalid raster format.".into()),
    }
}

fn save_glb(
    path: &PathSource,
    doc: &Document,
    sequence: &[usize],
    spin: f32,
    work: &Work,
    destination: &Path,
) -> Result<bool, String> {
    let mut movie = reshiki::model_export::AnimatedGlb::default();
    let mut frame = 0;
    let mut poster = 0;
    for run in sequence.chunk_by(|a, b| a == b) {
        if work.state.load(Relaxed) == CANCELED {
            return Ok(false);
        }
        let &index = run.first().ok_or("Empty GLB frame group.")?;
        let solids = frame_solids(
            &path.geometry(index)?,
            doc,
            path.animation.style,
            path.animation.rotation,
        )?;
        let next = frame + run.len();
        let key = movie.frame(
            frame as f32 / FPS as f32,
            (next - 1) as f32 / FPS as f32,
            solids,
        )?;
        if index == path.animation.ts {
            poster = key;
        }
        frame = next;
        work.completed.store(frame, Relaxed);
    }
    let Some(bytes) = movie.finish(sequence.len() as f32 / FPS as f32, spin, poster, || {
        work.state.load(Relaxed) == CANCELED
    })?
    else {
        return Ok(false);
    };
    encode::commit(destination, &bytes, work)
}
