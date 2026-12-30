//! Generic multi-session manager (pure logic, no UI dependency).
//!
//! A *session* is one open host/connection of an app built on this crate.
//! The manager owns any number of them, gives each a unique [`SessionId`],
//! and records whether it is shown **docked** (a tab in the main window) or
//! **detached** (its own window). What a session *is* — SFTP browser state,
//! a VNC connection, … — is the caller's payload type `T`; policy (port
//! rules, credentials, device types) stays in the caller.
//!
//! Lifecycle: the manager owns the payloads. [`SessionManager::remove`] hands
//! the payload back (or, via [`SessionManager::close`], drops it). Payloads
//! that hold tunnels / workers stop them in their own `Drop` (e.g.
//! [`crate::ssh::PortForward`] aborts its tasks when dropped), so closing a
//! session or dropping the manager releases every host's resources.
//!
//! The egui side (opening a window per detached session) lives separately in
//! `crate::gui::session_windows`.

use std::fmt;

/// Process-unique (per manager) session identifier. Never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(pub u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Where a session is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// A tab in the main window.
    Docked,
    /// Its own window.
    Detached,
}

/// One managed session.
pub struct Session<T> {
    pub id: SessionId,
    /// Identity of the target (typically `host:port`); [`SessionManager::open_or_focus`]
    /// uses it to avoid opening the same host twice.
    pub key: String,
    /// Human-readable title (tab label, and window title unless
    /// `window_title` is set).
    pub title: String,
    /// Title of the session's own window when detached; empty for `title`.
    pub window_title: String,
    pub placement: Placement,
    /// Set by [`SessionManager::focus`] on a detached session so the UI layer
    /// can bring its window to the front; consumed by `take_raise_request`.
    raise_requested: bool,
    pub state: T,
}

/// Owns N sessions of payload type `T`.
pub struct SessionManager<T> {
    sessions: Vec<Session<T>>,
    next_id: u64,
    focused: Option<SessionId>,
    /// The docked session whose tab is currently shown in the main window.
    active_docked: Option<SessionId>,
}

