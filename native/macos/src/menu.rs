//! Native macOS top menu bar (`NSMenu`) wired into ReShiki's event stream.
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationDidFinishLaunchingNotification, NSEventModifierFlags, NSMenu,
    NSMenuDelegate, NSMenuItem,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol, NSString,
};
use std::cell::{Cell, RefCell};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

#[cfg(test)]
mod tests;

/// Modifier keys displayed alongside a menu item's key equivalent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

impl Modifiers {
    fn to_appkit(self) -> NSEventModifierFlags {
        let mut flags = NSEventModifierFlags::empty();
        if self.command {
            flags |= NSEventModifierFlags::Command;
        }
        if self.shift {
            flags |= NSEventModifierFlags::Shift;
        }
        if self.option {
            flags |= NSEventModifierFlags::Option;
        }
        if self.control {
            flags |= NSEventModifierFlags::Control;
        }
        flags
    }
}

/// Key equivalent displayed on a menu item (e.g. `"s"` + Command for Command+S).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEquivalent {
    pub key: &'static str,
    pub modifiers: Modifiers,
}

/// Standard AppKit responder-chain actions handled natively by macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemAction {
    Hide,
    HideOthers,
    ShowAll,
    Minimize,
    Zoom,
    BringAllToFront,
    ToggleFullScreen,
}

impl SystemAction {
    fn selector(self) -> Sel {
        match self {
            Self::Hide => sel!(hide:),
            Self::HideOthers => sel!(hideOtherApplications:),
            Self::ShowAll => sel!(unhideAllApplications:),
            Self::Minimize => sel!(performMiniaturize:),
            Self::Zoom => sel!(performZoom:),
            Self::BringAllToFront => sel!(arrangeInFront:),
            Self::ToggleFullScreen => sel!(toggleFullScreen:),
        }
    }
}

/// One entry in a macOS menu or submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Command {
        id: u32,
        title: &'static str,
        shortcut: Option<KeyEquivalent>,
    },
    System {
        title: &'static str,
        action: SystemAction,
        shortcut: Option<KeyEquivalent>,
    },
    Services {
        title: &'static str,
    },
    Submenu {
        title: &'static str,
        items: Vec<Item>,
    },
    Separator,
}

/// Role of a top-level menu in `NSApplication`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuRole {
    Application,
    Standard,
    Window,
    Help,
}

/// One top-level menu in the macOS menu bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopMenu {
    pub title: &'static str,
    pub role: MenuRole,
    /// When true, key equivalents on this menu's items are displayed whenever
    /// any menu is open, and cleared while the menu bar is closed so AppKit
    /// never steals shortcuts from Iced's focused text inputs or modal gates.
    pub passthrough_keys: bool,
    pub items: Vec<Item>,
}

struct PassthroughItem {
    item: Retained<NSMenuItem>,
    key: Retained<NSString>,
    modifiers: NSEventModifierFlags,
}

struct DelegateIvars {
    open_depth: Cell<usize>,
    passthrough_items: RefCell<Vec<PassthroughItem>>,
}

impl DelegateIvars {
    fn set_shortcuts_visible(&self, visible: bool) {
        let Ok(items) = self.passthrough_items.try_borrow() else {
            return;
        };
        let empty = NSString::from_str("");
        for entry in items.iter() {
            if visible {
                entry.item.setKeyEquivalent(&entry.key);
                entry.item.setKeyEquivalentModifierMask(entry.modifiers);
            } else {
                entry.item.setKeyEquivalent(&empty);
                entry
                    .item
                    .setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
            }
        }
    }
}

define_class!(
    // SAFETY: NSObject has no extra subclassing invariants; ivars hold an
    // owned unbounded sender, and Drop is not implemented.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = UnboundedSender<u32>]
    struct MenuTarget;

    impl MenuTarget {
        // SAFETY: Standard AppKit menu-item target-action signature.
        #[unsafe(method(handleMenuAction:))]
        fn handle_menu_action(&self, sender: Option<&NSMenuItem>) {
            let Some(item) = sender else {
                return;
            };
            if let Ok(id) = u32::try_from(item.tag()) {
                let _ = self.ivars().send(id);
            }
        }
    }
);

