use super::*;

#[test]
fn modifier_flags_map_to_appkit_flags() {
    let flags = Modifiers {
        command: true,
        shift: true,
        option: true,
        control: false,
    }
    .to_appkit();
    assert!(flags.contains(NSEventModifierFlags::Command));
    assert!(flags.contains(NSEventModifierFlags::Shift));
    assert!(flags.contains(NSEventModifierFlags::Option));
    assert!(!flags.contains(NSEventModifierFlags::Control));
    assert!(Modifiers::default().to_appkit().is_empty());
}

#[test]
fn system_actions_resolve_to_appkit_selectors() {
    assert_eq!(SystemAction::Hide.selector(), sel!(hide:));
    assert_eq!(
        SystemAction::HideOthers.selector(),
        sel!(hideOtherApplications:)
    );
    assert_eq!(
        SystemAction::ShowAll.selector(),
        sel!(unhideAllApplications:)
    );
    assert_eq!(SystemAction::Minimize.selector(), sel!(performMiniaturize:));
    assert_eq!(SystemAction::Zoom.selector(), sel!(performZoom:));
    assert_eq!(
        SystemAction::BringAllToFront.selector(),
        sel!(arrangeInFront:)
    );
    assert_eq!(
        SystemAction::ToggleFullScreen.selector(),
        sel!(toggleFullScreen:)
    );
}

#[test]
fn install_rejects_background_threads_without_panicking() {
    let result = std::thread::spawn(|| install(&[]).map(|_| ())).join();
    assert!(matches!(result, Ok(Err(_))));
}
