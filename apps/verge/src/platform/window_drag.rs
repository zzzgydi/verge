//! Keep the window on the active Space throughout a cross-display drag.
use objc2::{MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSEvent, NSEventType, NSPanel, NSScreen, NSWindow,
    NSWindowCollectionBehavior as Behavior, NSWindowNumberListOptions, NSWindowOrderingMode,
    NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSPointInRect, NSRect, NSSize};

pub(crate) struct WindowDrag {
    window: Retained<NSWindow>,
    source: NSRect,
    display: NSRect,
    grab: NSPoint,
    last_recovery: Option<NSRect>,
}

impl WindowDrag {
    pub(crate) fn begin() -> Option<Self> {
        let marker = MainThreadMarker::new()?;
        if NSScreen::screens(marker).len() < 2 || !NSScreen::screensHaveSeparateSpaces(marker) {
            return None;
        }
        let event = NSApplication::sharedApplication(marker).currentEvent()?;
        if event.r#type() != NSEventType::LeftMouseDown {
            return None;
        }
        let window = event.window(marker)?;
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return None;
        }
        let source = window.screen()?.frame();
        Some(Self {
            source,
            display: source,
            grab: event.locationInWindow(),
            last_recovery: None,
            window,
        })
    }

    pub(crate) fn left_button_down() -> bool {
        NSEvent::pressedMouseButtons() & 1 != 0
    }

    /// Run on the native move notification. Respect the frame chosen by
    /// WindowServer, even if the pointer has advanced to the next sample.
    pub(crate) fn moved(&mut self, host: &mut Option<FullScreenHost>) -> bool {
        let frame = self.window.frame();
        if NSPointInRect(frame.mid(), self.display) || !self.can_move() {
            return false;
        }
        self.place(host, frame, true)
    }

    fn can_move(&self) -> bool {
        self.window.isVisible()
            && !self.window.isMiniaturized()
            && !self
                .window
                .styleMask()
                .contains(NSWindowStyleMask::FullScreen)
    }

    /// Return true only when a new host needs activation.
    pub(crate) fn update(&mut self, host: &mut Option<FullScreenHost>, held: bool) -> bool {
        self.update_at(host, NSEvent::mouseLocation(), held)
    }

    fn update_at(&mut self, host: &mut Option<FullScreenHost>, mouse: NSPoint, held: bool) -> bool {
        if !self.can_move() {
            return false;
        }
        let current = self.window.frame();
        let Some(frame) = drag_frame(current, self.source, mouse, self.grab, self.last_recovery)
        else {
            return false;
        };
        self.place(host, frame, held)
    }

    fn place(&mut self, host: &mut Option<FullScreenHost>, frame: NSRect, held: bool) -> bool {
        let marker = MainThreadMarker::new().expect("window drag requires the main thread");
        let window = &self.window;
        let current = window.frame();
        let Some(target) = NSScreen::screens(marker)
            .iter()
            .find(|screen| NSPointInRect(frame.mid(), screen.frame()))
        else {
            return false;
        };

        let crossed = target.frame() != self.display;
        self.display = target.frame();

        // WindowServer keeps dragging the child at its original grab offset.
        // Moving the old panel as well would apply a second displacement.
        let leaving_host = host
            .take_if(|old| !NSPointInRect(old.panel.frame().origin, self.display))
            .is_some();
        // Join the destination before moving if AppKit still reports the
        // source frame or we just detached from another display.
        let pre_attach = held
            && (leaving_host || (crossed && frame != current))
            && window.parentWindow().is_none();
        if pre_attach {
            *host = Some(FullScreenHost::attach(window.clone(), &target, marker));
        }
        if frame != window.frame() {
            let origin = if held {
                frame.origin
            } else {
                window
                    .constrainFrameRect_toScreen(frame, Some(&target))
                    .origin
            };
            window.setFrameOrigin(origin);
        }
        // During a crossing isOnActiveSpace can still describe the source.
        // Only ask for our own windows on the active Space, once per crossing.
        let unparented = window.parentWindow().is_none();
        let listed = if crossed && unparented {
            let number = window.windowNumber();
            NSWindow::windowNumbersWithOptions(NSWindowNumberListOptions::empty(), marker)
                .map(|ids| ids.iter().any(|id| id.integerValue() == number))
        } else {
            None
        };
        let attach = unparented && needs_host(window.isOnActiveSpace(), listed);
        if attach {
            *host = Some(FullScreenHost::attach(window.clone(), &target, marker));
        }
        if self.last_recovery.is_some() || attach || pre_attach || frame != current {
            self.last_recovery = Some(window.frame());
        }
        pre_attach || attach
    }
}

fn needs_host(on_active_space: bool, listed: Option<bool>) -> bool {
    !on_active_space || listed == Some(false)
}

// A nonactivating panel can join a different app's full-screen Space. The
// normal GPUI window follows it as a child and keeps its own input and focus.
pub(crate) struct FullScreenHost {
    panel: Retained<NSPanel>,
    window: Retained<NSWindow>,
    behavior: Behavior,
}

