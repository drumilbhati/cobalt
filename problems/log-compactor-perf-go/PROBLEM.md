# Streaming Log Compactor Performance Regression

## Context

`src/parser.go` and `src/compactor.go` ingest batches of structured service log lines (`ts=<unix_ms> svc=<name> req=<id> level=<lvl> latency=<ms>`), deduplicate events by `(svc, req)`, and compute per-service summary counts and p95-ready sorted latencies.

A recent refactor introduced severe latency and memory regressions on large batches (50,000+ lines).

## Task

1. Profile and eliminate the quadratic time complexity and excessive heap allocations in `CompactLogs` (`src/compactor.go`) and `ParseLogLine` (`src/parser.go`).
2. Preserve exact output semantics:
   - Deduplicate by `(Service, RequestID)`, keeping the **first** occurrence's latency and level.
   - Ignore malformed or empty lines without panicking.
   - Return service summaries sorted alphabetically by `Service`, with `Latencies` sorted in ascending order.
3. Meet the hidden benchmark budget of **< 80 ms** for 50,000 log lines while passing all edge-case tests.

## Public Tests

```bash
go test -v ./tests/public/...
```
