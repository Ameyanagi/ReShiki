//! ReShiki Lite's handoff: open this drawing's saved file in full ReShiki.
//! Only the file is shared. Lite keeps its tab and undo, and its usual watch
//! on the file reloads or protects the drawing when full ReShiki saves it.
use super::{Action, FollowUp};
use crate::app::{App, Message, document_tab::TabId};
use iced::Task;
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::Command,
};

pub(in crate::app) const OPEN: &str = "Open in Full ReShiki";
const INSTALL_GUIDE: &str = "https://reshiki.com/guide/install/";

/// A file sent to full ReShiki, and the tab and file epoch of its drawing.
/// Another tab can be in front when the answer arrives.
#[derive(Clone, Debug)]
pub struct Request {
    pub(super) path: PathBuf,
    pub(super) drawing: Option<(TabId, u64)>,
}

#[derive(Clone, Debug)]
pub enum Failure {
    FileMissing,
    NotInstalled,
    Launch(String),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Launch(error.to_string())
    }
}

impl App {
    /// The .rsk file that holds this drawing as shown. An Office drawing's
    /// file belongs to its edit session, so it needs a copy like the rest.
    fn full_file(&self) -> Option<&Path> {
        let path = self.tab.path.as_deref()?;
        let rsk = path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case(reshiki::compatibility::NATIVE_EXTENSION)
        });
        (rsk && self.tab.office.is_none() && !self.dirty()).then_some(path)
    }

    pub(super) fn open_in_full(&mut self) -> Task<Message> {
        let Some(path) = self.full_file().map(Path::to_owned) else {
            self.file_feedback(
                "Full ReShiki opens saved .rsk files. Save a copy, then open it again.".into(),
                true,
                Some(FollowUp::SaveCopy(self.tab.id)),
            );
            return Task::none();
        };
        open(Request {
            path,
            drawing: Some((self.tab.id, self.tab.file_epoch)),
        })
    }

    /// A 3D Studio file stays as it is: Lite cannot edit it, and importing it
    /// as a drawing would lose part of it.
    pub(in crate::app) fn studio_file_needs_full(&mut self, path: PathBuf) {
        self.file_feedback(
            format!(
                "{} is a 3D Studio file. View and edit it in full ReShiki.",
                file_name(&path)
            ),
            true,
            Some(FollowUp::OpenInFull(path)),
        );
    }

    pub(super) fn full_opened(&mut self, request: Request, result: Result<(), Failure>) {
        let Request { path, drawing } = request;
        let name = file_name(&path);
        let (text, follow_up) = match result {
            Ok(()) => {
                self.file_feedback(format!("Sent {name} to full ReShiki"), false, None);
                return;
            }
            // Only the drawing that was sent can replace its missing file.
            Err(Failure::FileMissing) => match self.strip().find(|tab| {
                drawing == Some((tab.id, tab.file_epoch)) && tab.path.as_ref() == Some(&path)
            }) {
                Some(tab) => (
                    format!("{name} was moved or deleted. Save a copy, then open it again."),
                    FollowUp::SaveCopy(tab.id),
                ),
                None => (
                    format!("{name} was moved or deleted. Choose it again."),
                    FollowUp::Open,
                ),
            },
            Err(Failure::NotInstalled) => (
                format!(
                    "Full ReShiki was not found. Install it, or open {name} from the copy you have."
                ),
                FollowUp::InstallGuide,
            ),
            Err(Failure::Launch(error)) => (
                format!("Could not open full ReShiki: {error}"),
                FollowUp::Reveal(path),
            ),
        };
        self.file_feedback(text, true, Some(follow_up));
    }

    /// Save as for the tab that asked, even when another is in front now.
    pub(super) fn save_copy_for_full(&mut self, tab: TabId) -> Task<Message> {
        let Some(index) = self.strip().position(|drawing| drawing.id == tab) else {
            return Task::none();
        };
        self.select_tab(index);
        Task::done(Message::SaveAs)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Hands a file to full ReShiki, off the interface thread.
pub(super) fn open(request: Request) -> Task<Message> {
    let file = request.path.clone();
    Task::perform(
        async move {
            reshiki::task::spawn_blocking(move || launch(&file))
                .await
                .unwrap_or_else(|error| Err(Failure::Launch(error.to_string())))
        },
        move |result| Message::FileFeedback(Action::FullOpened(request, result)),
    )
}

pub(super) fn install_guide() -> Task<Message> {
    Task::perform(reshiki::updates::open_url(INSTALL_GUIDE.into()), |result| {
        Message::FileFeedback(Action::Revealed(result))
    })
}

fn launch(file: &Path) -> Result<(), Failure> {
    if !file.is_file() {
        return Err(Failure::FileMissing);
    }
    // An absolute path can never read as an option.
    start(&std::path::absolute(file)?)
}

/// Full finds its own data folder. A folder chosen for Lite would mix the
/// settings and recovery drafts of both. On macOS, `open` passes these on too.
fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .env_remove("RESHIKI_DATA_DIR")
        .env_remove("MORUNO_DATA_DIR");
    command
}

