//! Damaged input for tests: what a broken or hostile sender could make of a
//! valid message. The same on every run, so that a failure can be repeated.

/// `valid` cut off at every length (at 200 places if it is long), then
/// `count` copies with one to four random changes each.
pub fn damaged(valid: &[u8], count: usize) -> impl Iterator<Item = Vec<u8>> + '_ {
    let step = valid.len().div_ceil(200).max(1);
    let cut = (0..valid.len())
        .step_by(step)
        .map(|len| valid[..len].to_vec());
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    cut.chain((0..count).map(move |_| {
        let mut bytes = valid.to_vec();
        for _ in 0..=random.below(4) {
            random.change(&mut bytes);
        }
        bytes
    }))
}

/// Run `sweep` on a thread of its own and fail when it takes longer than
/// `seconds`: an endless loop on some input would otherwise hang the tests.
/// The sweep names each input to `now` before it tries it.
pub fn within(seconds: u64, sweep: impl FnOnce(&dyn Fn(String)) + Send + 'static) {
    let (done, wait) = std::sync::mpsc::channel();
    let current = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let noted = current.clone();
    let running = std::thread::spawn(move || {
        sweep(&|input| *noted.lock().unwrap() = input);
        done.send(()).ok();
    });
    let ended = wait.recv_timeout(std::time::Duration::from_secs(seconds));
    let input = current.lock().unwrap().clone();
    match ended {
        Ok(()) => {}
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("still busy with: {input}"),
        Err(_) => {
            eprintln!("Failed on: {input}");
            std::panic::resume_unwind(running.join().unwrap_err());
        }
    }
}

/// Xorshift: small, and the same everywhere.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % limit.max(1)
    }

    fn change(&mut self, bytes: &mut Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let at = self.below(bytes.len());
        let run = at..(at + 1 + self.below(8)).min(bytes.len());
        match self.below(7) {
            0 => bytes[at] = 0,
            1 => bytes[at] = 0xFF,
            2 => bytes[at] = self.below(256) as u8,
            3 => bytes[at] ^= 1 << self.below(8),
            4 => bytes[run].fill(0xFF),
            5 => drop(bytes.drain(run)),
            _ => {
                let again = bytes[run].to_vec();
                bytes.splice(at..at, again);
            }
        }
    }
}
