# Code Defense Hints

- Ask why replacing the `seenKeys` slice scan with a hash map eliminates the O(N^2) bottleneck.
- Ask how zero-allocation line scanning (`strings.IndexByte`) and avoiding `fmt.Sprintf` / intermediate maps cut GC pressure.
- Ask why keeping the first occurrence on duplicate `(Service, RequestID)` matters for idempotent metrics aggregation.
