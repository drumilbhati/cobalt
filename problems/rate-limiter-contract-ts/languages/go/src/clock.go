package limiter

type Clock interface {
	NowMs() int64
}

type FakeClock struct {
	currentMs int64
}

func NewFakeClock(initialMs int64) *FakeClock {
	return &FakeClock{currentMs: initialMs}
}

func (c *FakeClock) NowMs() int64 {
	return c.currentMs
}

func (c *FakeClock) AdvanceMs(deltaMs int64) {
	c.currentMs += deltaMs
}
