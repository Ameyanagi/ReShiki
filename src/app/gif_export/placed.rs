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
        #[cfg(any(target_os = "macos", windows))]
        return Format::Mp4;
        #[cfg(not(any(target_os = "macos", windows)))]
        return Format::Gif;
    }
}

pub(super) fn edit(
    action: &Action,
    options: &mut Options,
    format: &mut Format,
    source: &PathSource,
) -> bool {
    match *action {
        Action::Background(bg) => {
            options.background = bg;
            *format = bg.preferred();
        }
        Action::Format(f) => {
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
        let orbital = checkbox(o.orbital && source.has_orbital())
            .label("Include orbital")
            .size(15)
            .text_size(12)
            .on_toggle_maybe(
                source
                    .has_orbital()
                    .then_some(|on| Message::GifExport(Action::Orbital(on))),
            );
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
        #[cfg(any(target_os = "macos", windows))]
        Format::Mp4 => "MP4 ★",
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
    rows = rows.push(choice("Format", &formats));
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
        Format::Glb => "3D molecule only. Animated GLB is not yet checked in PowerPoint.",
        #[cfg(any(target_os = "macos", windows))]
        Format::Mp4 => "H.264 video.",
        Format::Gif if o.background == Background::Transparent => {
            "GIF uses a transparent background and up to 256 colors per frame."
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        Format::Gif => "GIF is available for video export on Linux.",
        #[cfg(any(target_os = "macos", windows))]
        Format::Gif => "GIF uses up to 256 colors per frame.",
    };
    rows.push(text(note).size(12).style(muted_text)).into()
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
    let mut orbital_cache = None;
    let render = |i: usize, _key: usize| {
        let index = *sequence.get(i).ok_or("Missing path frame.")?;
        if cached.as_ref().is_none_or(|(last, _, _)| *last != index) {
            let figure = options
                .orbital
                .then(|| path.orbital(index, &mut orbital_cache))
                .transpose()?;
            cached = Some((index, path.geometry(index)?, figure));
        }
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
        raster_animation_frame(svg, u32::from(options.size), 720., true)
    };
    // A turning model has different ink even when two output frames hold the same geometry.
    let keys: std::borrow::Cow<'_, [usize]> = if spin == 0. {
        sequence.into()
    } else {
        (0..sequence.len()).collect::<Vec<_>>().into()
    };
    match format {
        Format::Gif => encode::save(destination, options, source.mode, &keys, work, render),
        #[cfg(any(target_os = "macos", windows))]
        Format::Mp4 => mp4::save(destination, options, &keys, work, render),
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
    let mut previous = None;
    let mut key_count = 0;
    let mut poster = 0;
    for (i, &index) in sequence.iter().enumerate() {
        if work.state.load(Relaxed) == CANCELED {
            return Ok(false);
        }
        if previous != Some(index) {
            let geometry = path.geometry(index)?;
            movie.frame(
                i as f32 / FPS as f32,
                frame_solids(
                    &geometry,
                    doc,
                    path.animation.style,
                    path.animation.rotation,
                )?,
            )?;
            if index == path.animation.ts {
                poster = key_count;
            }
            key_count += 1;
            previous = Some(index);
        }
        work.completed.store(i + 1, Relaxed);
    }
    let Some(bytes) = movie.finish(sequence.len() as f32 / FPS as f32, spin, poster, || {
        work.state.load(Relaxed) == CANCELED
    })?
    else {
        return Ok(false);
    };
    encode::commit(destination, &bytes, work)
}
