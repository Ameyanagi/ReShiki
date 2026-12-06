//! The AppKit Save panel for drawings and fixed-format exports.
use block2::RcBlock;
use dispatch2::run_on_main;
use objc2::{DefinedClass, MainThreadOnly, define_class, rc::Retained, sel};
use objc2_app_kit::{
    NSApplication, NSModalResponse, NSModalResponseOK, NSPopUpButton, NSSavePanel, NSTextField,
    NSView, NSWindow,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSObject, NSPoint, NSRect, NSSize, NSString, NSURL, NSUserDefaults,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    ffi::OsStr,
    path::{Path, PathBuf},
};
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
pub struct Format {
    pub extension: &'static str,
    pub name: &'static str,
    pub description: &'static str,
}

struct Picker {
    panel: Retained<NSSavePanel>,
    description: Retained<NSTextField>,
    formats: [Format; 4],
    extension: Cell<&'static str>,
    filename_change: RefCell<Option<FilenameChange>>,
}

struct FilenameChange {
    appkit_name: String,
    name: String,
}

impl FilenameChange {
    fn corrected_path(&self, path: &Path) -> Option<PathBuf> {
        (self.appkit_name != self.name && path.file_name()? == OsStr::new(&self.appkit_name))
            .then(|| path.with_file_name(&self.name))
    }
}

pub struct SavePath {
    pub confirmed: PathBuf,
    pub corrected: Option<PathBuf>,
}

/// AppKit selects only the stem of a prefilled name with an allowed suffix.
/// Supply the stem and let the panel complete the filename when saving.
fn filename_suggestion(name: &str, matches_extension: impl Fn(&str) -> bool) -> &str {
    let Some((mut stem, extension)) = name.rsplit_once('.') else {
        return name;
    };
    if stem.is_empty() || !matches_extension(extension) {
        return name;
    }
    while let Some((base, suffix)) = stem.rsplit_once('.')
        && !base.is_empty()
        && suffix.eq_ignore_ascii_case(extension)
    {
        stem = base;
    }
    stem
}

fn switched_filename(
    name: &str,
    previous: &str,
    selected: &str,
    earlier: Option<&FilenameChange>,
) -> Option<FilenameChange> {
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() || !extension.eq_ignore_ascii_case(previous) {
        return None;
    }
    let input = earlier
        .filter(|change| change.appkit_name == name)
        .map_or(name, |change| change.name.as_str());
    let clean = filename_suggestion(input, |ext| ext.eq_ignore_ascii_case(previous));
    Some(FilenameChange {
        appkit_name: format!("{stem}.{selected}"),
        name: format!("{clean}.{selected}"),
    })
}

/// Finder can force the extension visible, leaving it behind when AppKit
/// selects the stem. Remove that extra suffix before the caller checks the
/// actual destination for an existing file.
pub fn correct_visible_extension(path: PathBuf) -> PathBuf {
    let key = NSString::from_str("AppleShowAllExtensions");
    if NSUserDefaults::standardUserDefaults().boolForKey(&key)
        && let Some(corrected) = without_repeated_extension(&path)
    {
        return corrected;
    }
    path
}

fn without_repeated_extension(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let (stem, extension) = name.rsplit_once('.')?;
    let (base, previous) = stem.rsplit_once('.')?;
    (!base.is_empty() && !extension.is_empty() && extension.eq_ignore_ascii_case(previous))
        .then(|| path.with_file_name(stem))
}

define_class!(
    // SAFETY: The state is initialized before NSObject's initializer and
    // AppKit dispatches the popup's action on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Picker]
    struct FormatAction;

    impl FormatAction {
        #[unsafe(method(changeFormat:))]
        fn change_format(&self, popup: &NSPopUpButton) {
            self.ivars().select(popup.indexOfSelectedItem() as usize);
        }
    }
);

impl Picker {
    fn select(&self, index: usize) {
        let Some(format) = self.formats.get(index) else {
            return;
        };
        let previous = self.extension.replace(format.extension);
        if previous == format.extension {
            return;
        }
        set_extensions(&self.panel, [format.extension]);
        let name = self.panel.nameFieldStringValue().to_string();
        let mut change = self.filename_change.borrow_mut();
        *change = switched_filename(&name, previous, format.extension, change.as_ref());
        if let Some(change) = change.as_ref() {
            self.panel
                .setNameFieldStringValue(&NSString::from_str(&change.name));
        }
        self.description
            .setStringValue(&NSString::from_str(format.description));
    }
}

fn set_extensions<'a>(panel: &NSSavePanel, extensions: impl IntoIterator<Item = &'a str>) {
    let extensions: Vec<_> = extensions.into_iter().map(NSString::from_str).collect();
    let extensions = NSArray::from_retained_slice(&extensions);
    // Chemistry formats can have extensions with no registered system type.
    #[allow(deprecated)]
    panel.setAllowedFileTypes(Some(&extensions));
}