define_class!(
    // SAFETY: NSObject has no extra subclassing invariants; ivars hold
    // main-thread state only, and Drop is not implemented.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = DelegateIvars]
    struct MenuShortcutDelegate;

    unsafe impl NSObjectProtocol for MenuShortcutDelegate {}

    unsafe impl NSMenuDelegate for MenuShortcutDelegate {
        #[unsafe(method(menuWillOpen:))]
        fn menu_will_open(&self, _menu: &NSMenu) {
            let ivars = self.ivars();
            let prev = ivars.open_depth.get();
            ivars.open_depth.set(prev.saturating_add(1));
            if prev == 0 {
                ivars.set_shortcuts_visible(true);
            }
        }

        #[unsafe(method(menuDidClose:))]
        fn menu_did_close(&self, _menu: &NSMenu) {
            let ivars = self.ivars();
            let next = ivars.open_depth.get().saturating_sub(1);
            ivars.open_depth.set(next);
            if next == 0 {
                ivars.set_shortcuts_visible(false);
            }
        }
    }
);

define_class!(
    // SAFETY: NSObject has no extra subclassing invariants; zero-sized ivars,
    // no Drop implementation.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct LaunchObserver;

    impl LaunchObserver {
        // SAFETY: Notification observers receive one NSNotification reference.
        #[unsafe(method(didFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            // winit installs its minimal default menu inside its own
            // `applicationDidFinishLaunching:` delegate callback. Dispatching
            // asynchronously onto the main queue applies ReShiki's menu bar
            // immediately after winit finishes launch setup.
            DispatchQueue::main().exec_async(|| {
                if let Some(main) = MainThreadMarker::new() {
                    apply_installed(main);
                }
            });
        }
    }
);

struct InstalledMenu {
    menubar: Retained<NSMenu>,
    services_menu: Option<Retained<NSMenu>>,
    windows_menu: Option<Retained<NSMenu>>,
    help_menu: Option<Retained<NSMenu>>,
    delegated_menus: Vec<Retained<NSMenu>>,
    command_items: Vec<Retained<NSMenuItem>>,
    _target: Retained<MenuTarget>,
    _delegate: Retained<MenuShortcutDelegate>,
}

impl InstalledMenu {
    fn apply(&self, main: MainThreadMarker) {
        let app = NSApplication::sharedApplication(main);
        app.setMainMenu(Some(&self.menubar));
        if let Some(services) = &self.services_menu {
            app.setServicesMenu(Some(services));
        }
        if let Some(windows) = &self.windows_menu {
            app.setWindowsMenu(Some(windows));
        }
        if let Some(help) = &self.help_menu {
            app.setHelpMenu(Some(help));
        }
    }

    fn detach(&self, main: MainThreadMarker) {
        for menu in &self.delegated_menus {
            menu.setDelegate(None);
        }
        for item in &self.command_items {
            // SAFETY: Clearing the menu item's weak target before the target
            // object is released prevents dangling target references.
            unsafe {
                item.setTarget(None);
            }
        }
        let app = NSApplication::sharedApplication(main);
        if app
            .mainMenu()
            .is_some_and(|current| Retained::as_ptr(&current) == Retained::as_ptr(&self.menubar))
        {
            app.setMainMenu(None);
        }
    }
}

thread_local! {
    static INSTALLED: RefCell<Option<InstalledMenu>> = const { RefCell::new(None) };
}

fn apply_installed(main: MainThreadMarker) {
    INSTALLED.with(|slot| {
        if let Ok(installed) = slot.try_borrow()
            && let Some(installed) = installed.as_ref()
        {
            installed.apply(main);
        }
    });
}

