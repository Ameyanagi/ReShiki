//! Color commands for the clicked object, all in the style bar's color popover.
use super::super::color_popover::{StudioAction, Target, edit_in_theme, fillable};
use super::super::theme_generator;
use super::super::typography::ColorScope;
use super::{App, Entry, Message, Page};
use reshiki::palette::Color as Paint;

/// The colors a secondary click can edit, most specific first.
#[derive(Default)]
struct Clicked {
    scopes: Vec<(&'static str, &'static str, ColorScope)>,
    paint: Option<Paint>,
    /// The clicked atom's element, when the theme can color its label.
    element: Option<String>,
    /// The clicked atom, when its own color replaces the theme's.
    overridden: Option<u64>,
    filled: bool,
}

impl App {
    fn clicked_colors(&self, hit: &[u64]) -> Clicked {
        let doc = &self.tab.doc;
        let mut found = Clicked::default();
        match *hit {
            [id] => {
                if let Some(atom) = doc.atom(id) {
                    found.scopes.push((
                        "Edit atom color…",
                        "Edit clicked atom only…",
                        ColorScope::Text,
                    ));
                    let paint = atom.text_style.as_ref().map_or(Paint::Ink, |s| s.color);
                    let own = atom.display.color_override || paint != Paint::Ink;
                    found.paint = own.then_some(paint);
                    if atom.element != "*" && doc.abbreviation_containing(id).is_none() {
                        found.element = Some(atom.element.clone());
                        found.overridden = own.then_some(id);
                    }
                } else if let Some(label) = doc.annotations.iter().find(|a| a.id == id) {
                    found.scopes.push((
                        "Edit text color…",
                        "Edit clicked text only…",
                        ColorScope::Text,
                    ));
                    found.paint = Some(label.format.style.color);
                } else if let Some(arrow) = doc.arrows.iter().find(|a| a.id == id) {
                    found.scopes.push((
                        "Edit arrow color…",
                        "Edit clicked arrow only…",
                        ColorScope::Stroke,
                    ));
                    found.paint = Some(arrow.appearance().color);
                } else if let Some(graphic) = doc
                    .graphics
                    .iter()
                    .find(|g| g.id == id && g.picture.is_none())
                    // Equipment, tables and plates only recolor as a whole.
                    .filter(|g| g.piece.is_none() && g.table.is_none() && g.tlc.is_none())
                {
                    found.paint = Some(graphic.style.stroke);
                    if !graphic.is_fill_only_path() {
                        found.scopes.push((
                            "Edit line color…",
                            "Edit clicked line only…",
                            ColorScope::Stroke,
                        ));
                    }
                    if fillable(graphic) {
                        found.filled = graphic.style.fill.is_some();
                        let fill = (
                            "Edit fill color…",
                            "Edit clicked fill only…",
                            ColorScope::Fill,
                        );
                        // An unfilled shape shows only its line.
                        if found.filled {
                            found.scopes.insert(0, fill);
                            found.paint = graphic.style.fill;
                        } else {
                            found.scopes.push(fill);
                        }
                    }
                    if graphic.mo.is_some() {
                        found.scopes.push((
                            "Edit label color…",
                            "Edit clicked label only…",
                            ColorScope::Text,
                        ));
                    }
                }
            }
            [a, b] if doc.bond_between(a, b).is_some() => {
                found.scopes.push((
                    "Edit bond color…",
                    "Edit clicked bond only…",
                    ColorScope::Bonds,
                ));
                found.paint = doc.bond_between(a, b).map(|(_, bond)| bond.color);
            }
            _ if !reshiki::ring_fills::selected_cycles(doc, hit).is_empty() => {
                found.scopes.push((
                    "Edit ring fill…",
                    "Edit clicked ring fill only…",
                    ColorScope::Rings,
                ));
                found.scopes.push((
                    "Edit ring bonds…",
                    "Edit clicked ring bonds only…",
                    ColorScope::Bonds,
                ));
                found.paint = doc
                    .ring_fills
                    .iter()
                    .find(|fill| {
                        fill.atoms.len() == hit.len()
                            && fill.atoms.iter().all(|id| hit.contains(id))
                    })
                    .map(|fill| fill.color);
            }
            _ => {}
        }
        if reshiki::highlights::selected_colors(doc, hit)
            .iter()
            .any(Option::is_some)
        {
            found.scopes.push((
                "Edit highlight…",
                "Edit clicked highlight only…",
                ColorScope::Highlights,
            ));
        }
        found
    }

