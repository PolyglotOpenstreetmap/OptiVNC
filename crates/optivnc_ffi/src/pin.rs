//! Adapter from Dart-supplied callbacks to the core's synchronous
//! [`PinStore`] trait.
//!
//! The core calls the store from synchronous code (a rustls certificate
//! callback) that runs on a tokio worker thread, while the real store (Android
//! Keystore through secure storage) lives on the Dart side and answers
//! asynchronously. Each call therefore:
//!
//! * runs the Dart future to completion on a short-lived helper thread with its
//!   own current-thread runtime, under a hard timeout, so a stuck Dart callback
//!   cannot hang the connection forever; and
//! * when called from a multi-thread tokio runtime, wraps the wait in
//!   `block_in_place`, so the runtime moves its other tasks off the blocked
//!   worker instead of starving.
//!
//! The Dart response is delivered through a Dart port and completes the future
//! without involving tokio, so waiting for it cannot deadlock the runtime. The
//! one rule for the Dart side: a pin callback must not synchronously wait for
//! Rust (no blocking FFI call back into this library).
//!
//! A failed or timed-out `get` fails closed: it reports a fingerprint that can
//! never match, so the connection is refused instead of silently re-pinning
//! whatever certificate the peer presents. The API layer maps that sentinel to
//! `VncFfiError::PinStoreUnavailable`, never to a "certificate changed" error.
//!
//! Writes (`set`/`clear`) are serialized per target and carry an increasing
//! generation number. Rust stops waiting after the timeout but cannot cancel
//! the Dart call, so Dart must ignore any write whose generation is lower than
//! the highest it already applied for that target.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flutter_rust_bridge::DartFnFuture;
use optivnc_core::vnc::PinStore;

pub type GetFn = Arc<dyn Fn(String) -> DartFnFuture<Option<String>> + Send + Sync>;
/// `(target, fingerprint, generation)`
pub type SetFn = Arc<dyn Fn(String, String, i64) -> DartFnFuture<bool> + Send + Sync>;
/// `(target, generation)`
pub type ClearFn = Arc<dyn Fn(String, i64) -> DartFnFuture<bool> + Send + Sync>;

/// Reported by `get` when the Dart store could not be reached.
pub const STORE_UNAVAILABLE: &str = "pin-store-unavailable";

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(10);

pub struct CallbackPinStore {
    get: GetFn,
    set: SetFn,
    clear: ClearFn,
    timeout: Duration,
    /// Source of write generations; strictly increasing, so Dart can discard a
    /// write that finishes after a newer one was issued.
    generation: AtomicI64,
    /// One lock per target: writes to the same target are issued and awaited
    /// one at a time.
    target_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl CallbackPinStore {
    pub fn new(get: GetFn, set: SetFn, clear: ClearFn) -> Self {
        Self {
            get,
            set,
            clear,
            timeout: CALLBACK_TIMEOUT,
            generation: AtomicI64::new(0),
            target_locks: Mutex::default(),
        }
    }

    /// Run a write for `target` while holding that target's lock. The
    /// generation is taken under the lock, so generations are issued in the
    /// order writes are serialized.
    fn write<T>(&self, target: &str, f: impl FnOnce(i64) -> T) -> T {
        let lock = {
            let mut m = self.target_locks.lock().unwrap_or_else(|e| e.into_inner());
            Arc::clone(m.entry(target.to_string()).or_default())
        };
        let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
        f(self.generation.fetch_add(1, Ordering::SeqCst) + 1)
    }

    #[cfg(test)]
    fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Drive `fut` to completion without blocking the tokio runtime's progress.
/// `None` means the timeout elapsed or the helper thread failed.
fn run_blocking<T: Send + 'static>(fut: DartFnFuture<T>, timeout: Duration) -> Option<T> {
    let wait = move || {
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .ok()?;
            rt.block_on(async move { tokio::time::timeout(timeout, fut).await })
                .ok()
        })
        .join()
        .ok()
        .flatten()
    };
    match tokio::runtime::Handle::try_current() {
        Ok(h) if h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(wait)
        }
        _ => wait(),
    }
}

impl PinStore for CallbackPinStore {
    fn get(&self, target: &str) -> Option<String> {
        match run_blocking((self.get)(target.to_string()), self.timeout) {
            Some(pin) => pin,
            None => Some(STORE_UNAVAILABLE.to_string()),
        }
    }