/// Keep this guard alive on the main thread until the application exits.
pub struct MenuGuard {
    observer: Retained<LaunchObserver>,
}

impl Drop for MenuGuard {
    fn drop(&mut self) {
        // SAFETY: `self.observer` was registered on the default notification
        // center during `install` and is still retained here.
        unsafe {
            NSNotificationCenter::defaultCenter().removeObserver(&self.observer);
        }
        let installed =
            INSTALLED.with(|slot| slot.try_borrow_mut().ok().and_then(|mut s| s.take()));
        if let (Some(installed), Some(main)) = (installed, MainThreadMarker::new()) {
            installed.detach(main);
        }
    }
}

/// Install the macOS menu bar on the main thread and return a guard plus the
/// stream of triggered command IDs.
pub fn install(menus: &[TopMenu]) -> Result<(MenuGuard, UnboundedReceiver<u32>), String> {
    let main =
        MainThreadMarker::new().ok_or("The macOS menu bar must be installed on the main thread")?;
    let app = NSApplication::sharedApplication(main);
    let (sender, receiver) = mpsc::unbounded_channel();
    let installed = build_installed_menu(main, menus, sender)?;
    installed.apply(main);

    let previous = INSTALLED
        .with(|slot| {
            slot.try_borrow_mut()
                .map(|mut current| current.replace(installed))
        })
        .map_err(|_| "The macOS menu bar is already being updated")?;
    if let Some(previous) = previous {
        previous.detach(main);
    }

    let allocated = LaunchObserver::alloc(main).set_ivars(());
    // SAFETY: `LaunchObserver` inherits `NSObject`'s zero-arg `init` and has
    // initialized ivars.
    let observer: Retained<LaunchObserver> = unsafe { msg_send![super(allocated), init] };
    // SAFETY: `observer` implements `didFinishLaunching:`, stays alive inside
    // `MenuGuard`, and `NSApplicationDidFinishLaunchingNotification` is an
    // immutable AppKit constant.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &observer,
            sel!(didFinishLaunching:),
            Some(NSApplicationDidFinishLaunchingNotification),
            Some(&app),
        );
    }
    Ok((MenuGuard { observer }, receiver))
}

fn build_installed_menu(
    main: MainThreadMarker,
    menus: &[TopMenu],
    sender: UnboundedSender<u32>,
) -> Result<InstalledMenu, String> {
    let allocated_target = MenuTarget::alloc(main).set_ivars(sender);
    // SAFETY: `MenuTarget` inherits `NSObject`'s zero-arg `init` with valid ivars.
    let target: Retained<MenuTarget> = unsafe { msg_send![super(allocated_target), init] };

    let allocated_delegate = MenuShortcutDelegate::alloc(main).set_ivars(DelegateIvars {
        open_depth: Cell::new(0),
        passthrough_items: RefCell::new(Vec::new()),
    });
    // SAFETY: `MenuShortcutDelegate` inherits `NSObject`'s zero-arg `init`.
    let delegate: Retained<MenuShortcutDelegate> =
        unsafe { msg_send![super(allocated_delegate), init] };

    let menubar = NSMenu::new(main);
    let mut services_menu = None;
    let mut windows_menu = None;
    let mut help_menu = None;
    let mut delegated_menus = Vec::new();
    let mut command_items = Vec::new();
    let mut passthrough_items = Vec::new();

    for top in menus {
        let top_item = NSMenuItem::new(main);
        menubar.addItem(&top_item);

        let title = NSString::from_str(top.title);
        let submenu = NSMenu::initWithTitle(main.alloc(), &title);
        submenu.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        delegated_menus.push(submenu.clone());
        populate_menu(
            main,
            &submenu,
            &top.items,
            top.passthrough_keys,
            &target,
            &delegate,
            &mut services_menu,
            &mut delegated_menus,
            &mut command_items,
            &mut passthrough_items,
        )?;
        top_item.setSubmenu(Some(&submenu));

        match top.role {
            MenuRole::Application | MenuRole::Standard => {}
            MenuRole::Window => windows_menu = Some(submenu),
            MenuRole::Help => help_menu = Some(submenu),
        }
    }

    *delegate
        .ivars()
        .passthrough_items
        .try_borrow_mut()
        .map_err(|_| "Could not store passthrough menu shortcuts")? = passthrough_items;

    Ok(InstalledMenu {
        menubar,
        services_menu,
        windows_menu,
        help_menu,
        delegated_menus,
        command_items,
        _target: target,
        _delegate: delegate,
    })
}

