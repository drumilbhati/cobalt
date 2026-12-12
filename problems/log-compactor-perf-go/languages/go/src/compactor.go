package compactor

import (
	"fmt"
	"sort"
	"strings"
)

type ServiceSummary struct {
	Service    string
	Total      int
	ErrorCount int
	Latencies  []int
}

// CompactLogs parses raw newline-delimited log lines, deduplicates by
// (Service, RequestID) keeping the first occurrence, and returns summaries
// sorted alphabetically by Service with sorted Latencies.
//
// BUG (Performance Regression): Uses an O(N^2) linear scan over seenKeys
// and repeatedly allocates strings and slices without capacity hints.
func CompactLogs(raw string) []ServiceSummary {
	lines := strings.Split(raw, "\n")
	var seenKeys []string
	var summaries []ServiceSummary

	for _, line := range lines {
		entry, ok := ParseLogLine(line)
		if !ok {
			continue
		}

		dedupKey := fmt.Sprintf("%s:::%s", entry.Service, entry.RequestID)
		alreadySeen := false
		for _, k := range seenKeys {
			if k == dedupKey {
				alreadySeen = true
				break
			}
		}
		if alreadySeen {
			continue
		}
		seenKeys = append(seenKeys, dedupKey)

		idx := -1
		for i := range summaries {
			if summaries[i].Service == entry.Service {
				idx = i
				break
			}
		}
		if idx == -1 {
			summaries = append(summaries, ServiceSummary{Service: entry.Service})
			idx = len(summaries) - 1
		}

		summaries[idx].Total++
		if entry.Level == "ERROR" {
			summaries[idx].ErrorCount++
		}
		summaries[idx].Latencies = append(summaries[idx].Latencies, entry.LatencyMs)
	}

	sort.Slice(summaries, func(i, j int) bool {
		return summaries[i].Service < summaries[j].Service
	})
	for i := range summaries {
		sort.Ints(summaries[i].Latencies)
	}
	return summaries
}
