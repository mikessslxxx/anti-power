//! Leave the native full-screen Space before hiding the main window

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_app_kit::NSWindowDidExitFullScreenNotification;
use objc2_foundation::{NSNotification, NSNotificationCenter};
use std::ptr::NonNull;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WebviewWindow};

// A failed transition must not hide the window on a much later manual exit
#[derive(Default)]
pub struct PendingHide(Mutex<Option<Instant>>);

impl PendingHide {
    fn active(start: Instant) -> bool {
        start.elapsed() < Duration::from_secs(10)
    }

    pub fn is_pending(&self) -> bool {
        self.0.lock().unwrap().is_some_and(Self::active)
    }

    fn begin(&self) {
        *self.0.lock().unwrap() = Some(Instant::now());
    }

    fn take(&self) -> bool {
        self.0.lock().unwrap().take().is_some_and(Self::active)
    }
}

pub fn cancel_hide(app: &AppHandle) {
    if let Some(pending) = app.try_state::<PendingHide>() {
        pending.take();
    }
}

pub struct Observer(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Drop for Observer {
    fn drop(&mut self) {
        // The token belongs to the default notification center
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(self.0.as_ref()) };
    }
}

fn observe(window: &WebviewWindow) -> tauri::Result<Observer> {
    let native = window.ns_window()?;
    let window = window.clone();
    let exited = RcBlock::new(move |_: NonNull<NSNotification>| {
        if !window.state::<PendingHide>().is_pending() {
            return;
        }
        // Let AppKit and Tao finish restoring the window before ordering it out
        let window = window.clone();
        DispatchQueue::main().exec_async(move || {
            if window.state::<PendingHide>().take() {
                if let Err(error) = window.hide() {
                    eprintln!("Could not hide the main window after exiting full screen: {error}");
                }
            }
        });
    });
    // The main event loop owns the NSWindow and observer, and the block captures a thread-safe handle
    let token = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidExitFullScreenNotification),
            Some(&*native.cast::<AnyObject>()),
            None,
            &exited,
        )
    };
    Ok(Observer(token))
}

pub fn close(window: &WebviewWindow, observer: &mut Option<Observer>) -> tauri::Result<()> {
    let pending = window.state::<PendingHide>();
    // Tao clears its full-screen flag before the native animation finishes
    if pending.is_pending() {
        return Ok(());
    }
    if !window.is_fullscreen()? {
        return window.hide();
    }
    if observer.is_none() {
        *observer = Some(observe(window)?);
    }
    pending.begin();
    window.set_fullscreen(false).inspect_err(|_| {
        pending.take();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pending_close_can_hide_the_window_once() {
        let pending = PendingHide::default();
        assert!(!pending.take());
        pending.begin();
        assert!(pending.is_pending());
        assert!(pending.take());
        assert!(!pending.take());
        *pending.0.lock().unwrap() = Some(Instant::now() - Duration::from_secs(11));
        assert!(!pending.is_pending());
        assert!(!pending.take());
    }
}