fn save_panel(
    main: MainThreadMarker,
    title: &str,
    directory: Option<&Path>,
) -> Retained<NSSavePanel> {
    let panel = NSSavePanel::savePanel(main);
    panel.setMessage(Some(&NSString::from_str(title)));
    panel.setCanCreateDirectories(true);
    panel.setCanSelectHiddenExtension(false);
    panel.setExtensionHidden(true);
    panel.setAllowsOtherFileTypes(false);
    if let Some(directory) = directory.and_then(NSURL::from_directory_path) {
        panel.setDirectoryURL(Some(&directory));
    }
    panel
}

fn show(
    window: &NSWindow,
    panel: Retained<NSSavePanel>,
    action: Option<Retained<FormatAction>>,
    send: oneshot::Sender<Option<SavePath>>,
) {
    let result_panel = panel.clone();
    let send = Cell::new(Some(send));
    let finish = RcBlock::new(move |response: NSModalResponse| {
        result_panel.orderOut(None);
        let path = (response == NSModalResponseOK)
            .then(|| result_panel.URL().and_then(|url| url.to_file_path()))
            .flatten()
            .map(|confirmed| {
                // AppKit may return the filename it derived from the old stem
                // even after accepting the setter. Preserve later user edits.
                let corrected = action.as_ref().and_then(|action| {
                    action
                        .ivars()
                        .filename_change
                        .borrow()
                        .as_ref()?
                        .corrected_path(&confirmed)
                });
                SavePath {
                    confirmed,
                    corrected,
                }
            });
        if let Some(send) = send.take() {
            let _ = send.send(path);
        }
    });
    panel.beginSheetModalForWindow_completionHandler(window, &finish);
}

pub fn choose(
    window: &(impl HasWindowHandle + ?Sized),
    name: &str,
    directory: Option<&Path>,
    formats: [Format; 4],
) -> Result<oneshot::Receiver<Option<SavePath>>, String> {
    let main = MainThreadMarker::new().ok_or("The Save panel needs the main thread")?;
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("The Save panel needs an AppKit window".into());
    };
    // SAFETY: The borrowed AppKit handle points to a live NSView. Everything
    // here runs on the main thread, and the panel retains its parent sheet.
    let view = unsafe { &*handle.ns_view.cast::<NSView>().as_ptr() };
    let window = view.window().ok_or("The Save panel needs an open window")?;
    let panel = save_panel(main, "Save drawing", directory);
    let [initial, ..] = formats;
    set_extensions(&panel, [initial.extension]);
    let stem = filename_suggestion(name, |ext| {
        formats
            .iter()
            .any(|format| ext.eq_ignore_ascii_case(format.extension))
    });
    panel.setNameFieldStringValue(&NSString::from_str(stem));

    let frame = |x, y, width, height| NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
    let accessory = NSView::initWithFrame(NSView::alloc(main), frame(0., 0., 360., 58.));
    let label = NSTextField::labelWithString(&NSString::from_str("Format"), main);
    label.setFrame(frame(0., 34., 70., 20.));
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(main),
        frame(75., 28., 255., 29.),
        false,
    );
    let titles = formats.map(|format| NSString::from_str(format.name));
    popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
    let description = NSTextField::labelWithString(&NSString::from_str(initial.description), main);
    description.setFrame(frame(0., 4., 360., 20.));
    let picker = Picker {
        panel: panel.clone(),
        description: description.clone(),
        formats,
        extension: Cell::new(initial.extension),
        filename_change: RefCell::new(None),
    };
    let action: Retained<FormatAction> =
        unsafe { objc2::msg_send![super(FormatAction::alloc(main).set_ivars(picker)), init] };
    // SAFETY: The action implements this selector and stays alive in the
    // completion handler until the sheet closes.
    unsafe {
        popup.setTarget(Some(&action));
        popup.setAction(Some(sel!(changeFormat:)));
    }
    accessory.addSubview(&label);
    accessory.addSubview(&popup);
    accessory.addSubview(&description);
    panel.setAccessoryView(Some(&accessory));

    let (send, receive) = oneshot::channel();
    show(&window, panel, Some(action), send);
    Ok(receive)
}

pub async fn save_fixed(
    title: &str,
    name: &str,
    directory: Option<&Path>,
    extensions: &[&str],
) -> Option<PathBuf> {
    let name = filename_suggestion(name, |suffix| {
        extensions
            .iter()
            .any(|ext| suffix.eq_ignore_ascii_case(ext))
    });
    let (send, receive) = oneshot::channel();
    run_on_main(move |main| {
        let app = NSApplication::sharedApplication(main);
        let Some(window) = app.mainWindow().or_else(|| app.windows().firstObject()) else {
            return;
        };
        let panel = save_panel(main, title, directory);
        set_extensions(&panel, extensions.iter().copied());
        panel.setNameFieldStringValue(&NSString::from_str(name));
        show(&window, panel, None, send);
    });
    receive.await.ok().flatten().map(|path| path.confirmed)
}