/// macOS finds the app by its bundle ID, which Lite does not share.
#[cfg(target_os = "macos")]
fn start(file: &Path) -> Result<(), Failure> {
    let status = command("/usr/bin/open")
        .args(["-b", "dev.reshiki.editor"])
        .arg(file)
        .status()?;
    status.success().then_some(()).ok_or(Failure::NotInstalled)
}

/// Full forwards the file to its own running window, or opens one.
#[cfg(not(target_os = "macos"))]
fn start(file: &Path) -> Result<(), Failure> {
    let mut command = command(installed().ok_or(Failure::NotInstalled)?);
    command.arg("--open").arg(file);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Lite's own launch token is spent, and Ctrl+C in the terminal that
        // started Lite must not close Full.
        command.env_remove("XDG_ACTIVATION_TOKEN").process_group(0);
    }
    let mut child = command.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The installer's own folder.
#[cfg(windows)]
fn installed() -> Option<PathBuf> {
    let program = directories_next::BaseDirs::new()?
        .data_local_dir()
        .join(r"Programs\ReShiki\reshiki.exe");
    program.is_file().then_some(program)
}

/// Fixed program folders only: PATH may name the current or a drawing's folder.
#[cfg(not(any(target_os = "macos", windows)))]
fn installed() -> Option<PathBuf> {
    let mut folders = Vec::new();
    if let Some(base) = directories_next::BaseDirs::new() {
        let home = base.home_dir();
        folders.extend([".local/bin", ".nix-profile/bin"].map(|folder| home.join(folder)));
        if let Some(user) = home.file_name() {
            folders.push(Path::new("/etc/profiles/per-user").join(user).join("bin"));
        }
    }
    folders.extend(
        [
            "/run/current-system/sw/bin",
            "/nix/var/nix/profiles/default/bin",
            "/usr/local/bin",
            "/usr/bin",
        ]
        .map(PathBuf::from),
    );
    folders
        .into_iter()
        .map(|folder| folder.join("reshiki"))
        .find(|program| program.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        atom_text,
        results::{Owner, async_result},
        updates,
    };
    use reshiki::document::Point;

    fn follow_up(app: &App) -> Option<&FollowUp> {
        app.file_feedback.as_ref()?.follow_up.as_ref()
    }

    #[test]
    fn only_a_clean_saved_rsk_file_is_handed_over() {
        let (mut app, _) = App::new();
        assert_eq!(app.full_file(), None, "never saved");
        for (path, ready) in [
            ("/tmp/water.rsk", true),
            ("/tmp/water.RSK", true),
            ("/tmp/water.cdxml", false),
            ("/tmp/water", false),
        ] {
            app.tab.path = Some(path.into());
            assert_eq!(app.full_file().is_some(), ready, "{path}");
        }

        app.tab.path = Some("/tmp/water.rsk".into());
        app.tab.doc.add_atom("O", Point::new(0., 0.));
        assert_eq!(app.full_file(), None, "unsaved changes");
    }

    #[test]
    fn an_unsaved_drawing_offers_a_copy_and_keeps_its_tab() {
        let (mut app, _) = App::new();
        app.tab.doc.add_atom("O", Point::new(0., 0.));
        let (id, doc, frames) = (app.tab.id, app.tab.doc.clone(), app.tab.history.frames());
        let _ = app.update(Message::FileFeedback(Action::OpenInFull));
        assert!(matches!(follow_up(&app), Some(FollowUp::SaveCopy(tab)) if *tab == id));
        assert_eq!(app.tab.doc, doc);
        assert_eq!(app.tab.history.frames(), frames);
        assert!(app.tab.path.is_none() && !app.file_io.saving);
    }

    #[test]
    fn each_failure_offers_its_own_next_step() {
        let (mut app, _) = App::new();
        app.tab.path = Some("/tmp/water.rsk".into());
        let request = Request {
            path: "/tmp/water.rsk".into(),
            drawing: Some((app.tab.id, app.tab.file_epoch)),
        };
        let mut finish = |result| {
            app.full_opened(request.clone(), result);
            app.file_feedback.take().unwrap().follow_up
        };
        assert!(finish(Ok(())).is_none());
        assert!(matches!(
            finish(Err(Failure::FileMissing)),
            Some(FollowUp::SaveCopy(_))
        ));
        assert!(matches!(
            finish(Err(Failure::NotInstalled)),
            Some(FollowUp::InstallGuide)
        ));
        assert!(matches!(
            finish(Err(Failure::Launch("denied".into()))),
            Some(FollowUp::Reveal(path)) if path == Path::new("/tmp/water.rsk")
        ));
    }

    #[test]
    fn a_late_answer_offers_a_copy_of_the_drawing_that_was_sent() {
        let (mut app, _) = App::new();
        app.tab.doc.add_atom("O", Point::new(0., 0.));
        app.tab.path = Some("/tmp/a.rsk".into());
        let sent = app.tab.id;
        let request = Request {
            path: "/tmp/a.rsk".into(),
            drawing: Some((sent, app.tab.file_epoch)),
        };
        app.add_tab();
        app.tab.path = Some("/tmp/b.rsk".into());
        let front = app.tab.id;
        assert_ne!(front, sent);

        let missing = || Err(Failure::FileMissing);
        let _ = app.update(Message::FileFeedback(Action::FullOpened(
            request.clone(),
            missing(),
        )));
        assert_eq!(app.tab.id, front);
        assert!(matches!(follow_up(&app), Some(FollowUp::SaveCopy(tab)) if *tab == sent));
        let _ = app.update(Message::FileFeedback(Action::Activate));
        assert_eq!(app.tab.id, sent, "Save as is for the drawing that was sent");

        // Another file in that tab: there is no drawing left to copy.
        app.begin_file_epoch();
        app.full_opened(request, missing());
        assert!(matches!(follow_up(&app), Some(FollowUp::Open)));
    }

    fn not_installed(app: &App) -> Message {
        let request = Request {
            path: "/tmp/water.rsk".into(),
            drawing: Some((app.tab.id, app.tab.file_epoch)),
        };
        let result = Message::FileFeedback(Action::FullOpened(request, Err(Failure::NotInstalled)));
        assert_eq!(async_result(&result), Some(Owner::App));
        Message::Tab(app.tab.id, Box::new(result))
    }

    #[test]
    fn a_late_answer_keeps_its_install_guide_behind_about() {
        for switched in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            let answer = not_installed(&app);
            if switched {
                app.add_tab();
            }
            let front = app.tab.id;
            let _ = app.update(Message::Updates(updates::Action::Show(true)));

            let _ = app.update(answer);
            assert!(app.updates.open);
            assert_eq!(app.tab.id, front);
            assert!(matches!(follow_up(&app), Some(FollowUp::InstallGuide)));

            // About still owns input, including the message's own buttons.
            for input in [Action::Activate, Action::Dismiss, Action::OpenInFull] {
                let _ = app.update(Message::FileFeedback(input));
                assert!(app.updates.open);
                assert!(matches!(follow_up(&app), Some(FollowUp::InstallGuide)));
            }

            let _ = app.update(Message::Escape);
            assert!(!app.updates.open);
            assert!(matches!(follow_up(&app), Some(FollowUp::InstallGuide)));
        }
    }

    #[test]
    fn a_late_answer_keeps_its_install_guide_behind_an_atom_label_edit() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let atom = app.tab.doc.add_atom("O", Point::new(0., 0.));
        let answer = not_installed(&app);
        let _ = app.update(Message::AtomText(atom_text::Action::Begin(Some(atom))));
        let _ = app.update(Message::AtomText(atom_text::Action::Input("NH2".into())));
        let draft = |app: &App| {
            app.tab
                .atom_text
                .as_ref()
                .map(|state| state.editor.text().trim_end().to_owned())
        };
        assert_eq!(draft(&app).as_deref(), Some("NH2"));
        let doc = app.tab.doc.clone();

        let _ = app.update(answer);
        assert!(matches!(follow_up(&app), Some(FollowUp::InstallGuide)));

        // The draft still owns input, including the message's own buttons.
        for input in [Action::Activate, Action::Dismiss, Action::OpenInFull] {
            let _ = app.update(Message::FileFeedback(input));
            assert!(matches!(follow_up(&app), Some(FollowUp::InstallGuide)));
        }
        assert_eq!(draft(&app).as_deref(), Some("NH2"));
        assert_eq!(app.tab.doc, doc);

        let _ = app.update(Message::Escape);
        assert!(app.tab.atom_text.is_none());
        assert!(matches!(follow_up(&app), Some(FollowUp::InstallGuide)));
    }

    #[tokio::test]
    async fn a_studio_file_is_left_for_full_reshiki() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("cell.rsk3d");
        let (mut app, _) = App::new();
        let contents = serde_json::json!({
            "format": "reshiki.studio3d.v1",
            "structure": {"name": "Cell", "atoms": [], "bonds": [], "notes": []},
            "repeat": [1, 1, 1],
            "copy_opacity": 0.5,
            "show_cell": true,
            "show_polyhedra": false,
        })
        .to_string();
        std::fs::write(&path, &contents).unwrap();
        let (tabs, doc) = (app.strip().count(), app.tab.doc.clone());
        let opened =
            crate::app::files::prepare_contents(path.clone(), Ok(contents.clone().into_bytes()))
                .await;
        let _ = app.update(Message::FilePrepared(opened));
        assert!(matches!(follow_up(&app), Some(FollowUp::OpenInFull(file)) if *file == path));
        assert!(app.strip().all(|tab| tab.studio3d.is_none()));
        assert_eq!(app.strip().count(), tabs);
        assert_eq!(app.tab.doc, doc);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);

        let request = Request {
            path,
            drawing: None,
        };
        app.full_opened(request, Err(Failure::FileMissing));
        assert!(matches!(follow_up(&app), Some(FollowUp::Open)));
    }

    #[test]
    fn full_does_not_inherit_the_data_folder_of_lite() {
        let command = command("reshiki");
        let changed: Vec<_> = command.get_envs().collect();
        assert_eq!(
            changed,
            [
                (OsStr::new("MORUNO_DATA_DIR"), None),
                (OsStr::new("RESHIKI_DATA_DIR"), None),
            ]
        );
    }

    #[test]
    fn a_missing_file_starts_nothing() {
        let folder = tempfile::tempdir().unwrap();
        assert!(matches!(
            launch(&folder.path().join("gone.rsk")),
            Err(Failure::FileMissing)
        ));
    }
}
