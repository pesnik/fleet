//! The pet's window. On macOS a panel: the only kind that can be clicked
//! without taking the keyboard from the app the person is typing in, and tao
//! has none. Positions are from the top left of the main screen.

use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};
use tao::event_loop::EventLoopWindowTarget;
use tray_icon::menu::Menu;

use crate::UserEvent;

#[cfg(target_os = "macos")]
objc2::define_class!(
    /// A borderless panel never takes the keyboard. This one does, but only
    /// while the person types to the pet.
    // SAFETY: NSPanel may be subclassed, and nothing here needs a Drop.
    #[unsafe(super(objc2_app_kit::NSPanel))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "FleetPetPanel"]
    #[ivars = std::cell::Cell<bool>]
    struct PetPanel;

    impl PetPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            objc2::DefinedClass::ivars(self).get()
        }
    }
);

#[cfg(target_os = "macos")]
pub struct Shell(objc2::rc::Retained<PetPanel>);

#[cfg(target_os = "macos")]
impl Shell {
    pub fn new(_: &EventLoopWindowTarget<UserEvent>, size: (f64, f64)) -> Option<Self> {
        use objc2::{MainThreadMarker, MainThreadOnly};
        use objc2_app_kit::{
            NSAppearance, NSAppearanceCustomization, NSBackingStoreType, NSColor,
            NSFloatingWindowLevel, NSWindowCollectionBehavior, NSWindowStyleMask,
        };
        use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
        let new = PetPanel::alloc(MainThreadMarker::new()?).set_ivars(false.into());
        let place = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.0, size.1));
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        // SAFETY: NSWindow's designated initializer, with the types it takes.
        let panel: objc2::rc::Retained<PetPanel> = unsafe {
            objc2::msg_send![
                super(new),
                initWithContentRect: place,
                styleMask: style,
                backing: NSBackingStoreType::Buffered,
                defer: false,
            ]
        };
        // SAFETY: we own it; AppKit must not free it a second time on close.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setHidesOnDeactivate(false);
        panel.setLevel(NSFloatingWindowLevel);
        // On every desktop, but not over full-screen apps.
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let look = match std::env::var("FLEET_TRAY_THEME").as_deref() {
            Ok("light") => Some("NSAppearanceNameAqua"),
            Ok("dark") => Some("NSAppearanceNameDarkAqua"),
            _ => None,
        };
        if let Some(n) = look {
            let look = NSAppearance::appearanceNamed(&NSString::from_str(n));
            panel.setAppearance(look.as_deref());
        }
        Some(Shell(panel))
    }

    fn view(&self) -> Option<std::ptr::NonNull<std::ffi::c_void>> {
        let v = self.0.contentView()?;
        Some(std::ptr::NonNull::from(&*v).cast())
    }

    pub fn show(&self) {
        self.0.orderFrontRegardless();
    }

    /// AppKit counts from the bottom of the main screen.
    pub fn set_frame(&self, at: (f64, f64), size: (f64, f64)) {
        use objc2_foundation::{NSPoint, NSRect, NSSize};
        let Some(mtm) = objc2::MainThreadMarker::new() else {
            return;
        };
        let main = objc2_app_kit::NSScreen::screens(mtm).firstObject();
        let height = main.map_or(0.0, |s| s.frame().size.height);
        let origin = NSPoint::new(at.0, height - at.1 - size.1);
        let frame = NSRect::new(origin, NSSize::new(size.0, size.1));
        self.0.setFrame_display(frame, true);
    }

    pub fn let_clicks_through(&self, yes: bool) {
        self.0.setIgnoresMouseEvents(yes);
    }

    /// Take the keyboard, or give it back to the app that had it. That app stays
    /// the active one all along.
    pub fn take_keyboard(&self, yes: bool) {
        objc2::DefinedClass::ivars(&*self.0).set(yes);
        if yes {
            self.0.makeKeyWindow();
        } else if self.0.isKeyWindow() {
            // Only a window that leaves gives it back.
            self.0.orderOut(None);
            self.show();
        }
    }

    pub fn menu(&self, menu: &Menu) {
        use tray_icon::menu::ContextMenu;
        if let Some(v) = self.view() {
            // SAFETY: the view belongs to our panel, which outlives the menu.
            unsafe { menu.show_context_menu_for_nsview(v.as_ptr(), None) };
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Shell {
    fn drop(&mut self) {
        self.0.close();
    }
}

#[cfg(target_os = "macos")]
impl HasWindowHandle for Shell {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let view = self.view().ok_or(HandleError::Unavailable)?;
        let raw = raw_window_handle::AppKitWindowHandle::new(view);
        // SAFETY: the view lives as long as the panel, which is borrowed here.
        Ok(unsafe { WindowHandle::borrow_raw(raw.into()) })
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Shell(tao::window::Window);

#[cfg(not(target_os = "macos"))]
impl Shell {
    pub fn new(target: &EventLoopWindowTarget<UserEvent>, size: (f64, f64)) -> Option<Self> {
        let w = tao::window::WindowBuilder::new()
            .with_title("Fleet pet")
            .with_inner_size(tao::dpi::LogicalSize::new(size.0, size.1))
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_always_on_top(true)
            .with_visible_on_all_workspaces(true)
            .with_focusable(false)
            .with_focused(false)
            .with_visible(false);
        Some(Shell(w.build(target).ok()?))
    }

    pub fn show(&self) {
        self.0.set_visible(true);
    }

    pub fn set_frame(&self, at: (f64, f64), size: (f64, f64)) {
        self.0
            .set_inner_size(tao::dpi::LogicalSize::new(size.0, size.1));
        self.0
            .set_outer_position(tao::dpi::LogicalPosition::new(at.0, at.1));
    }

    pub fn let_clicks_through(&self, yes: bool) {
        let _ = self.0.set_ignore_cursor_events(yes);
    }

    pub fn take_keyboard(&self, yes: bool) {
        self.0.set_focusable(yes);
        if yes {
            self.0.set_focus();
        }
    }

    pub fn menu(&self, _: &Menu) {}
}

#[cfg(not(target_os = "macos"))]
impl HasWindowHandle for Shell {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

/// Where the mouse is, in points from the top left of the main screen.
#[cfg(target_os = "macos")]
pub fn cursor(_: &EventLoopWindowTarget<UserEvent>) -> Option<(f64, f64)> {
    let mtm = objc2::MainThreadMarker::new()?;
    let main = objc2_app_kit::NSScreen::screens(mtm).firstObject()?;
    let at = objc2_app_kit::NSEvent::mouseLocation();
    Some((at.x, main.frame().size.height - at.y))
}

/// `None` where the system doesn't say, as on Wayland.
#[cfg(not(target_os = "macos"))]
pub fn cursor(target: &EventLoopWindowTarget<UserEvent>) -> Option<(f64, f64)> {
    let at = target.cursor_position().ok()?;
    let on = target.monitor_from_point(at.x, at.y);
    let scale = on.or_else(|| target.primary_monitor())?.scale_factor();
    let at = at.to_logical::<f64>(scale);
    Some((at.x, at.y))
}

/// The free area of every screen, without menu bar and Dock: x, y, width and
/// height in points from the top left. The main screen comes first.
#[cfg(target_os = "macos")]
pub fn screens(_: &EventLoopWindowTarget<UserEvent>) -> Vec<super::Rect> {
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return vec![];
    };
    let all = objc2_app_kit::NSScreen::screens(mtm);
    let height = all.firstObject().map_or(0.0, |s| s.frame().size.height);
    all.iter()
        .map(|s| {
            let f = s.visibleFrame();
            let top = height - f.origin.y - f.size.height;
            (f.origin.x, top, f.size.width, f.size.height)
        })
        .collect()
}

/// As above, with room for a taskbar: tao doesn't say where it is.
#[cfg(not(target_os = "macos"))]
pub fn screens(target: &EventLoopWindowTarget<UserEvent>) -> Vec<super::Rect> {
    const BAR: f64 = 48.0;
    let main = target.primary_monitor();
    let rest = target.available_monitors();
    let rest = rest.filter(|m| Some(m) != main.as_ref());
    let all = main.clone().into_iter().chain(rest);
    all.map(|m| {
        let s = m.scale_factor();
        let p = m.position().to_logical::<f64>(s);
        let z = m.size().to_logical::<f64>(s);
        (p.x, p.y, z.width, z.height - BAR)
    })
    .collect()
}

/// A window on the screen: where it is, in points from the top left, and the
/// name of the app it belongs to. Never its title or what it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub id: u32,
    pub at: super::Rect,
    pub app: String,
}

/// The ordinary windows on the screen, the front one first. The system tells this
/// without the screen recording permission.
#[cfg(target_os = "macos")]
pub fn windows() -> Vec<Place> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_core_foundation::{CFRetained, CFString};
    use objc2_core_graphics::{
        kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerPID,
        CGWindowListCopyWindowInfo, CGWindowListOption,
    };
    use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
    type Info = NSDictionary<NSString, AnyObject>;
    let which = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(which, 0) else {
        return vec![];
    };
    let raw = CFRetained::into_raw(list).as_ptr().cast::<NSArray<Info>>();
    // SAFETY: the documented contents, an array of dictionaries with string keys,
    // and arrays, dictionaries and strings are the same objects in both frameworks.
    let Some(list) = (unsafe { Retained::from_raw(raw) }) else {
        return vec![];
    };
    let number = |d: &Info, key: &NSString| -> Option<f64> {
        let v = d.objectForKey(key)?;
        Some(v.downcast_ref::<NSNumber>()?.doubleValue())
    };
    // SAFETY: as above.
    let key = |k: &'static CFString| unsafe { &*(k as *const CFString).cast::<NSString>() };
    // SAFETY: constants of the system.
    let (layer, alpha, pid, id, bounds) = unsafe {
        (
            key(kCGWindowLayer),
            key(kCGWindowAlpha),
            key(kCGWindowOwnerPID),
            key(kCGWindowNumber),
            key(kCGWindowBounds),
        )
    };
    let own = f64::from(std::process::id());
    let part = |d: &Info, k: &str| number(d, &NSString::from_str(k));
    list.iter()
        .filter(|w| {
            number(w, layer) == Some(0.0)
                && number(w, alpha).is_some_and(|a| a > 0.1)
                && number(w, pid) != Some(own)
        })
        .filter_map(|w| {
            let at = w.objectForKey(bounds)?;
            // SAFETY: the documented contents of this key.
            let at: Retained<Info> = unsafe { Retained::cast_unchecked(at) };
            let (x, y) = (part(&at, "X")?, part(&at, "Y")?);
            let place = (x, y, part(&at, "Width")?, part(&at, "Height")?);
            let app = objc2_app_kit::NSRunningApplication::runningApplicationWithProcessIdentifier(
                number(&w, pid)? as i32,
            );
            Some(Place {
                id: number(&w, id)? as u32,
                at: place,
                app: app
                    .and_then(|a| a.localizedName())
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
            })
        })
        .take(40)
        .collect()
}

/// Elsewhere it has the bottom of the screen.
#[cfg(not(target_os = "macos"))]
pub fn windows() -> Vec<Place> {
    vec![]
}

/// Seconds since the person last pressed a key. Not which one: the system tells
/// nobody that without permission, and Fleet doesn't ask.
#[cfg(target_os = "macos")]
pub fn since_key() -> Option<f64> {
    use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
    Some(CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::CombinedSessionState,
        CGEventType::KeyDown,
    ))
}

