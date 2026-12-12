import time


class Clock:
    def now_ms(self) -> int:
        raise NotImplementedError


class SystemClock(Clock):
    def now_ms(self) -> int:
        return int(time.time() * 1000)


class FakeClock(Clock):
    def __init__(self, initial_ms: int = 0) -> None:
        self._current_ms = initial_ms

    def now_ms(self) -> int:
        return self._current_ms

    def advance_ms(self, delta_ms: int) -> None:
        self._current_ms += delta_ms
