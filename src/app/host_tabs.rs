//! Which tab the browser host means. A page names tabs by opaque IDs from
//! `documents()`, matched exactly; a load lands only on the drawing it was
//! asked for, and a save reads the named tab, wherever it is in the strip.
//! See web.rs.
use super::{
    App,
    document_tab::{DocumentTab, TabId},
};
use reshiki::document::Document;
use std::path::PathBuf;

const CLOSED: &str = "No open tab has this ID; it may have been closed";

/// A tab's revision as the page sees it: an opaque string that changes when
/// the drawing is replaced (file epoch), edited (revision) or has a text
/// draft begun or typed in (the draft's session and text).
pub(super) fn revision(tab: &DocumentTab) -> String {
    use std::hash::{Hash, Hasher};
    let base = format!("{}.{}", tab.file_epoch, tab.revision);
    let Some(draft) = &tab.inline_text else {
        return base;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    draft.session.hash(&mut hasher);
    tab.caption.hash(&mut hasher);
    format!("{:?}", tab.caption_format).hash(&mut hasher);
    format!("{base}.{:x}", hasher.finish())
}

/// The name a drawing the page opens through `onOpen` is read under: its
/// `name`, with `format` as its extension unless it already has it, so
/// Open reads it as that format. `auto` tells the text formats apart from
/// `contents`, as `load` does.
pub(super) fn opened_path(name: Option<&str>, format: &str, contents: &[u8]) -> PathBuf {
    let format = if format.eq_ignore_ascii_case("auto") {
        let text = String::from_utf8_lossy(contents);
        reshiki::engine::text_format(text.trim_start_matches('\u{feff}'))
    } else {
        format
    };
    let name = name.filter(|name| !name.is_empty()).unwrap_or("Untitled");
    let path = PathBuf::from(name);
    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(format))
    {
        path
    } else {
        PathBuf::from(format!("{name}.{format}"))
    }
}

/// The drawing in front as the page last saw it. A delayed load replaces it
/// only if the same tab is still in front with no switch, edit, replacement
/// or new text draft since.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Front {
    tab: TabId,
    /// Tells apart a tab that left the front and came back.
    switch: u64,
    /// As `revision`, so a new draft session with the same text is a change.
    revision: String,
}

impl Front {
    /// The tab's host ID.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn tab(&self) -> u64 {
        self.tab.0
    }
}

impl App {
    pub(crate) fn host_front(&self) -> Front {
        Front {
            tab: self.tab.id,
            switch: self.tabs.switches,
            revision: revision(&self.tab),
        }
    }

    /// The front tab's ID and revision, as `onChange` reports them.
    pub(crate) fn host_revision(&self) -> (u64, String) {
        (self.tab.id.0, revision(&self.tab))
    }

    /// The open tab whose ID `documents()` lists exactly as `tab`, so "+1"
    /// or "01" never name tab "1".
    fn host_tab(&self, tab: &str) -> Result<TabId, String> {
        self.strip()
            .map(|t| t.id)
            .find(|id| id.0.to_string() == tab)
            .ok_or_else(|| CLOSED.into())
    }

    /// Start the front tab over with `doc`, named `name` when given, if it is
    /// still the drawing in `front` and no Save, Close or Open waits on it.
    /// Only the drawing `mount` opens comes without `front`, and replaces
    /// whatever is in front.
    pub(super) fn host_load(
        &mut self,
        doc: Document,
        warnings: Vec<String>,
        name: Option<String>,
        front: Option<&Front>,
    ) -> Result<(), String> {
        if let Some(front) = front {
            if *front != self.host_front() {
                return Err(if self.tab_index(front.tab).is_none() {
                    "The tab was closed before the load finished"
                } else if front.tab != self.tab.id || front.switch != self.tabs.switches {
                    "Another tab came to the front before the load finished"
                } else {
                    "The drawing changed before the load finished"
                }
                .into());
            }
            // The save dialog's action, such as closing this tab, would
            // otherwise go on with the drawing that replaced the one asked about.
            if self.pending.is_some() {
                return Err(
                    "The drawing is waiting on Save, Close or Open; try again after".into(),
                );
            }
        }
        // Drop text drafts and previews that belong to the drawing it replaces.
        self.reset_tab();
        self.show_opened(doc, None);
        self.host_name(name);
        for warning in warnings {
            self.status.push_str(" · ");
            self.status.push_str(&warning);
        }
        Ok(())
    }

