import assert from "node:assert/strict";
import test from "node:test";

import { compactLogs } from "../../src/compactor.ts";

test("compactLogs latency budget for 50k lines", () => {
  const lines: string[] = [];
  for (let i = 0; i < 50_000; i++) {
    const lvl = i % 10 === 0 ? "ERROR" : "INFO";
    lines.push(
      `ts=${1_700_000 + i} svc=svc-${i % 10} req=req-${i % 40_000} level=${lvl} latency=${(i * 17) % 500}`
    );
  }
  const payload = lines.join("\n");

  const start = performance.now();
  const out = compactLogs(payload);
  const elapsedMs = performance.now() - start;

  assert.equal(out.length, 10);
  const total = out.reduce((acc, s) => acc + s.total, 0);
  assert.equal(total, 40_000);
  assert.ok(
    elapsedMs <= 150,
    `compactLogs took ${elapsedMs.toFixed(1)}ms on 50k lines (budget: 150ms)`
  );
});
