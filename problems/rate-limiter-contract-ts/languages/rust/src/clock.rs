pub trait Clock {
    fn now_ms(&self) -> u64;
}

pub struct FakeClock {
    current_ms: u64,
}

impl FakeClock {
    pub fn new(initial_ms: u64) -> Self {
        Self {
            current_ms: initial_ms,
        }
    }

    pub fn advance_ms(&mut self, delta_ms: u64) {
        self.current_ms += delta_ms;
    }
}

impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.current_ms
    }
}