    /// Name the front tab as `mount` and `load` do. A native drawing's name
    /// is its file, which Save writes again; any other name only titles it,
    /// as Save writes a native drawing.
    pub(super) fn host_name(&mut self, name: Option<String>) {
        let name = name.filter(|name| !name.is_empty());
        let native = name
            .as_deref()
            .and_then(|name| std::path::Path::new(name).extension()?.to_str())
            .is_some_and(reshiki::compatibility::is_native_extension);
        self.tab.path = name.clone().filter(|_| native).map(PathBuf::from);
        self.tab.untitled_name = name.filter(|_| !native);
    }

    /// The tab with host ID `tab`, or the one in front, including a text
    /// draft still being typed, as Save and Export do, without ending it.
    pub(super) fn host_snapshot(&mut self, tab: Option<&str>) -> Result<Document, String> {
        let Some(tab) = tab else {
            return self.inline_candidate();
        };
        let id = self.host_tab(tab)?;
        self.in_tab(id, |app| app.inline_candidate())
            .ok_or(CLOSED)?
    }

    /// The page saved the tab with host ID `tab`, or the one in front, at
    /// `revision`, or as it stands: that drawing, with any text draft, is
    /// its saved state. Refused if the tab closed or has another revision.
    /// A draft saved this way leaves the tab unsaved until it is applied.
    pub(super) fn host_mark_saved(
        &mut self,
        tab: Option<&str>,
        asked: Option<&str>,
    ) -> Result<(), String> {
        let id = match tab {
            Some(tab) => self.host_tab(tab)?,
            None => self.tab.id,
        };
        self.in_tab(id, |app| {
            if asked.is_some_and(|asked| asked != revision(&app.tab)) {
                return Err("The drawing changed after that revision; save it again".into());
            }
            let doc = app.inline_candidate()?;
            app.tab.mark_saved(doc);
            if !app.tab.dirty() {
                app.clear_recovery();
            }
            Ok(())
        })
        .ok_or(CLOSED)?
    }

    /// The tabs in strip order as JSON: `[{id, title, active, dirty, revision}]`.
    pub(crate) fn host_documents(&self) -> String {
        let tabs: Vec<_> = self
            .strip()
            .map(|tab| {
                serde_json::json!({
                    "id": tab.id.0.to_string(),
                    "title": tab.name(),
                    "active": tab.id == self.tab.id,
                    "dirty": self.edited(tab),
                    "revision": revision(tab),
                })
            })
            .collect();
        serde_json::Value::from(tabs).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Message, inline_text, tabs};
    use super::*;
    use reshiki::document::Point;

    fn molecule(element: &str) -> Document {
        let mut doc = Document::default();
        doc.add_atom(element, Point::default());
        doc
    }

    fn documents(app: &App) -> Vec<serde_json::Value> {
        serde_json::from_str(&app.host_documents()).unwrap_or_default()
    }

    /// Two tabs: the first holds an unsaved C, the second (in front) an N.
    fn two_tabs() -> (App, u64, u64) {
        let (mut app, _) = App::new();
        app.tab.doc.add_atom("C", Point::default());
        app.tab.revision += 1;
        let first = app.tab.id.0;
        let _ = app.update(Message::Tabs(tabs::Action::New));
        assert_eq!(app.host_load(molecule("N"), vec![], None, None), Ok(()));
        let second = app.tab.id.0;
        (app, first, second)
    }

    fn element(doc: &Document) -> Option<&str> {
        doc.atoms.first().map(|atom| atom.element.as_str())
    }

