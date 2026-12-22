use block2::RcBlock;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol};
use primerouter_partner_client::bootstrap::LocalLoginMonitorHandle;
use std::{cell::RefCell, ptr::NonNull};

thread_local! {
    static OBSERVER: RefCell<Option<WakeObserver>> = const { RefCell::new(None) };
}

struct WakeObserver {
    center: Retained<NSNotificationCenter>,
    observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Drop for WakeObserver {
    fn drop(&mut self) {
        // The observer token is registered and removed on the desktop main thread.
        unsafe {
            self.center
                .removeObserver(AsRef::<objc2::runtime::AnyObject>::as_ref(&*self.observer));
        }
    }
}

pub(crate) fn install(handle: LocalLoginMonitorHandle) {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let callback = RcBlock::new(move |_: NonNull<NSNotification>| handle.request_wake_check());
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidWakeNotification),
            None,
            None,
            &callback,
        )
    };
    OBSERVER.with(|slot| *slot.borrow_mut() = Some(WakeObserver { center, observer }));
}

pub(crate) fn uninstall() {
    OBSERVER.with(|slot| slot.borrow_mut().take());
}