    /// Every color command, the most specific first.
    fn color_entries(&self) -> Vec<Entry> {
        let edit = |label, scope, only| {
            Entry::command(
                label,
                Message::ColorStudio(StudioAction::Edit { scope, only }),
                !self.tab.busy,
            )
        };
        let hit = self
            .context_menu
            .as_ref()
            .and_then(|menu| menu.hit.as_deref())
            .unwrap_or(&self.tab.selected);
        let clicked = self.clicked_colors(hit);
        // A click inside a larger selection keeps it, so its command comes first.
        let multiple = self.tab.selected.iter().any(|id| !hit.contains(id));
        let mut entries = vec![];
        if multiple || clicked.scopes.is_empty() {
            entries.push(edit("Edit selection color…", ColorScope::All, None));
        }
        entries.extend(clicked.scopes.iter().map(|&(label, only, scope)| {
            if multiple {
                edit(only, scope, Some(hit.to_vec()))
            } else {
                edit(label, scope, None)
            }
        }));
        if clicked.filled && !multiple {
            for (label, action) in [
                ("Remove fill", StudioAction::ClearFill),
                ("Swap line and fill", StudioAction::SwapShape),
            ] {
                entries.push(Entry::command(
                    label,
                    Message::ColorStudio(action),
                    !self.tab.busy,
                ));
            }
        }
        if let Some(id) = clicked.overridden {
            entries.push(Entry::command(
                if multiple {
                    "Use theme color for clicked atom"
                } else {
                    "Use theme color"
                },
                Message::ColorStudio(StudioAction::UseThemeColor(id)),
                !self.tab.busy,
            ));
        }
        let mut shared = vec![];
        if let Some(paint) = clicked.paint {
            if self.uses_of(paint) > 1 {
                shared.push(Entry::command(
                    "Edit every use of this color…",
                    Message::ColorStudio(StudioAction::Pick(Target::Uses(paint))),
                    !self.tab.busy,
                ));
            }
            if let Paint::Palette(hue, row) = paint {
                shared.push(Entry::command(
                    "Edit this swatch in theme…",
                    edit_in_theme(theme_generator::Target::Swatch(hue, row)),
                    true,
                ));
            }
        }
        if let Some(element) = clicked.element {
            shared.push(Entry::command(
                "Edit element color in theme…",
                edit_in_theme(theme_generator::Target::Element(element)),
                true,
            ));
        }
        if !shared.is_empty() {
            entries.push(Entry::Separator);
            entries.extend(shared);
        }
        entries
    }

    /// The most specific color command, then the only other one or a page of
    /// the rest.
    pub(super) fn main_color_entries(&self) -> Vec<Entry> {
        let mut entries = self.color_entries();
        entries.truncate(1);
        let mut more = self.more_color_entries();
        if more.len() > 1 {
            more = vec![Entry::page("Color options", Page::Color)];
        }
        entries.extend(more);
        entries
    }

    /// Every color command but the first, which the main menu shows.
    pub(super) fn more_color_entries(&self) -> Vec<Entry> {
        self.color_entries()
            .into_iter()
            .skip(1)
            .skip_while(|entry| matches!(entry, Entry::Separator))
            .collect()
    }

    #[cfg(test)]
    pub(in crate::app) fn color_menu_labels(&self) -> Vec<&'static str> {
        self.color_entries()
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Item { label, .. } => Some(label),
                _ => None,
            })
            .collect()
    }
}