    #[test]
    fn documents_list_tabs_in_strip_order_with_front_and_unsaved() {
        let (app, first, second) = two_tabs();
        let list = documents(&app);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], first.to_string());
        assert_eq!(list[0]["active"], false);
        assert_eq!(list[0]["dirty"], true);
        assert_eq!(list[1]["id"], second.to_string());
        assert_eq!(list[1]["active"], true);
        assert_eq!(list[1]["dirty"], false);
        assert!(list[1]["title"].is_string());
    }

    #[test]
    fn named_save_reads_that_tab_even_behind_the_front() {
        let (mut app, first, second) = two_tabs();
        let behind = app.host_snapshot(Some(first.to_string().as_str()));
        assert_eq!(behind.as_ref().ok().and_then(element), Some("C"));
        let front = app.host_snapshot(Some(second.to_string().as_str()));
        assert_eq!(front.as_ref().ok().and_then(element), Some("N"));
        assert_eq!(
            app.host_snapshot(None).as_ref().ok().and_then(element),
            Some("N")
        );
        // Reading a tab behind leaves the strip as it was.
        assert_eq!(app.tab.id.0, second);
        assert_eq!(app.tab_index(app.tab.id), Some(1));
        assert_eq!(documents(&app)[0]["dirty"], true);
    }

    #[test]
    fn save_for_a_closed_tab_is_refused_not_taken_from_another() {
        let (mut app, first, second) = two_tabs();
        let _ = app.update(Message::Tabs(tabs::Action::Close(None)));
        assert_eq!(app.tab.id.0, first);
        assert!(
            app.host_snapshot(Some(second.to_string().as_str()))
                .is_err()
        );
        assert!(
            app.host_snapshot(Some(u64::MAX.to_string().as_str()))
                .is_err()
        );
    }

    #[test]
    fn named_save_keeps_text_typed_in_a_tab_now_behind() {
        let (mut app, first, _) = two_tabs();
        let _ = app.update(Message::Tabs(tabs::Action::Select(TabId(first))));
        let _ = app.update(Message::InlineText(inline_text::Action::Begin(
            None,
            Point::new(-180., 0.),
        )));
        let _ = app.update(Message::InlineText(inline_text::Action::ReplaceText(
            "Draft".into(),
        )));
        let _ = app.update(Message::Tabs(tabs::Action::Cycle(true)));
        assert_ne!(app.tab.id.0, first);
        let doc = app.host_snapshot(Some(first.to_string().as_str()));
        let doc = doc.as_ref().ok();
        assert_eq!(doc.map(|d| d.annotations.len()), Some(1));
        assert_eq!(doc.map(|d| d.annotations[0].text.as_str()), Some("Draft"));
    }

    #[test]
    fn load_lands_on_the_unchanged_front_even_when_it_is_unsaved() {
        let (mut app, first, _) = two_tabs();
        let _ = app.update(Message::Tabs(tabs::Action::Select(TabId(first))));
        assert!(app.edited(&app.tab));
        let front = app.host_front();
        assert_eq!(
            app.host_load(molecule("O"), vec!["w".into()], None, Some(&front)),
            Ok(())
        );
        assert_eq!(app.tab.id.0, first);
        assert_eq!(element(&app.tab.doc), Some("O"));
        assert!(!app.edited(&app.tab));
        assert!(app.status.ends_with(" · w"));
        // The tab behind keeps its drawing.
        let list = documents(&app);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["active"], true);
    }

    #[test]
    fn delayed_load_is_refused_after_a_tab_switch() {
        let (mut app, first, second) = two_tabs();
        let front = app.host_front();
        let _ = app.update(Message::Tabs(tabs::Action::Select(TabId(first))));
        assert!(
            app.host_load(molecule("O"), vec![], None, Some(&front))
                .is_err()
        );
        // Neither tab changed.
        assert_eq!(element(&app.tab.doc), Some("C"));
        let behind = app.host_snapshot(Some(second.to_string().as_str()));
        assert_eq!(behind.as_ref().ok().and_then(element), Some("N"));
    }

    #[test]
    fn delayed_load_is_refused_after_switching_away_and_back() {
        let (mut app, first, second) = two_tabs();
        let front = app.host_front();
        let _ = app.update(Message::Tabs(tabs::Action::Select(TabId(first))));
        let _ = app.update(Message::Tabs(tabs::Action::Select(TabId(second))));
        assert_eq!(app.tab.id.0, second);
        let refused = app.host_load(molecule("O"), vec![], None, Some(&front));
        assert!(refused.is_err_and(|reason| reason.contains("Another tab")));
        assert_eq!(element(&app.tab.doc), Some("N"));
        // Reading a tab behind is not a switch.
        let front = app.host_front();
        assert!(app.host_snapshot(Some(first.to_string().as_str())).is_ok());
        assert_eq!(app.host_front(), front);
        assert_eq!(
            app.host_load(molecule("O"), vec![], None, Some(&front)),
            Ok(())
        );
    }

    #[test]
    fn load_asked_right_after_mount_is_refused_once_the_drawing_changes() {
        // The page's first load captures the front the app reports, after
        // the drawing `mount` opened, never none.
        let (mut app, _) = App::new();
        assert_eq!(app.host_load(molecule("N"), vec![], None, None), Ok(()));
        let front = app.host_front();
        app.tool = super::super::Tool::Atom;
        app.edit(super::super::Edit::Click(Point::new(80., 0.)));
        assert!(
            app.host_load(molecule("O"), vec![], None, Some(&front))
                .is_err()
        );
        assert_eq!(element(&app.tab.doc), Some("N"));
        let front = app.host_front();
        assert_eq!(
            app.host_load(molecule("O"), vec![], None, Some(&front)),
            Ok(())
        );
        assert_eq!(element(&app.tab.doc), Some("O"));
    }

    #[test]
    fn delayed_load_is_refused_after_an_edit_or_replacement() {
        let (mut app, _, _) = two_tabs();
        let front = app.host_front();
        app.tool = super::super::Tool::Atom;
        app.edit(super::super::Edit::Click(Point::new(80., 0.)));
        assert_ne!(app.host_front(), front, "an edit changes the revision");
        assert!(
            app.host_load(molecule("O"), vec![], None, Some(&front))
                .is_err()
        );
        assert_ne!(element(&app.tab.doc), Some("O"));
        // A load that landed first replaces the drawing a second one saw.
        let front = app.host_front();
        assert_eq!(
            app.host_load(molecule("S"), vec![], None, Some(&front)),
            Ok(())
        );
        assert!(
            app.host_load(molecule("O"), vec![], None, Some(&front))
                .is_err()
        );
        assert_eq!(element(&app.tab.doc), Some("S"));
    }

    #[test]
    fn delayed_load_is_refused_after_new_text_draft_typing() {
        let (mut app, _, _) = two_tabs();
        let front = app.host_front();
        let _ = app.update(Message::InlineText(inline_text::Action::Begin(
            None,
            Point::new(-180., 0.),
        )));
        assert!(
            app.host_load(molecule("O"), vec![], None, Some(&front))
                .is_err()
        );
        let front = app.host_front();
        let _ = app.update(Message::InlineText(inline_text::Action::ReplaceText(
            "Typed".into(),
        )));
        assert!(
            app.host_load(molecule("O"), vec![], None, Some(&front))
                .is_err()
        );
        assert!(app.tab.inline_text.is_some(), "the draft stays");
        // Asked again on the draft as it now stands, the load replaces it.
        let front = app.host_front();
        assert_eq!(
            app.host_load(molecule("O"), vec![], None, Some(&front)),
            Ok(())
        );
        assert!(app.tab.inline_text.is_none());
        assert_eq!(element(&app.tab.doc), Some("O"));
    }

    #[test]
    fn delayed_load_is_refused_after_its_tab_closes() {
        let (mut app, first, _) = two_tabs();
        let front = app.host_front();
        let _ = app.update(Message::Tabs(tabs::Action::Close(None)));
        assert_eq!(app.tab.id.0, first);
        let refused = app.host_load(molecule("O"), vec![], None, Some(&front));
        assert!(refused.is_err_and(|reason| reason.contains("closed")));
        assert_eq!(element(&app.tab.doc), Some("C"));
    }
    fn begin_draft(app: &mut App, text: &str) {
        let _ = app.update(Message::InlineText(inline_text::Action::Begin(
            None,
            Point::new(-180., 0.),
        )));
        let _ = app.update(Message::InlineText(inline_text::Action::ReplaceText(
            text.into(),
        )));
    }

    #[test]
    fn tab_ids_match_only_as_listed() {
        let (mut app, first, _) = two_tabs();
        for alias in [
            format!("+{first}"),
            format!("0{first}"),
            format!(" {first}"),
        ] {
            assert!(app.host_snapshot(Some(alias.as_str())).is_err(), "{alias}");
            assert!(
                app.host_mark_saved(Some(alias.as_str()), None).is_err(),
                "{alias}"
            );
        }
        assert!(app.host_snapshot(Some(first.to_string().as_str())).is_ok());
    }

    #[test]
    fn revision_changes_on_edit_replacement_and_draft() {
        let (mut app, first, _) = two_tabs();
        let listed = |app: &App| -> Vec<String> {
            documents(app)
                .iter()
                .map(|tab| tab["revision"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        let start = app.host_revision().1;
        assert_eq!(listed(&app)[1], start);
        app.tool = super::super::Tool::Atom;
        app.edit(super::super::Edit::Click(Point::new(80., 0.)));
        let edited = app.host_revision().1;
        assert_ne!(edited, start);
        begin_draft(&mut app, "A");
        let drafted = app.host_revision().1;
        assert_ne!(drafted, edited);
        let _ = app.update(Message::InlineText(inline_text::Action::ReplaceText(
            "AB".into(),
        )));
        let typed = app.host_revision().1;
        assert_ne!(typed, drafted);
        let front = app.host_front();
        assert_eq!(
            app.host_load(molecule("O"), vec![], None, Some(&front)),
            Ok(())
        );
        let replaced = app.host_revision().1;
        assert!(![start, edited, drafted, typed].contains(&replaced));
        // Reading a tab behind changes no revision.
        let before = listed(&app);
        assert!(app.host_snapshot(Some(first.to_string().as_str())).is_ok());
        assert_eq!(listed(&app), before);
    }

    #[test]
    fn mark_saved_cleans_only_the_named_revision() {
        let (mut app, first, second) = two_tabs();
        app.tool = super::super::Tool::Atom;
        app.edit(super::super::Edit::Click(Point::new(80., 0.)));
        let seen = app.host_revision().1;
        app.edit(super::super::Edit::Click(Point::new(160., 0.)));
        let refused = app.host_mark_saved(Some(second.to_string().as_str()), Some(seen.as_str()));
        assert!(refused.is_err_and(|reason| reason.contains("changed")));
        assert_eq!(documents(&app)[1]["dirty"], true);
        let now = app.host_revision().1;
        assert_eq!(app.host_mark_saved(None, Some(now.as_str())), Ok(()));
        assert_eq!(documents(&app)[1]["dirty"], false);
        // A tab behind, named by its ID, stays behind.
        let behind = documents(&app)[0]["revision"].as_str().map(str::to_owned);
        let id = first.to_string();
        assert_eq!(
            app.host_mark_saved(Some(id.as_str()), behind.as_deref()),
            Ok(())
        );
        let list = documents(&app);
        assert_eq!(
            (list[0]["dirty"].clone(), list[1]["active"].clone()),
            (false.into(), true.into())
        );
        assert_eq!(app.tab.id.0, second);
        // A closed tab is refused, not taken for another.
        let _ = app.update(Message::Tabs(tabs::Action::Close(None)));
        assert!(
            app.host_mark_saved(Some(second.to_string().as_str()), None)
                .is_err()
        );
    }

    #[test]
    fn mark_saved_with_a_draft_cleans_once_the_draft_is_applied() {
        let (mut app, _, _) = two_tabs();
        begin_draft(&mut app, "Draft");
        let drafted = app.host_revision().1;
        assert_eq!(app.host_mark_saved(None, Some(drafted.as_str())), Ok(()));
        assert!(app.edited(&app.tab), "the draft is not applied yet");
        let _ = app.update(Message::InlineText(inline_text::Action::Finish(true)));
        assert!(!app.edited(&app.tab));
    }

    #[test]
    fn named_load_titles_the_tab() {
        let (mut app, _) = App::new();
        let front = app.host_front();
        let name = Some("aspirin.rsk".to_owned());
        assert_eq!(
            app.host_load(molecule("O"), vec![], name, Some(&front)),
            Ok(())
        );
        let list = documents(&app);
        assert_eq!(list[0]["title"], "aspirin.rsk");
        assert_eq!(list[0]["dirty"], false);
        assert_eq!(app.drawing_save_target(false).0, Some("aspirin.rsk".into()));
        // Another format only titles it; Save suggests a native drawing.
        let front = app.host_front();
        let name = Some("aspirin.mol".to_owned());
        assert_eq!(
            app.host_load(molecule("O"), vec![], name, Some(&front)),
            Ok(())
        );
        assert_eq!(documents(&app)[0]["title"], "aspirin.mol");
        assert_eq!(app.drawing_save_target(false), (None, "aspirin.rsk".into()));
        // No name keeps the untitled drawing it was before.
        let front = app.host_front();
        assert_eq!(
            app.host_load(molecule("N"), vec![], None, Some(&front)),
            Ok(())
        );
        assert_eq!(documents(&app)[0]["title"], "Untitled");
    }

    #[test]
    fn delayed_load_is_refused_for_a_new_draft_with_the_same_text() {
        let (mut app, _, _) = two_tabs();
        begin_draft(&mut app, "Same");
        let front = app.host_front();
        let _ = app.update(Message::InlineText(inline_text::Action::Finish(false)));
        begin_draft(&mut app, "Same");
        assert!(
            app.host_load(molecule("O"), vec![], None, Some(&front))
                .is_err()
        );
        assert!(app.tab.inline_text.is_some(), "the new draft stays");
    }

    #[test]
    fn load_is_refused_while_close_waits_on_save() {
        // Close asked to save this drawing; a load landing now would leave
        // the close pointed at the drawing that replaced it.
        let (mut app, _, second) = two_tabs();
        app.pending = Some(super::super::Pending::CloseTab(app.tab.id));
        let front = app.host_front();
        let refused = app.host_load(molecule("O"), vec![], None, Some(&front));
        assert!(refused.is_err_and(|reason| reason.contains("waiting")));
        assert_eq!(element(&app.tab.doc), Some("N"));
        assert_eq!(app.tab.id.0, second);
        app.pending = None;
        assert_eq!(
            app.host_load(molecule("O"), vec![], None, Some(&front)),
            Ok(())
        );
    }

    #[test]
    fn mount_name_without_data_titles_the_empty_drawing_as_load_does() {
        let (mut app, _) = App::new();
        app.host_name(Some("aspirin.rsk".into()));
        assert_eq!(documents(&app)[0]["title"], "aspirin.rsk");
        assert_eq!(documents(&app)[0]["dirty"], false);
        assert_eq!(app.drawing_save_target(false).0, Some("aspirin.rsk".into()));
        let (mut app, _) = App::new();
        app.host_name(Some("aspirin.mol".into()));
        assert_eq!(documents(&app)[0]["title"], "aspirin.mol");
        assert_eq!(documents(&app)[0]["dirty"], false);
        assert_eq!(app.drawing_save_target(false), (None, "aspirin.rsk".into()));
    }

    #[test]
    fn opened_path_reads_the_named_format() {
        let path = |name, format, data: &str| {
            opened_path(name, format, data.as_bytes())
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(path(Some("aspirin"), "mol", ""), "aspirin.mol");
        assert_eq!(path(Some("aspirin.MOL"), "mol", ""), "aspirin.MOL");
        assert_eq!(path(Some("a.v2"), "rsk", ""), "a.v2.rsk");
        assert_eq!(path(None, "smiles", ""), "Untitled.smiles");
        assert_eq!(path(Some(""), "rsk", ""), "Untitled.rsk");
        // `auto` reads the content, as `load` does, never an ".auto" file.
        assert_eq!(path(None, "auto", "CCO"), "Untitled.smiles");
        assert_eq!(
            path(Some("x"), "auto", "\u{feff}InChI=1S/CH4/h1H4"),
            "x.inchi"
        );
        assert_eq!(path(Some("x.cdxml"), "auto", "<CDXML></CDXML>"), "x.cdxml");
    }
}
