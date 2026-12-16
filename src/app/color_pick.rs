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

/// Which pane armed the pick. Both panes commit through [`GraphicChange`],
/// but each has its own write-back path: the graphic panel styles shapes,
/// the text panel styles the selected captions' backgrounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Graphic,
    TextBackground,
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

/// The color a probe resolves to for one field. A shape answers with its
/// own line or inside (an unfilled shape shows the paper through); a bond
/// answers with its ink; any other object draws ink text and no area of its
/// own; bare canvas is the document background.
fn sampled_paint(doc: &Document, probe: Probe, field: Field) -> Paint {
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
        Probe::Object => Paint::Ink,
        Probe::Canvas => Paint::Paper,
    }
}

/// The line a probe resolves to for the stroke-settings target: a shape
/// answers with its own width and pattern as they are — even a zero-width,
/// solid line; a bond, another object, or bare canvas answers with the
/// document's default line, as a color sample falls back to the document's
/// own colors.
fn sampled_line(doc: &Document, probe: Probe) -> (f32, LinePattern) {
    match probe {
        Probe::Graphic(id) => doc
            .graphics
            .iter()
            .find(|graphic| graphic.id == id)
            .map_or((0., LinePattern::Solid), |graphic| {
                (graphic.style.width_pt, graphic.style.pattern)
            }),
        Probe::Bond(..) | Probe::Object | Probe::Canvas => {
            (doc.drawing_style.line_width_pt, LinePattern::Solid)
        }
    }
}

impl App {
    /// Arm the eyedropper for one pane's stroke, fill, or stroke-settings
    /// control; pressing the armed control again disarms it. The status bar
    /// carries the hint until the sample lands or the pick is cancelled.
    pub(super) fn arm_color_pick(&mut self, pane: Pane, field: Field) {
        if self.tab.color_pick == Some(Pick { pane, field }) {
            self.cancel_color_pick();
            return;
        }
        self.tab.color_pick = Some(Pick { pane, field });
        self.error = false;
        self.status = format!("{} · Esc or right-click cancels", field.hint());
    }

    /// End picking without changing anything: Escape or a right-click.
    pub(super) fn cancel_color_pick(&mut self) {
        if self.tab.color_pick.take().is_some() {
            self.status = "Color picking cancelled".into();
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
            }
            self.status = format!("Picked the border stroke settings: {width} pt, {pattern}");
            return;
        }
        let paint = sampled_paint(&self.tab.doc, probe, pick.field);
        let change = if pick.field == Field::Fill {
            GraphicChange::Fill(Some(paint))
        } else {
            GraphicChange::Stroke(paint)
        };
        match pick.pane {
            Pane::Graphic => self.apply_graphic_style(change),
            Pane::TextBackground => self.apply_text_background(change),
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
