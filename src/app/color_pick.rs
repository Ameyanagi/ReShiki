//! The style panels' eyedropper: an armed stroke, fill, or stroke-settings
//! target whose next click on the drawing samples the color under the cursor
//! — the object's own resolved color, exact for solid fills and approximate
//! over overlaps and transparency — and applies it through the same
//! `GraphicChange` write-back path as a palette swatch. Bare canvas samples
//! the document background (`Paint::Paper`). The stroke-settings target
//! samples the object's line instead: its width and pattern, never its color.
use super::App;
use crate::canvas::Probe;
use reshiki::document::{Document, Point as World};
use reshiki::graphics::{GraphicChange, LinePattern};
use reshiki::palette::{Color as Paint, Palette};

#[cfg(test)]
mod tests;

/// The two style panels apply picks directly. A pick made inside the
/// color editor updates its preview until the user presses Apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Graphic,
    TextBackground,
    Studio,
}

/// The control waiting for the sample, named by the label above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Stroke,
    Fill,
    /// The border stroke settings: the line's width and pattern, not its
    /// color. The sample applies `GraphicChange::Width` and
    /// `GraphicChange::Pattern` together.
    StrokeSettings,
}

impl Field {
    /// The status hint while this field is armed.
    fn hint(self) -> &'static str {
        match self {
            Self::Stroke => "Click the drawing to pick the stroke color",
            Self::Fill => "Click the drawing to pick the fill color",
            Self::StrokeSettings => {
                "Click the drawing to copy its border stroke settings (line width and style)"
            }
        }
    }
}

/// The armed eyedropper: which pane's stroke, fill, or stroke-settings
/// control takes the next sample from the drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub pane: Pane,
    pub field: Field,
}

impl Pick {
    fn hint(self) -> &'static str {
        if self.pane == Pane::Studio {
            "Click the drawing to pick a color"
        } else {
            self.field.hint()
        }
    }
}

/// Pick the requested line or fill on a shape or caption background.
/// Otherwise use the object's displayed color, including element colors
/// on atom labels. Bare canvas and unfilled shapes show the paper.
fn sampled_paint(app: &App, probe: Probe, field: Field) -> Paint {
    let doc = &app.tab.doc;
    match probe {
        Probe::Graphic(id) => {
            doc.graphics
                .iter()
                .find(|graphic| graphic.id == id)
                .map_or(Paint::Paper, |graphic| {
                    // Only the color fields call this; a stroke-settings sample
                    // answers with the line, never a color.
                    if field == Field::Fill {
                        graphic.style.fill.unwrap_or(Paint::Paper)
                    } else {
                        graphic.style.stroke
                    }
                })
        }
        Probe::Bond(a, b) => doc
            .bonds
            .iter()
            .find(|bond| (bond.a == a && bond.b == b) || (bond.a == b && bond.b == a))
            .map_or(Paint::Ink, |bond| bond.color),
        Probe::Caption(id) => doc
            .annotations
            .iter()
            .find(|annotation| annotation.id == id)
            .map_or(Paint::Ink, |annotation| {
                // Only the color fields call this; a stroke-settings sample
                // answers with the line, never a color.
                match annotation
                    .background
                    .clone()
                    .filter(|background| !background.is_plain())
                {
                    // A painted background answers like the rectangle it is
                    // drawn as: the Fill field its fill (the paper through
                    // an unfilled box), the Stroke field its border color.
                    Some(background) if field == Field::Fill => {
                        background.style.fill.unwrap_or(Paint::Paper)
                    }
                    Some(background) => background.style.stroke,
                    None => annotation.format.style.color,
                }
            }),
        Probe::Arrow(id) => doc
            .arrows
            .iter()
            .find(|arrow| arrow.id == id)
            .map_or(Paint::Ink, |arrow| arrow.appearance().color),
        Probe::Atom(id) => doc.atom(id).map_or(Paint::Ink, |atom| app.atom_paint(atom)),
        Probe::Object => Paint::Ink,
        Probe::Canvas => Paint::Paper,
    }
}