    fn set(&self, target: &str, fingerprint: &str) -> Result<(), String> {
        let result = self.write(target, |generation| {
            run_blocking(
                (self.set)(target.to_string(), fingerprint.to_string(), generation),
                self.timeout,
            )
        });
        match result {
            Some(true) => Ok(()),
            Some(false) => Err("pin store rejected the write".into()),
            None => Err("pin store did not answer".into()),
        }
    }

    fn clear(&self, target: &str) -> Result<(), String> {
        let result = self.write(target, |generation| {
            run_blocking((self.clear)(target.to_string(), generation), self.timeout)
        });
        match result {
            Some(true) => Ok(()),
            Some(false) => Err("pin store rejected the delete".into()),
            None => Err("pin store did not answer".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn map_store() -> (CallbackPinStore, Arc<Mutex<HashMap<String, String>>>) {
        let m: Arc<Mutex<HashMap<String, String>>> = Arc::default();
        let (g, s, c) = (m.clone(), m.clone(), m.clone());
        let store = CallbackPinStore::new(
            Arc::new(move |k| {
                let v = g.lock().unwrap().get(&k).cloned();
                Box::pin(async move {
                    // Yield like a real cross-isolate round trip would.
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    v
                })
            }),
            Arc::new(move |k, v, _g| {
                s.lock().unwrap().insert(k, v);
                Box::pin(async { true })
            }),
            Arc::new(move |k, _g| {
                c.lock().unwrap().remove(&k);
                Box::pin(async { true })
            }),
        );
        (store, m)
    }

    #[test]
    fn round_trip_outside_a_runtime() {
        let (store, _) = map_store();
        assert_eq!(store.get("h:1"), None);
        store.set("h:1", "ab").unwrap();
        assert_eq!(store.get("h:1").as_deref(), Some("ab"));
        store.clear("h:1").unwrap();
        assert_eq!(store.get("h:1"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn round_trip_on_a_single_worker_runtime_does_not_deadlock() {
        let (store, _) = map_store();
        store.set("h:1", "cd").unwrap();
        // A second task needs the only worker; block_in_place must free it.
        let ticker = tokio::spawn(async { tokio::time::sleep(Duration::from_millis(1)).await });
        assert_eq!(store.get("h:1").as_deref(), Some("cd"));
        ticker.await.unwrap();
    }

    #[tokio::test]
    async fn works_from_a_current_thread_runtime() {
        let (store, _) = map_store();
        store.set("h:2", "ef").unwrap();
        assert_eq!(store.get("h:2").as_deref(), Some("ef"));
    }

    #[test]
    fn stuck_callback_times_out_and_get_fails_closed() {
        let store = CallbackPinStore::new(
            Arc::new(|_| Box::pin(std::future::pending())),
            Arc::new(|_, _, _| Box::pin(std::future::pending())),
            Arc::new(|_, _| Box::pin(async { false })),
        )
        .with_timeout(Duration::from_millis(50));
        assert_eq!(store.get("h:1").as_deref(), Some(STORE_UNAVAILABLE));
        assert!(store.set("h:1", "ab").is_err());
        assert!(store.clear("h:1").is_err());
    }

    #[test]
    fn writes_carry_increasing_generations_in_issue_order() {
        let seen: Arc<Mutex<Vec<i64>>> = Arc::default();
        let (s1, s2) = (seen.clone(), seen.clone());
        let store = CallbackPinStore::new(
            Arc::new(|_| Box::pin(async { None })),
            Arc::new(move |_, _, g| {
                s1.lock().unwrap().push(g);
                Box::pin(async { true })
            }),
            Arc::new(move |_, g| {
                s2.lock().unwrap().push(g);
                Box::pin(async { true })
            }),
        );
        store.set("h:1", "a").unwrap();
        store.clear("h:1").unwrap();
        store.set("h:1", "b").unwrap();
        assert_eq!(*seen.lock().unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn installs_as_the_core_store() {
        let (store, map) = map_store();
        optivnc_core::vnc::set_pin_store(Arc::new(store));
        assert!(optivnc_core::vnc::vencrypt::pin_certificate(
            "example", 5900, "aa"
        ));
        assert_eq!(
            map.lock().unwrap().get("example:5900").map(String::as_str),
            Some("aa")
        );
        assert!(optivnc_core::vnc::vencrypt::forget_pin("example", 5900));
        assert!(map.lock().unwrap().is_empty());
        optivnc_core::vnc::set_pin_store(Arc::new(optivnc_core::vnc::MemoryPinStore::new()));
    }
}
