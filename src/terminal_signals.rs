use std::io;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

use ratatui::crossterm::event;

pub struct TerminalSignals {
    terminated: Arc<AtomicBool>,
    handler: signal_hook::SigId,
}

impl TerminalSignals {
    pub fn new() -> io::Result<Self> {
        let terminated = Arc::new(AtomicBool::new(false));
        let handler = signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&terminated))?;
        Ok(Self { terminated, handler })
    }

    pub fn terminated(&self) -> bool {
        self.terminated.load(Ordering::Relaxed)
    }

    pub fn poll(&self, timeout: Option<Duration>) -> io::Result<bool> {
        let deadline = timeout.and_then(|duration| Instant::now().checked_add(duration));
        loop {
            if self.terminated() { return Ok(false); }
            let wait = deadline.map_or(Duration::from_millis(100), |end| end.saturating_duration_since(Instant::now()).min(Duration::from_millis(100)));
            if event::poll(wait)? { return Ok(true); }
            if deadline.is_some_and(|end| Instant::now() >= end) { return Ok(false); }
        }
    }

    pub fn exit_if_terminated(&self) {
        if self.terminated() { std::process::exit(128 + signal_hook::consts::SIGTERM); }
    }
}

impl Drop for TerminalSignals {
    fn drop(&mut self) { signal_hook::low_level::unregister(self.handler); }
}
