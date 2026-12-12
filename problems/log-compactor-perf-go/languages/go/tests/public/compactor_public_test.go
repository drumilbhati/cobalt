package compactor_test

import (
	"reflect"
	"testing"

	compactor "cobalt.local/logcompactor/src"
)

func TestCompactLogsBasicDeduplicationAndSorting(t *testing.T) {
	raw := `
ts=100 svc=billing req=r2 level=INFO latency=40
ts=101 svc=auth req=r1 level=ERROR latency=12
ts=102 svc=billing req=r1 level=INFO latency=15
ts=103 svc=billing req=r2 level=ERROR latency=999
malformed line here
`

	got := compactor.CompactLogs(raw)
	want := []compactor.ServiceSummary{
		{
			Service:    "auth",
			Total:      1,
			ErrorCount: 1,
			Latencies:  []int{12},
		},
		{
			Service:    "billing",
			Total:      2,
			ErrorCount: 0,
			Latencies:  []int{15, 40},
		},
	}

	if !reflect.DeepEqual(got, want) {
		t.Fatalf("mismatch:\ngot:  %+v\nwant: %+v", got, want)
	}
}
