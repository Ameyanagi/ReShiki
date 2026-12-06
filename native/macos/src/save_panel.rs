//! One AppKit Save panel with a format picker and a short explanation.
use block2::RcBlock;
use objc2::{DefinedClass, MainThreadOnly, define_class, rc::Retained, sel};
use objc2_app_kit::{NSModalResponseOK, NSPopUpButton, NSSavePanel, NSTextField, NSView};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSObject, NSPoint, NSRect, NSSize, NSString, NSURL,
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
        let path = Path::new(&entered);
        let stem = if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                self.formats
                    .iter()
                    .any(|f| ext.eq_ignore_ascii_case(f.extension))
            }) {
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or(&entered)
        } else {
            &entered
        };
        let extensions = NSArray::from_retained_slice(&[NSString::from_str(format.extension)]);
        // An extension is accepted even when macOS has no registered document
        // type for a chemistry format.
        #[allow(deprecated)]
        self.panel.setAllowedFileTypes(Some(&extensions));
        self.panel
            .setNameFieldStringValue(&NSString::from_str(&format!("{stem}.{}", format.extension)));
        self.description
            .setStringValue(&NSString::from_str(format.description));
    }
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
    let panel = NSSavePanel::savePanel(main);
    panel.setMessage(Some(&NSString::from_str("Save drawing")));
    panel.setCanCreateDirectories(true);
    panel.setCanSelectHiddenExtension(false);
    panel.setExtensionHidden(false);
    panel.setAllowsOtherFileTypes(false);
    panel.setNameFieldStringValue(&NSString::from_str(name));
    if let Some(directory) = directory.and_then(NSURL::from_directory_path) {
        panel.setDirectoryURL(Some(&directory));
    }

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
    let send = Cell::new(Some(send));
    let finish = RcBlock::new(move |response| {
        let panel = &action.ivars().panel;
        panel.orderOut(None);
        let path = (response == NSModalResponseOK)
            .then(|| panel.URL().and_then(|url| url.to_file_path()))
            .flatten();
        if let Some(send) = send.take() {
            let _ = send.send(path);
        }
    });
    panel.beginSheetModalForWindow_completionHandler(&window, &finish);
    Ok(receive)
}