#[cfg(not(target_os = "macos"))]
pub fn since_key() -> Option<f64> {
    None
}

/// Whether somebody is using a microphone, as in a meeting: then the pet makes no
/// sound. This asks the system if one is on; it never listens. Elsewhere than on
/// a Mac Fleet can't tell.
#[cfg(target_os = "macos")]
pub fn mic_in_use() -> bool {
    #[repr(C)]
    struct Address(u32, u32, u32);
    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyData(
            of: u32,
            address: *const Address,
            qualifier_size: u32,
            qualifier: *const std::ffi::c_void,
            size: *mut u32,
            data: *mut u32,
        ) -> i32;
    }
    let ask = |of: u32, what: &[u8; 4]| {
        // Scope "glob", the main element.
        let at = Address(u32::from_be_bytes(*what), u32::from_be_bytes(*b"glob"), 0);
        let (mut size, mut v) = (4u32, 0u32);
        // SAFETY: both properties are one u32, which is what `size` says.
        let r =
            unsafe { AudioObjectGetPropertyData(of, &at, 0, std::ptr::null(), &mut size, &mut v) };
        (r == 0).then_some(v)
    };
    // The system object (1) knows the default input, which knows if it runs.
    ask(1, b"dIn ")
        .filter(|mic| *mic != 0)
        .and_then(|mic| ask(mic, b"gone"))
        .is_some_and(|on| on != 0)
}

#[cfg(not(target_os = "macos"))]
pub fn mic_in_use() -> bool {
    false
}

/// The computer is saving its battery.
pub fn saving_power() -> bool {
    #[cfg(target_os = "macos")]
    return objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled();
    #[cfg(not(target_os = "macos"))]
    false
}
