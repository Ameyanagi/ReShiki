use crate::canvas::Tool;
use iced::widget::canvas::{self, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Theme, mouse};
mod arrows;
mod bonds;
mod chrome;
mod commands;
mod rings;
mod tools;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Sun,
    Moon,
    ColorTiles(bool),
    TextAlign(reshiki::typography::TextAlign),
    LabelAlign(reshiki::abbreviations::LabelAlignment),
    Tool(Tool),
    IsotopeEnvelope,
    Ring(u8, bool),
    Arrow(reshiki::arrows::Preset),
    New,
    /// An outlined folder with a plus: create a GitHub folder.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub picker")
    )]
    NewFolder,
    Open,
    Save,
    SaveAs,
    Assistant(bool),
    Check,
    Cleanup,
    Trash,
    Copy,
    /// A pipette: the style panes' eyedropper color sampler.
    Eyedropper,
    Undo,
    Redo,
    Import,
    Export,
    Inspector,
    DockBottom,
    DockRight,
    Play,
    Pause,
    ChevronUp,
    ChevronDown,
    Close,
    Keyboard,
    Settings,
    More,
    Lock(bool),
    /// A cloud with an arrow up: GitHub.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub sign-in")
    )]
    Cloud,
    /// An eye: a GitHub repository the user may only read.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub sign-in")
    )]
    Eye,
    Search,
    /// Four squares, a list with branches and a page: the GitHub picker's
    /// Tiles and Tree views, and a file in its tree.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub sign-in")
    )]
    Tiles,
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub sign-in")
    )]
    Tree,
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub sign-in")
    )]
    File,
    /// A filled folder: a folder in the GitHub picker's tree.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub sign-in")
    )]
    Folder,
    /// A clock: a GitHub drawing's History.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "The browser editor has no GitHub sign-in")
    )]
    History,
    /// Shown under the molecule when inked; light when not.
    Pin,
    ModelStyle(reshiki::models3d::Style),
}
pub(super) struct Glyph(pub Icon, pub bool);
impl<Message> canvas::Program<Message> for Glyph {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut f = crate::canvas::layered::Frame::new(renderer, bounds.size()).with_theme(theme);
        self.paint(&mut f, theme);
        f.finish()
    }
}
impl Glyph {
    pub(super) fn paint(&self, f: &mut crate::canvas::layered::Frame<'_>, theme: &Theme) {
        let ink = if self.1 {
            theme.palette().text
        } else {
            crate::appearance::panel_colors(theme).disabled
        };
        // Layered frames transform the icon artwork for dark mode.
        let ink = crate::appearance::themed(theme, ink);
        match self.0 {
            Icon::ColorTiles(soft) => chrome::color_tiles(f, ink, soft),
            Icon::Trash => commands::trash(f, ink),
            Icon::Copy => commands::copy(f, ink),
            Icon::Eyedropper => {
                if let Ok(icon) = reshiki::line_icons::Icon::parse("eyedropper", EYEDROPPER_GLYPH) {
                    // The style panes draw it at 16, the toolbar icons at 24.
                    super::icon_browser::paint(f, ink, &icon, f.width().min(f.height()) / 24.);
                }
            }
            Icon::Sun => chrome::sun(f, ink),
            Icon::Moon => chrome::moon(f, ink),
            Icon::Keyboard => chrome::keyboard(f, ink),
            Icon::Settings => chrome::gear(f, ink),
            Icon::Tool(Tool::Chain(mode)) => tools::chain(f, ink, mode),
            Icon::Tool(Tool::Graphic(kind)) => tools::graphic(f, ink, kind),
            Icon::Tool(Tool::EditPoints) => tools::edit_points(f, ink),
            Icon::TextAlign(alignment) => chrome::text_align(f, ink, alignment),
            Icon::LabelAlign(alignment) => chrome::label_align(f, ink, alignment),
            Icon::Tool(Tool::Select) => tools::select(f, ink),
            Icon::Tool(Tool::Lasso) => tools::lasso(f, ink),
            Icon::Tool(Tool::Tilt) => tools::tilt(f, ink),
            Icon::IsotopeEnvelope => {
                let axis = Path::new(|path| {
                    path.move_to(Point::new(2.5, 3.));
                    path.line_to(Point::new(2.5, 20.5));
                    path.line_to(Point::new(22., 20.5));
                });
                f.stroke(&axis, Stroke::default().with_color(ink).with_width(1.5));
                for (x, top) in [(6.5, 11.), (10., 3.5), (13.5, 15.), (17., 7.), (20.5, 16.5)] {
                    f.stroke(
                        &Path::line(Point::new(x, top), Point::new(x, 19.5)),
                        Stroke::default().with_color(ink).with_width(1.8),
                    );
                }
            }
            Icon::Tool(Tool::MsScissors) => {
                for center in [Point::new(4.5, 13.5), Point::new(10.5, 19.5)] {
                    f.stroke(
                        &Path::circle(center, 3.1),
                        Stroke::default().with_color(ink).with_width(1.7),
                    );
                }
                line(f, ink, &[(7.5, 12.9), (12., 12.), (22., 10.)]);
                line(f, ink, &[(11.1, 16.5), (12., 12.), (14., 2.)]);
                f.fill(&Path::circle(Point::new(12., 12.), 1.6), ink);
                for x in [15., 17.5, 20., 22.5] {
                    f.fill(
                        &Path::circle(Point::new(x, 24. - x), 1.),
                        Color::from_rgb8(210, 42, 48),
                    );
                }
            }
            Icon::Tool(Tool::StretchBond { .. }) => {
                line(f, ink, &[(3., 12.), (21., 12.)]);
                line(f, ink, &[(7., 8.), (3., 12.), (7., 16.)]);
                line(f, ink, &[(17., 8.), (21., 12.), (17., 16.)]);
            }
            Icon::Tool(Tool::Bond(order)) => bonds::bond(f, ink, order),
            Icon::Tool(Tool::StyledBond(preset)) => bonds::styled_bond(f, ink, preset),
            Icon::Tool(Tool::Wedge) => bonds::wedge(f, ink),
            Icon::Tool(Tool::Hash) => bonds::hash(f, ink),
            Icon::Tool(Tool::Wavy) => bonds::wavy(f, ink),
            Icon::Tool(Tool::RingPreset(preset)) => rings::ring_preset(f, ink, preset),
            Icon::Ring(_, _) | Icon::Tool(Tool::Ring | Tool::Template) => {
                rings::ring(f, ink, self.0)
            }
            Icon::Arrow(_) | Icon::Tool(Tool::Arrow) => arrows::arrow(f, ink, self.0),
            Icon::Tool(Tool::Text) => tools::text(f, ink),
            Icon::Tool(Tool::Atom) => tools::atom(f, ink),
            Icon::Tool(Tool::Erase) => tools::erase(f, ink),
            Icon::Tool(Tool::Equipment) => tools::equipment(f, ink),
            Icon::Tool(Tool::Icons) => {
                if let Ok(icon) =
                    reshiki::line_icons::Icon::parse("icons", super::icon_browser::TOOL_GLYPH)
                {
                    super::icon_browser::paint(f, ink, &icon, 1.);
                }
            }
            Icon::New => commands::new_document(f, ink),
            Icon::NewFolder => commands::new_folder(f, ink),
            Icon::Open => commands::open(f, ink),
            Icon::Save => commands::save(f, ink),
            Icon::SaveAs => commands::save_as(f, ink),
            Icon::Assistant(working) => commands::assistant(f, ink, working),
            Icon::Check => commands::check(f, ink),
            Icon::Cleanup => commands::cleanup(f, ink),
            Icon::Undo | Icon::Redo => commands::undo_redo(f, ink, self.0),
            Icon::Import | Icon::Export => commands::import_export(f, ink, self.0),
            Icon::Inspector => commands::inspector(f, ink),
            Icon::DockBottom | Icon::DockRight => commands::dock(f, ink, self.0),
            Icon::Play => polygon(f, ink, &[(7., 5.), (19., 12.), (7., 19.)]),
            Icon::Pause => {
                for x in [6., 14.] {
                    polygon(f, ink, &[(x, 5.), (x + 4., 5.), (x + 4., 19.), (x, 19.)]);
                }
            }
            Icon::ChevronUp => line(f, ink, &[(6., 15.), (12., 9.), (18., 15.)]),
            Icon::ChevronDown => line(f, ink, &[(6., 9.), (12., 15.), (18., 9.)]),
            Icon::Close => {
                line(f, ink, &[(6., 6.), (18., 18.)]);
                line(f, ink, &[(18., 6.), (6., 18.)]);
            }
            Icon::More => chrome::more(f, ink),
            Icon::Lock(locked) => chrome::lock(f, ink, locked),
            Icon::Cloud => commands::cloud(f, ink),
            Icon::History => commands::history(f, ink),
            Icon::Eye => chrome::eye(f, ink),
            Icon::Search => chrome::search(f, ink),
            Icon::Tiles => chrome::tiles(f, ink),
            Icon::Tree => chrome::tree(f, ink),
            Icon::File => chrome::file(f, ink),
            Icon::Folder => chrome::folder(f),
            Icon::Pin => chrome::pin(f, ink),
            Icon::ModelStyle(style) => chrome::model_style(f, ink, style),
        }
    }
}

