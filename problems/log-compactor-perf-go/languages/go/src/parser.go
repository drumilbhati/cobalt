package compactor

import (
	"fmt"
	"strconv"
	"strings"
)

type LogEntry struct {
	Timestamp int64
	Service   string
	RequestID string
	Level     string
	LatencyMs int
}

// ParseLogLine parses a space-delimited key=value log record.
// NOTE: Allocates heavily via strings.Fields, maps, and fmt.Sprintf.
func ParseLogLine(line string) (LogEntry, bool) {
	trimmed := strings.TrimSpace(line)
	if trimmed == "" {
		return LogEntry{}, false
	}

	fields := strings.Fields(trimmed)
	kv := make(map[string]string, len(fields))
	for _, f := range fields {
		parts := strings.SplitN(f, "=", 2)
		if len(parts) != 2 {
			continue
		}
		kv[fmt.Sprintf("%s", strings.ToLower(parts[0]))] = parts[1]
	}

	svc := kv["svc"]
	req := kv["req"]
	lvl := kv["level"]
	if svc == "" || req == "" || lvl == "" {
		return LogEntry{}, false
	}

	ts, err := strconv.ParseInt(kv["ts"], 10, 64)
	if err != nil {
		return LogEntry{}, false
	}
	lat, err := strconv.Atoi(kv["latency"])
	if err != nil || lat < 0 {
		return LogEntry{}, false
	}

	return LogEntry{
		Timestamp: ts,
		Service:   svc,
		RequestID: req,
		Level:     lvl,
		LatencyMs: lat,
	}, true
}