/// The line a probe resolves to for the stroke-settings target: a shape
/// answers with its own width and pattern as they are — even a zero-width,
/// solid line; a caption with a painted background answers with its
/// background's line, and an arrow with its own; a bond, another object, or
/// bare canvas answers with the document's default line, as a color sample
/// falls back to the document's own colors.
fn sampled_line(doc: &Document, probe: Probe) -> (f32, LinePattern) {
    let default = || (doc.drawing_style.line_width_pt, LinePattern::Solid);
    match probe {
        Probe::Graphic(id) => doc
            .graphics
            .iter()
            .find(|graphic| graphic.id == id)
            .map_or_else(default, |graphic| {
                (graphic.style.width_pt, graphic.style.pattern)
            }),
        Probe::Caption(id) => doc
            .annotations
            .iter()
            .find(|annotation| annotation.id == id)
            .and_then(|annotation| annotation.background.clone())
            .filter(|background| !background.is_plain())
            .map_or_else(default, |background| {
                (background.style.width_pt, background.style.pattern)
            }),
        Probe::Arrow(id) => {
            doc.arrows
                .iter()
                .find(|arrow| arrow.id == id)
                .map_or_else(default, |arrow| {
                    let style = arrow.appearance();
                    (style.width_pt, style.pattern)
                })
        }
        Probe::Bond(..) | Probe::Atom(_) | Probe::Object | Probe::Canvas => default(),
    }
}

impl App {
    pub(super) fn picking_studio_color(&self) -> bool {
        self.tab
            .color_pick
            .is_some_and(|pick| pick.pane == Pane::Studio)
    }

    /// Arm the eyedropper for one pane's stroke, fill, or stroke-settings
    /// control; pressing the armed control again disarms it. The status bar
    /// carries the hint until the sample lands or the pick is canceled.
    pub(super) fn arm_color_pick(&mut self, pane: Pane, field: Field) {
        self.sync_drawing_panel_context();
        let pick = Pick { pane, field };
        if self.tab.color_pick == Some(pick) {
            self.cancel_color_pick();
            return;
        }
        self.tab.color_pick = Some(pick);
        self.error = false;
        self.status = format!("{} · Esc or right-click cancels", pick.hint());
    }

    /// Clear the hint without overwriting feedback from the action that ended the pick.
    pub(super) fn cancel_color_pick(&mut self) {
        if let Some(pick) = self.tab.color_pick.take()
            && self.status.starts_with(pick.hint())
        {
            self.status = "Color picking canceled".into();
        }
    }

    /// Apply the color or stroke settings under a sampled point to the
    /// arming pane's control as one undo step, exactly like clicking the
    /// matching swatch, then disarm.
    pub(super) fn sample_color_pick(&mut self, at: World, radius: f32) {
        let Some(pick) = self.tab.color_pick.take() else {
            return;
        };
        let probe = crate::canvas::probe_at(&self.tab.doc, at, radius);
        if pick.field == Field::StrokeSettings {
            let (width, pattern) = sampled_line(&self.tab.doc, probe);
            let changes = [GraphicChange::Width(width), GraphicChange::Pattern(pattern)];
            match pick.pane {
                Pane::Graphic => self.apply_graphic_styles(&changes),
                Pane::TextBackground => self.apply_text_background_styles(&changes),
                Pane::Studio => return,
            }
            self.status = format!("Picked the border stroke settings: {width} pt, {pattern}");
            return;
        }
        let paint = sampled_paint(self, probe, pick.field);
        let change = if pick.field == Field::Fill {
            GraphicChange::Fill(Some(paint))
        } else {
            GraphicChange::Stroke(paint)
        };
        match pick.pane {
            Pane::Graphic => self.apply_graphic_style(change),
            Pane::TextBackground => self.apply_text_background(change),
            Pane::Studio => self.sample_studio_paint(paint),
        }
        self.status = if paint == Paint::Paper {
            "Picked the document background".into()
        } else {
            format!(
                "Picked {}",
                reshiki::palette::hex(Palette::of(&self.tab.doc).rgb(paint))
            )
        };
    }
}
