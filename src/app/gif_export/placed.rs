//! Options, timing and rendering for a placed reaction-path export.
use super::*;
use crate::app::models3d::thumbnail::raster_animation_frame;
use iced::widget::{checkbox, column};
use reshiki::{
    canvas_theme::CanvasTheme,
    document::Point,
    graphics::{
        Graphic,
        path_animation::{frame_primitives, frame_solids},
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
        let energy = checkbox(o.plot && !o.turntable && source.has_energy())
            .label("Energy readout")
            .size(15)
            .text_size(12)
            .on_toggle_maybe(
                (!o.turntable && source.has_energy())
                    .then_some(|on| Message::GifExport(Action::Plot(on))),
            );
        rows = rows.push(
            row![text("Content").size(12).width(90), orbital, energy]
                .spacing(8)
                .align_y(Alignment::Center),
        );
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
        Format::Glb => "GLB (3D) ★",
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
        "One full turn · 6 s · TS‡".into()
    } else {
        format!("{} · {} · {FPS} fps", source.route(), dialog.source.mode)
    };
    rows = rows.push(text(summary).size(12).style(muted_text));
    let note = match dialog.format {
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
    let len = a.frames();
    let last = len.saturating_sub(1);
    let ts = if path.reversed() { last - a.ts } else { a.ts };
    let mut frames = encode::irc_frames(len, ts, mode, speed);
    if path.reversed() {
        for i in &mut frames {
            *i = last - *i;
        }
    }
    frames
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
    let spin = if options.turntable {
        60.
    } else if path.animation.turn && source.mode != PlaybackMode::Once {
        360. * FPS as f32 / sequence.len().max(1) as f32
    } else if path.animation.turn {
        3. * source.speed / PATH_FRAME_SECONDS
    } else {
        0.
    };
    if format == Format::Glb {
        return save_glb(path, &source.doc, sequence, spin, work, destination);
    }
    // The movie background replaces the object's canvas card. Leave space below
    // the molecule only when an energy readout is requested.
    let energy = options.plot && !options.turntable;
    let mut animation = path.animation.clone();
    animation.card = false;
    let side = if energy { 626. } else { 696. };
    let graphic = Graphic::path_animation(
        1,
        Point::new(360., if energy { 330. } else { 360. }),
        side,
        side,
        animation,
    );
    let animation = graphic
        .path_animation
        .as_deref()
        .ok_or("Missing path animation")?;
    let theme = if options.background == Background::Dark {
        CanvasTheme::Dark
    } else {
        CanvasTheme::Light
    };
    let doc = Document {
        canvas_theme: theme,
        color_theme: source.doc.color_theme,
        custom_theme: source.doc.custom_theme.clone(),
        drawing_style: source.doc.drawing_style.clone(),
        ..Document::default()
    };
    let mut cached = None;
    let mut orbital_cache = std::collections::HashMap::new();
    let render = |i: usize, _key: usize| {
        let index = *sequence.get(i).ok_or("Missing path frame.")?;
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
            cached = Some((index, path.geometry(index)?, figure));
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
        if artwork.is_empty() {
            return Err("The path frame has no visible artwork.".into());
        }
        let svg = reshiki::scene::svg_part_on(
            &artwork,
            Point::new(0., 0.),
            Point::new(720., 720.),
            theme,
            options.background.rgb(),
        );
        let (tag, body) = svg.split_once('>').ok_or("Invalid path frame SVG.")?;
        let body = body
            .strip_suffix("</svg>")
            .ok_or("Invalid path frame SVG.")?;
        let mut svg = format!("{tag}>");
        if let Some([r, g, b]) = options.background.rgb() {
            svg.push_str(&format!(
                r##"<rect width="720" height="720" fill="#{r:02x}{g:02x}{b:02x}"/>"##
            ));
        }
        svg.push_str(body);
        if energy {
            let readout = path.readout(index).ok_or("Missing path energy.")?;
            let fill = if theme.is_dark() {
                "#eeeeee"
            } else {
                "#26282b"
            };
            svg.push_str(&format!(r#"<text x="360" y="680" font-family="sans-serif" font-size="20" text-anchor="middle" fill="{fill}">{readout}</text>"#));
        }
        svg.push_str("</svg>");
        let pixels = raster_animation_frame(svg, u32::from(options.size), 720., true);
        #[cfg(test)]
        work.paint_nanos
            .fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        pixels
    };
    // A turning model has different ink even when two output frames hold the same geometry.
    let keys: std::borrow::Cow<'_, [usize]> = if spin == 0. {
        sequence.into()
    } else {
        (0..sequence.len()).collect::<Vec<_>>().into()
    };
    // The placed readout follows the geometry index, including on the return pass.
    let encoding = Options {
        plot: false,
        ..options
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
