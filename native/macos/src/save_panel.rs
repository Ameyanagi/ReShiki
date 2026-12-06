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
    cell::Cell,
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
}

/// AppKit selects only the stem of a prefilled name with an allowed suffix.
/// Supply the stem and let the panel complete the filename when saving.
fn filename_suggestion(mut name: &str, matches_extension: impl Fn(&str) -> bool) -> &str {
    while let Some((stem, extension)) = name.rsplit_once('.')
        && !stem.is_empty()
        && matches_extension(extension)
    {
        name = stem;
    }
    name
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
        let entered = self.panel.nameFieldStringValue().to_string();
        let stem = filename_suggestion(&entered, |ext| {
            self.formats
                .iter()
                .any(|format| ext.eq_ignore_ascii_case(format.extension))
        });
        set_extensions(&self.panel, [format.extension]);
        self.panel
            .setNameFieldStringValue(&NSString::from_str(stem));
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
    send: oneshot::Sender<Option<PathBuf>>,
) {
    let result_panel = panel.clone();
    let send = Cell::new(Some(send));
    let finish = RcBlock::new(move |response: NSModalResponse| {
        // Retain the accessory's target until the sheet closes.
        let _ = &action;
        result_panel.orderOut(None);
        let path = (response == NSModalResponseOK)
            .then(|| result_panel.URL().and_then(|url| url.to_file_path()))
            .flatten();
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
) -> Result<oneshot::Receiver<Option<PathBuf>>, String> {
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
    panel.setNameFieldStringValue(&NSString::from_str(name));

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
    let description = NSTextField::labelWithString(&NSString::from_str(""), main);
    description.setFrame(frame(0., 4., 360., 20.));
    let picker = Picker {
        panel: panel.clone(),
        description: description.clone(),
        formats,
    };
    picker.select(0);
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
    receive.await.ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::{filename_suggestion, without_repeated_extension};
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
}