fn line(f: &mut crate::canvas::layered::Frame<'_>, ink: Color, points: &[(f32, f32)]) {
    let path = Path::new(|p| {
        if let Some((x, y)) = points.first() {
            p.move_to(Point::new(*x, *y));
        }
        for (x, y) in points.iter().skip(1) {
            p.line_to(Point::new(*x, *y));
        }
    });
    f.stroke(&path, Stroke::default().with_width(1.6).with_color(ink));
}

fn polygon(f: &mut crate::canvas::layered::Frame<'_>, ink: Color, points: &[(f32, f32)]) {
    let path = Path::new(|p| {
        if let Some((x, y)) = points.first() {
            p.move_to(Point::new(*x, *y));
        }
        for (x, y) in points.iter().skip(1) {
            p.line_to(Point::new(*x, *y));
        }
        p.close();
    });
    f.fill(&path, ink);
}

/// Tabler's "color-picker" (the eyedropper), on the 24-unit icon grid: the
/// style panes' color sampler button. See licenses/tabler-icons.
const EYEDROPPER_GLYPH: &str =
    "M11 7l6 6|M4 16l11.7 -11.7a1 1 0 0 1 1.4 0l2.6 2.6a1 1 0 0 1 0 1.4l-11.7 11.7h-4v-4";

#[cfg(test)]
mod pixel_tests;