impl FullScreenHost {
    fn attach(window: Retained<NSWindow>, target: &NSScreen, marker: MainThreadMarker) -> Self {
        // Keep the 1-point parent away from the menu bar and the display seam.
        let point = target.visibleFrame().mid();
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(marker),
            NSRect::new(point, NSSize::new(1., 1.)),
            NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setIgnoresMouseEvents(true);
        panel.setExcludedFromWindowsMenu(true);
        panel.setHidesOnDeactivate(false);
        panel.setCollectionBehavior(
            Behavior::MoveToActiveSpace
                | Behavior::CanJoinAllApplications
                | Behavior::FullScreenAuxiliary,
        );
        panel.setFrameOrigin(point);
        panel.orderFrontRegardless();
        // AppKit changes the child's level and cycling behavior on attachment.
        let behavior = window.collectionBehavior();
        let level = window.level();
        // SAFETY: The new panel and the unparented window are distinct live
        // windows on the main thread. Both are retained until detachment.
        unsafe { panel.addChildWindow_ordered(&window, NSWindowOrderingMode::Above) };
        // Child windows otherwise lose the green button's own full-screen action.
        let primary = behavior - Behavior::FullScreenAuxiliary - Behavior::FullScreenNone;
        window.setCollectionBehavior(primary | Behavior::FullScreenPrimary);
        window.setLevel(level);
        window.makeKeyAndOrderFront(None);
        Self {
            panel,
            window,
            behavior,
        }
    }
}

impl Drop for FullScreenHost {
    fn drop(&mut self) {
        self.panel.removeChildWindow(&self.window);
        self.window.setCollectionBehavior(self.behavior);
        self.panel.orderOut(None);
    }
}

/// Let WindowServer move and snap the window. After a Space correction,
/// reconstruct stalled frames from the grab point, including on release.
fn drag_frame(
    current: NSRect,
    source: NSRect,
    mouse: NSPoint,
    grab: NSPoint,
    last_recovery: Option<NSRect>,
) -> Option<NSRect> {
    let origin = NSPoint::new(mouse.x - grab.x, mouse.y - grab.y);
    let intended = NSRect::new(origin, current.size);
    if last_recovery == Some(current) {
        return Some(intended);
    }
    if !NSPointInRect(current.mid(), source) {
        return Some(current);
    }
    // A top-edge grab can leave the pointer on the source for half a
    // window height after the center has crossed to the display below.
    if !NSPointInRect(intended.mid(), source) {
        return Some(intended);
    }
    // A native move back to the source still needs to release the old host.
    last_recovery.map(|_| current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossing_does_not_wait_for_the_active_space_flag_to_catch_up() {
        // AppKit can still say "active" after the window has left the visible list.
        assert!(needs_host(true, Some(false)));
        assert!(!needs_host(true, Some(true)));
        // No list on ordinary moves or when the query is unavailable.
        assert!(!needs_host(true, None));
        assert!(needs_host(false, None));
    }

    #[test]
    fn a_native_crossing_is_detected_while_the_titlebar_is_still_on_the_source() {
        let source = NSRect::new(NSPoint::ZERO, NSSize::new(1920., 1080.));
        let current = NSRect::new(NSPoint::new(90., -406.), NSSize::new(1100., 720.));
        let mouse = NSPoint::new(620., 294.);
        let grab = NSPoint::new(530., 700.);
        assert!(NSPointInRect(mouse, source));
        let stale = NSRect::new(NSPoint::new(90., 100.), current.size);
        assert_eq!(drag_frame(stale, source, mouse, grab, None), Some(current));
        assert_eq!(
            drag_frame(current, source, mouse, grab, None),
            Some(current)
        );
    }

    #[test]
    fn cross_display_drop_preserves_the_native_frame_or_recovers_a_rejected_move() {
        let source = NSRect::new(NSPoint::ZERO, NSSize::new(1920., 1080.));
        let size = NSSize::new(1100., 720.);
        let original = NSRect::new(NSPoint::new(206., 148.), size);
        let grab = NSPoint::new(900., 700.);
        let mouse = NSPoint::new(-600., 640.);
        let recovered = NSRect::new(NSPoint::new(-1500., -60.), size);
        assert_eq!(
            drag_frame(original, source, mouse, grab, None),
            Some(recovered)
        );

        let snapped = NSRect::new(NSPoint::new(-1450., 0.), size);
        assert_eq!(
            drag_frame(snapped, source, mouse, grab, Some(recovered)),
            Some(snapped)
        );
        let at_edge = NSPoint::new(-10., 640.);
        let left_grab = NSPoint::new(20., 700.);
        assert_eq!(drag_frame(original, source, at_edge, left_grab, None), None);
    }

    #[test]
    fn reversing_a_hosted_drag_preserves_the_grab_offset_in_both_directions() {
        let source = NSRect::new(NSPoint::ZERO, NSSize::new(1920., 1080.));
        let grab = NSPoint::new(530., 700.);
        let size = NSSize::new(1100., 720.);
        let below = NSRect::new(NSPoint::new(38., -365.), size);
        let above = NSRect::new(NSPoint::new(45., -355.), size);

        // Only ten points across the seam. The child must not inherit a
        // display-sized translation from its old parent.
        let up = NSPoint::new(575., 345.);
        let down = NSPoint::new(568., 335.);
        assert_eq!(
            drag_frame(below, source, up, grab, Some(below)),
            Some(above)
        );
        assert_eq!(
            drag_frame(above, source, down, grab, Some(above)),
            Some(below)
        );
        // The native window can also complete the return between two polls.
        assert_eq!(
            drag_frame(above, source, up, grab, Some(below)),
            Some(above)
        );
    }

    #[test]
    fn stalled_drag_tracks_the_pointer_before_release_and_back_to_the_source() {
        let source = NSRect::new(NSPoint::ZERO, NSSize::new(1920., 1080.));
        let size = NSSize::new(1100., 720.);
        let grab = NSPoint::new(530., 700.);
        let mut current = NSRect::new(NSPoint::new(206., 148.), size);
        let mut last = None;
        for (x, y) in [(90., -760.), (60., -775.), (170., 100.), (180., 112.)] {
            let mouse = NSPoint::new(x + grab.x, y + grab.y);
            let expected = NSRect::new(NSPoint::new(x, y), size);
            assert_eq!(
                drag_frame(current, source, mouse, grab, last),
                Some(expected)
            );
            current = expected;
            last = Some(expected);
        }
    }
}