#[cfg(test)]
mod tests {
    use super::{filename_suggestion, switched_filename, without_repeated_extension};
    use std::path::Path;

    #[test]
    fn suggestions_leave_the_allowed_suffix_for_the_panel_to_add() {
        for (name, suffix, expected) in [
            ("drawing.rsk", "rsk", "drawing"),
            ("drawing.rsk.rsk", "rsk", "drawing"),
            ("drawing.v2.PNG", "png", "drawing.v2"),
            ("drawing.v2", "png", "drawing.v2"),
            ("drawing", "png", "drawing"),
            (".rsk", "rsk", ".rsk"),
        ] {
            assert_eq!(
                filename_suggestion(name, |extension| extension.eq_ignore_ascii_case(suffix)),
                expected
            );
        }
    }

    #[test]
    fn suggestions_strip_only_copies_of_the_final_suffix() {
        for (name, expected) in [
            ("experiment.mol.rsk", "experiment.mol"),
            ("foo.RSK.rsk", "foo"),
        ] {
            assert_eq!(
                filename_suggestion(name, |suffix| {
                    ["mol", "rsk"]
                        .iter()
                        .any(|extension| extension.eq_ignore_ascii_case(suffix))
                }),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn appkit_can_add_one_repeated_suffix_when_extensions_are_visible() {
        for (name, expected) in [
            ("folder/foo.rsk.rsk", Some("folder/foo.rsk")),
            ("foo.RSK.rsk", Some("foo.RSK")),
            ("foo.rsk.rsk.rsk", Some("foo.rsk.rsk")),
            ("foo.cdxml.rsk", None),
            ("foo.cdxml", None),
            (".rsk.rsk", None),
        ] {
            assert_eq!(
                without_repeated_extension(Path::new(name)).as_deref(),
                expected.map(Path::new)
            );
        }
    }

    #[test]
    fn changing_format_replaces_only_the_previous_format_suffix() -> Result<(), &'static str> {
        for (name, expected) in [
            ("foo.rsk", Some("foo.cdxml")),
            ("foo.RsK", Some("foo.cdxml")),
            ("foo.rsk.rsk", Some("foo.cdxml")),
            ("foo.notes.rsk", Some("foo.notes.cdxml")),
            ("foo.notes", None),
            ("v1.2 draft", None),
            ("foo.cdxml", None),
            (".rsk", None),
        ] {
            let changed = switched_filename(name, "rsk", "cdxml", None);
            assert_eq!(
                changed.as_ref().map(|change| change.name.as_str()),
                expected
            );
        }

        let first = switched_filename("foo.RSK.rsk", "rsk", "cdxml", None)
            .ok_or("Expected a filename change from ReShiki to CDXML")?;
        assert_eq!(
            first
                .corrected_path(Path::new("folder/foo.RSK.cdxml"))
                .as_deref(),
            Some(Path::new("folder/foo.cdxml"))
        );
        assert_eq!(first.corrected_path(Path::new("other.notes.cdxml")), None);

        let second = switched_filename("foo.RSK.cdxml", "cdxml", "mol", Some(&first))
            .ok_or("Expected a filename change from CDXML to MOL")?;
        assert_eq!(
            second.corrected_path(Path::new("foo.RSK.mol")).as_deref(),
            Some(Path::new("foo.mol"))
        );
        Ok(())
    }

    #[test]
    fn switching_a_plain_filename_needs_no_path_correction() -> Result<(), &'static str> {
        let change = switched_filename("foo.rsk", "rsk", "cdxml", None)
            .ok_or("Expected the field to switch to CDXML")?;
        assert_eq!(change.name, "foo.cdxml");
        assert_eq!(change.corrected_path(Path::new("foo.cdxml")), None);
        assert_eq!(change.corrected_path(Path::new("foo.rsk.cdxml")), None);
        Ok(())
    }

    #[test]
    fn editing_the_stem_between_switches_drops_the_previous_correction() -> Result<(), &'static str>
    {
        let first = switched_filename("foo.rsk.rsk", "rsk", "cdxml", None)
            .ok_or("Expected the first switch to correct the repeated suffix")?;
        assert!(first.corrected_path(Path::new("foo.rsk.cdxml")).is_some());

        let second = switched_filename("bar.rsk.cdxml", "cdxml", "mol", Some(&first))
            .ok_or("Expected the new field to switch to MOL")?;
        assert_eq!(second.name, "bar.rsk.mol");
        assert_eq!(second.corrected_path(Path::new("bar.rsk.mol")), None);
        assert_eq!(second.corrected_path(Path::new("foo.rsk.mol")), None);
        Ok(())
    }
}
