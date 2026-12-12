import assert from "node:assert/strict";
import test from "node:test";

import { compactLogs, type ServiceSummary } from "../../src/compactor.ts";

test("basic deduplication and sorting", () => {
  const raw = `
ts=100 svc=billing req=r2 level=INFO latency=40
ts=101 svc=auth req=r1 level=ERROR latency=12
ts=102 svc=billing req=r1 level=INFO latency=15
ts=103 svc=billing req=r2 level=ERROR latency=999
malformed line here
`;
  const got = compactLogs(raw);
  const want: ServiceSummary[] = [
    { service: "auth", total: 1, errorCount: 1, latencies: [12] },
    { service: "billing", total: 2, errorCount: 0, latencies: [15, 40] },
  ];
  assert.deepEqual(got, want);
});
