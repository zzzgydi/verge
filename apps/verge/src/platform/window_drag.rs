//! Keep a window dropped on another display in that display's active Space.
use objc2::{MainThreadOnly, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSEvent, NSEventType, NSPanel, NSScreen, NSWindow,
    NSWindowCollectionBehavior as Behavior, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSPointInRect, NSRect, NSSize};

pub(crate) struct WindowDrag {
    window: Retained<NSWindow>,
    source: NSRect,
    grab: NSPoint,
}

impl WindowDrag {
    pub(crate) fn begin() -> Option<Self> {
        let marker = MainThreadMarker::new()?;
        if NSScreen::screens(marker).len() < 2 || !NSScreen::screensHaveSeparateSpaces(marker) {
            return None;
        }
        let event = NSApplication::sharedApplication(marker).currentEvent()?;
        if event.r#type() != NSEventType::LeftMouseDragged {
            return None;
        }
        let window = event.window(marker)?;
        if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return None;
        }
        Some(Self {
            source: window.screen()?.frame(),
            grab: event.locationInWindow(),
            window,
        })
    }

    pub(crate) fn left_button_down() -> bool {
        NSEvent::pressedMouseButtons() & 1 != 0
    }

    /// Return true when the caller needs to activate the relocated window.
    pub(crate) fn finish(self, host: &mut Option<FullScreenHost>) -> bool {
        let mouse = NSEvent::mouseLocation();
        let marker = MainThreadMarker::new().expect("window drag requires the main thread");
        let window = self.window;
        if NSPointInRect(mouse, self.source)
            || !window.isVisible()
            || window.isMiniaturized()
            || window.styleMask().contains(NSWindowStyleMask::FullScreen)
        {
            return false;
        }
        let Some(target) = NSScreen::screens(marker)
            .iter()
            .find(|screen| NSPointInRect(mouse, screen.frame()))
        else {
            return false;
        };
        let Some(frame) = drop_frame(window.frame(), target.frame(), mouse, self.grab) else {
            return false;
        };
        // Detach from the old display before checking the destination Space.
        host.take();
        if frame != window.frame() {
            window.setFrameOrigin(
                window
                    .constrainFrameRect_toScreen(frame, Some(&target))
                    .origin,
            );
        }
        if window.isOnActiveSpace() || window.parentWindow().is_some() {
            return false;
        }
        *host = Some(FullScreenHost::attach(window, frame.mid(), marker));
        true
    }
}

// A nonactivating panel can join a different app's full-screen Space. The
// normal GPUI window follows it as a child and keeps its own input and focus.
pub(crate) struct FullScreenHost {
    panel: Retained<NSPanel>,
    window: Retained<NSWindow>,
    behavior: Behavior,
}

impl FullScreenHost {
    fn attach(window: Retained<NSWindow>, point: NSPoint, marker: MainThreadMarker) -> Self {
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

/// WindowServer can return a rejected drop to the original display. Reconstruct
/// the frame from the grab point only if its center actually crossed displays.
fn drop_frame(current: NSRect, target: NSRect, mouse: NSPoint, grab: NSPoint) -> Option<NSRect> {
    if NSPointInRect(current.mid(), target) {
        return Some(current);
    }
    let origin = NSPoint::new(mouse.x - grab.x, mouse.y - grab.y);
    let intended = NSRect::new(origin, current.size);
    NSPointInRect(intended.mid(), target).then_some(intended)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_display_drop_preserves_the_native_frame_or_recovers_a_rejected_move() {
        let target = NSRect::new(NSPoint::new(-1920., -98.), NSSize::new(1920., 1080.));
        let size = NSSize::new(1100., 720.);
        let original = NSRect::new(NSPoint::new(206., 148.), size);
        let grab = NSPoint::new(900., 700.);
        let mouse = NSPoint::new(-600., 640.);
        let recovered = NSRect::new(NSPoint::new(-1500., -60.), size);
        assert_eq!(drop_frame(original, target, mouse, grab), Some(recovered));

        let snapped = NSRect::new(NSPoint::new(-1450., 0.), size);
        assert_eq!(drop_frame(snapped, target, mouse, grab), Some(snapped));
        // Crossing the seam with only the leading edge must not pull the entire window over.
        assert_eq!(
            drop_frame(
                original,
                target,
                NSPoint::new(-10., 640.),
                NSPoint::new(20., 700.)
            ),
            None
        );
    }
}
