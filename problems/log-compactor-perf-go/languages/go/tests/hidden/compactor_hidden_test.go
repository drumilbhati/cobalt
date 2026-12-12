package compactor_test

import (
	"fmt"
	"strings"
	"testing"
	"time"

	compactor "cobalt.local/logcompactor/src"
)

func TestCompactLogsLatencyBudget50k(t *testing.T) {
	var sb strings.Builder
	sb.Grow(50000 * 52)
	for i := 0; i < 50000; i++ {
		svc := fmt.Sprintf("svc-%d", i%10)
		req := fmt.Sprintf("req-%d", i%40000)
		lvl := "INFO"
		if i%10 == 0 {
			lvl = "ERROR"
		}
		fmt.Fprintf(&sb, "ts=%d svc=%s req=%s level=%s latency=%d\n", 1700000+i, svc, req, lvl, (i*17)%500)
	}
	payload := sb.String()

	start := time.Now()
	out := compactor.CompactLogs(payload)
	elapsed := time.Since(start)

	if len(out) != 10 {
		t.Fatalf("expected 10 services, got %d", len(out))
	}

	total := 0
	for _, s := range out {
		total += s.Total
	}
	if total != 40000 {
		t.Fatalf("expected 40000 unique events, got %d", total)
	}

	if elapsed > 80*time.Millisecond {
		t.Fatalf("CompactLogs took %v on 50k lines (budget: 80ms)", elapsed)
	}
}