impl<T> Default for SessionManager<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SessionManager<T> {
    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            next_id: 1,
            focused: None,
            active_docked: None,
        }
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// Add a new docked session and focus it. Always creates (ids are unique;
    /// keys need not be).
    pub fn open(&mut self, key: impl Into<String>, title: impl Into<String>, state: T) -> SessionId {
        let id = SessionId(self.next_id);
        self.next_id += 1;
        self.sessions.push(Session {
            id,
            key: key.into(),
            title: title.into(),
            window_title: String::new(),
            placement: Placement::Docked,
            raise_requested: false,
            state,
        });
        self.focused = Some(id);
        self.active_docked = Some(id);
        id
    }

    /// Focus the existing session for `key` if there is one, otherwise create
    /// it from `make`. Returns the id and whether it was newly created.
    pub fn open_or_focus(
        &mut self,
        key: &str,
        title: impl Into<String>,
        make: impl FnOnce() -> T,
    ) -> (SessionId, bool) {
        if let Some(id) = self.find_by_key(key) {
            self.focus(id);
            return (id, false);
        }
        (self.open(key, title, make()), true)
    }

    pub fn find_by_key(&self, key: &str) -> Option<SessionId> {
        self.sessions.iter().find(|s| s.key == key).map(|s| s.id)
    }

    pub fn get(&self, id: SessionId) -> Option<&Session<T>> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: SessionId) -> Option<&mut Session<T>> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    pub fn contains(&self, id: SessionId) -> bool {
        self.get(id).is_some()
    }

    /// All sessions in opening order.
    pub fn iter(&self) -> impl Iterator<Item = &Session<T>> {
        self.sessions.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Session<T>> {
        self.sessions.iter_mut()
    }

    pub fn ids(&self) -> Vec<SessionId> {
        self.sessions.iter().map(|s| s.id).collect()
    }

    pub fn docked_ids(&self) -> Vec<SessionId> {
        self.ids_with(Placement::Docked)
    }

    pub fn detached_ids(&self) -> Vec<SessionId> {
        self.ids_with(Placement::Detached)
    }

    fn ids_with(&self, p: Placement) -> Vec<SessionId> {
        self.sessions
            .iter()
            .filter(|s| s.placement == p)
            .map(|s| s.id)
            .collect()
    }

    /// The most recently focused session (docked or detached).
    pub fn focused(&self) -> Option<SessionId> {
        self.focused
    }

    /// The docked session shown in the main window, if any is docked.
    pub fn active_docked(&self) -> Option<SessionId> {
        self.active_docked
    }

    /// Focus `id`. A docked session also becomes the active tab; a detached
    /// one gets a one-shot raise request for its window. False if unknown.
    pub fn focus(&mut self, id: SessionId) -> bool {
        let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) else {
            return false;
        };
        match s.placement {
            Placement::Docked => self.active_docked = Some(id),
            Placement::Detached => s.raise_requested = true,
        }
        self.focused = Some(id);
        true
    }

    /// The user is working in `id`'s window: it is the focused session. Unlike
    /// [`Self::focus`] this moves no tab and raises no window.
    pub fn note_focused(&mut self, id: SessionId) {
        if self.contains(id) {
            self.focused = Some(id);
        }
    }

    /// One-shot: whether the window for `id` should be raised.
    pub fn take_raise_request(&mut self, id: SessionId) -> bool {
        self.get_mut(id)
            .map(|s| std::mem::take(&mut s.raise_requested))
            .unwrap_or(false)
    }

    /// Move a session into its own window. Returns false if unknown or
    /// already detached. If it was the active tab, another docked session
    /// (if any) takes over.
    pub fn detach(&mut self, id: SessionId) -> bool {
        match self.get_mut(id) {
            Some(s) if s.placement == Placement::Docked => s.placement = Placement::Detached,
            _ => return false,
        }
        if self.active_docked == Some(id) {
            self.active_docked = self.docked_ids().first().copied();
        }
        true
    }

    /// Put a detached session back as a tab and make it the active tab.
    pub fn dock(&mut self, id: SessionId) -> bool {
        match self.get_mut(id) {
            Some(s) if s.placement == Placement::Detached => s.placement = Placement::Docked,
            _ => return false,
        }
        self.active_docked = Some(id);
        self.focused = Some(id);
        true
    }

    /// Remove a session and hand its payload back. Focus moves to a
    /// neighbouring session when the removed one had it.
    pub fn remove(&mut self, id: SessionId) -> Option<Session<T>> {
        let idx = self.sessions.iter().position(|s| s.id == id)?;
        let removed = self.sessions.remove(idx);
        if self.active_docked == Some(id) {
            let docked = self.docked_ids();
            // Prefer the tab that now sits at the same position, else the last.
            self.active_docked = docked
                .iter()
                .copied()
                .find(|d| self.index_of(*d).is_some_and(|i| i >= idx))
                .or_else(|| docked.last().copied());
        }
        if self.focused == Some(id) {
            self.focused = self.active_docked.or_else(|| self.sessions.last().map(|s| s.id));
        }
        Some(removed)
    }

    /// Remove and drop a session (releasing whatever its payload holds).
    pub fn close(&mut self, id: SessionId) -> bool {
        self.remove(id).is_some()
    }

    fn index_of(&self, id: SessionId) -> Option<usize> {
        self.sessions.iter().position(|s| s.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn ids_are_unique_and_never_reused() {
        let mut m = SessionManager::new();
        let a = m.open("a:22", "a", 1);
        let b = m.open("b:22", "b", 2);
        assert_ne!(a, b);
        m.close(a);
        let c = m.open("c:22", "c", 3);
        assert_ne!(c, a);
        assert_ne!(c, b);
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn open_or_focus_reuses_by_key() {
        let mut m = SessionManager::new();
        let (a, new_a) = m.open_or_focus("h:22", "h", || 1);
        let (_b, _) = m.open_or_focus("g:22", "g", || 2);
        assert!(new_a);
        let (again, created) = m.open_or_focus("h:22", "h", || panic!("must not rebuild"));
        assert_eq!(again, a);
        assert!(!created);
        assert_eq!(m.focused(), Some(a));
        assert_eq!(m.active_docked(), Some(a));
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn detach_and_dock_round_trip() {
        let mut m = SessionManager::new();
        let a = m.open("a", "a", ());
        let b = m.open("b", "b", ());
        assert_eq!(m.active_docked(), Some(b));
        assert!(m.detach(b));
        assert!(!m.detach(b), "already detached");
        assert_eq!(m.active_docked(), Some(a));
        assert_eq!(m.detached_ids(), vec![b]);
        assert_eq!(m.docked_ids(), vec![a]);
        assert!(m.dock(b));
        assert!(!m.dock(b), "already docked");
        assert_eq!(m.active_docked(), Some(b));
        assert!(m.detached_ids().is_empty());
    }

    #[test]
    fn detaching_the_last_docked_leaves_no_active_tab() {
        let mut m = SessionManager::new();
        let a = m.open("a", "a", ());
        m.detach(a);
        assert_eq!(m.active_docked(), None);
        assert_eq!(m.focused(), Some(a));
    }

    #[test]
    fn focusing_detached_requests_raise_once() {
        let mut m = SessionManager::new();
        let a = m.open("a", "a", ());
        let b = m.open("b", "b", ());
        m.detach(a);
        assert!(m.focus(a));
        assert_eq!(m.focused(), Some(a));
        assert_eq!(m.active_docked(), Some(b), "docked tab unchanged");
        assert!(m.take_raise_request(a));
        assert!(!m.take_raise_request(a));
        assert!(!m.focus(SessionId(999)));
    }

    #[test]
    fn removing_active_moves_focus_to_neighbour() {
        let mut m = SessionManager::new();
        let a = m.open("a", "a", ());
        let b = m.open("b", "b", ());
        let c = m.open("c", "c", ());
        m.focus(b);
        m.remove(b);
        assert_eq!(m.active_docked(), Some(c));
        assert_eq!(m.focused(), Some(c));
        m.remove(c);
        assert_eq!(m.active_docked(), Some(a));
        m.remove(a);
        assert_eq!(m.active_docked(), None);
        assert_eq!(m.focused(), None);
        assert!(m.remove(a).is_none());
    }

    #[test]
    fn removing_detached_keeps_active_tab() {
        let mut m = SessionManager::new();
        let a = m.open("a", "a", ());
        let b = m.open("b", "b", ());
        m.detach(a);
        m.remove(a);
        assert_eq!(m.active_docked(), Some(b));
    }

    struct Guard(Arc<AtomicUsize>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn close_and_drop_release_every_payload() {
        let n = Arc::new(AtomicUsize::new(0));
        let mut m = SessionManager::new();
        let a = m.open("a", "a", Guard(n.clone()));
        m.open("b", "b", Guard(n.clone()));
        m.open("c", "c", Guard(n.clone()));
        m.close(a);
        assert_eq!(n.load(Ordering::SeqCst), 1);
        drop(m);
        assert_eq!(n.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn state_is_per_session() {
        let mut m = SessionManager::new();
        let a = m.open("a", "a", vec![1]);
        let b = m.open("b", "b", vec![2]);
        m.get_mut(a).unwrap().state.push(10);
        assert_eq!(m.get(a).unwrap().state, vec![1, 10]);
        assert_eq!(m.get(b).unwrap().state, vec![2]);
    }
}