#[allow(clippy::too_many_arguments)]
fn populate_menu(
    main: MainThreadMarker,
    menu: &NSMenu,
    items: &[Item],
    passthrough_keys: bool,
    target: &MenuTarget,
    delegate: &Retained<MenuShortcutDelegate>,
    services_menu: &mut Option<Retained<NSMenu>>,
    delegated_menus: &mut Vec<Retained<NSMenu>>,
    command_items: &mut Vec<Retained<NSMenuItem>>,
    passthrough_items: &mut Vec<PassthroughItem>,
) -> Result<(), String> {
    for entry in items {
        match entry {
            Item::Separator => {
                menu.addItem(&NSMenuItem::separatorItem(main));
            }
            Item::Command {
                id,
                title,
                shortcut,
            } => {
                let immediate_shortcut = (!passthrough_keys).then_some(shortcut.as_ref()).flatten();
                let item = make_item(
                    main,
                    title,
                    Some(sel!(handleMenuAction:)),
                    immediate_shortcut,
                );
                let tag = isize::try_from(*id)
                    .map_err(|_| format!("Menu command id {id} exceeds NSInteger range"))?;
                item.setTag(tag);
                // SAFETY: `target` implements `handleMenuAction:` and is kept
                // alive inside `InstalledMenu` until `detach` clears targets.
                unsafe {
                    item.setTarget(Some(target));
                }
                if passthrough_keys && let Some(shortcut) = shortcut {
                    passthrough_items.push(PassthroughItem {
                        item: item.clone(),
                        key: NSString::from_str(shortcut.key),
                        modifiers: shortcut.modifiers.to_appkit(),
                    });
                }
                menu.addItem(&item);
                command_items.push(item);
            }
            Item::System {
                title,
                action,
                shortcut,
            } => {
                let item = make_item(main, title, Some(action.selector()), shortcut.as_ref());
                menu.addItem(&item);
            }
            Item::Services { title } => {
                let item = make_item(main, title, None, None);
                let submenu = NSMenu::initWithTitle(main.alloc(), &NSString::from_str(title));
                item.setSubmenu(Some(&submenu));
                menu.addItem(&item);
                *services_menu = Some(submenu);
            }
            Item::Submenu { title, items } => {
                let item = make_item(main, title, None, None);
                let submenu = NSMenu::initWithTitle(main.alloc(), &NSString::from_str(title));
                submenu.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
                delegated_menus.push(submenu.clone());
                populate_menu(
                    main,
                    &submenu,
                    items,
                    passthrough_keys,
                    target,
                    delegate,
                    services_menu,
                    delegated_menus,
                    command_items,
                    passthrough_items,
                )?;
                item.setSubmenu(Some(&submenu));
                menu.addItem(&item);
            }
        }
    }
    Ok(())
}

fn make_item(
    main: MainThreadMarker,
    title: &str,
    action: Option<Sel>,
    shortcut: Option<&KeyEquivalent>,
) -> Retained<NSMenuItem> {
    let title = NSString::from_str(title);
    let key = NSString::from_str(shortcut.map_or("", |shortcut| shortcut.key));
    // SAFETY: `action` is either `None`, our own `handleMenuAction:`, or a
    // standard AppKit responder selector.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(main.alloc(), &title, action, &key)
    };
    if let Some(shortcut) = shortcut {
        item.setKeyEquivalentModifierMask(shortcut.modifiers.to_appkit());
    }
    item
}
