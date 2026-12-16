use std::sync::atomic::{AtomicU64, Ordering};

/// Cancels stale delayed dismissals when a tray click races a focus-loss event.
///
/// Windows moves focus away from the popup just before it reports some tray
/// clicks. Keeping a generation makes the click authoritative: the pending
/// focus-loss dismissal becomes stale instead of hiding a freshly opened popup.
#[derive(Default)]
pub struct PopupDismissGuard {
    generation: AtomicU64,
    dialogs: AtomicU64,
}

pub struct NativeDialog<'a>(&'a PopupDismissGuard);

impl Drop for NativeDialog<'_> {
    fn drop(&mut self) {
        self.0.cancel_pending();
        self.0.dialogs.fetch_sub(1, Ordering::SeqCst);
    }
}

impl PopupDismissGuard {
    pub fn cancel_pending(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn token(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn is_current(&self, token: u64) -> bool {
        self.dialogs.load(Ordering::SeqCst) == 0 && self.token() == token
    }

    pub fn native_dialog(&self) -> NativeDialog<'_> {
        self.dialogs.fetch_add(1, Ordering::SeqCst);
        NativeDialog(self)
    }
}

#[cfg(test)]
mod tests {
    use super::PopupDismissGuard;

    #[test]
    fn native_picker_does_not_dismiss_the_popup_when_it_takes_focus() {
        let guard = PopupDismissGuard::default();
        let dialog = guard.native_dialog();
        let pending = guard.token();
        assert!(!guard.is_current(pending));
        drop(dialog);
        assert!(!guard.is_current(pending));
        assert!(guard.is_current(guard.token()));
    }

    #[test]
    fn tray_interaction_invalidates_a_pending_dismissal() {
        let guard = PopupDismissGuard::default();
        let pending = guard.token();

        guard.cancel_pending();

        assert!(!guard.is_current(pending));
    }

    #[test]
    fn unchanged_dismissal_token_remains_current() {
        let guard = PopupDismissGuard::default();
        let pending = guard.token();

        assert!(guard.is_current(pending));
    }
}
