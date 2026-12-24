//! AppKit `NSNotificationCenter` observer for cross-display DPI transitions
//! (`NSWindowDidChangeBackingPropertiesNotification` / `NSWindowDidChangeScreenNotification`).
//! Kept separate from `host_macos.rs` so both files stay well under 400 lines.

#![cfg(target_os = "macos")]

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSWindow, NSWindowDidChangeBackingPropertiesNotification, NSWindowDidChangeScreenNotification,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObject, NSObjectProtocol};

use crate::host_macos_slot::{MacPreviewSlotHandle, reapply_mac_slot_on_main};

pub(crate) struct ObserverIvars {
    slot: MacPreviewSlotHandle,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ObserverIvars]
    pub(crate) struct LumenWindowObserver;

    unsafe impl NSObjectProtocol for LumenWindowObserver {}

    impl LumenWindowObserver {
        #[unsafe(method(onWindowDisplayChanged:))]
        fn on_window_display_changed(&self, _notification: &NSNotification) {
            // Safety: AppKit invokes this on the main thread while `window` and
            // `slot` are still alive; `drop` removes the observer on the main
            // thread after calling `slot.invalidate()`.
            unsafe {
                let _ = reapply_mac_slot_on_main(&self.ivars().slot);
            }
        }
    }
);

/// Registers a window display/scale observer and returns its retained raw pointer
/// (to be removed and freed on the main thread via [`remove_and_release_observer`]).
pub(crate) fn register_window_observer(
    mtm: MainThreadMarker,
    window: &NSWindow,
    slot: MacPreviewSlotHandle,
) -> usize {
    let this = LumenWindowObserver::alloc(mtm).set_ivars(ObserverIvars { slot });
    let observer: Retained<LumenWindowObserver> = unsafe { msg_send![super(this), init] };
    let center = NSNotificationCenter::defaultCenter();
    let win_obj: &AnyObject = window.as_ref();
    unsafe {
        center.addObserver_selector_name_object(
            observer.as_ref(),
            sel!(onWindowDisplayChanged:),
            Some(NSWindowDidChangeBackingPropertiesNotification),
            Some(win_obj),
        );
        center.addObserver_selector_name_object(
            observer.as_ref(),
            sel!(onWindowDisplayChanged:),
            Some(NSWindowDidChangeScreenNotification),
            Some(win_obj),
        );
    }
    Retained::into_raw(observer) as usize
}

/// Unregisters and frees a pointer returned by [`register_window_observer`].
/// MUST be invoked on the AppKit main thread.
pub(crate) unsafe fn remove_and_release_observer(observer_ptr: usize) {
    if observer_ptr == 0 {
        return;
    }
    if let Some(observer) = unsafe {
        Retained::<LumenWindowObserver>::from_raw(observer_ptr as *mut LumenWindowObserver)
    } {
        let center = NSNotificationCenter::defaultCenter();
        unsafe {
            center.removeObserver(observer.as_ref());
        }
    }
}
