import { parseLogLine } from "./parser.ts";

export interface ServiceSummary {
  service: string;
  total: number;
  errorCount: number;
  latencies: number[];
}

/**
 * BUG (Performance Regression): Uses an O(N^2) linear scan over `seenKeys`
 * and repeatedly searches `summaries`.
 */
export function compactLogs(raw: string): ServiceSummary[] {
  const lines = raw.split("\n");
  const seenKeys: string[] = [];
  const summaries: ServiceSummary[] = [];

  for (const line of lines) {
    const entry = parseLogLine(line);
    if (!entry) {
      continue;
    }

    const dedupKey = `${entry.service}:::${entry.requestId}`;
    if (seenKeys.includes(dedupKey)) {
      continue;
    }
    seenKeys.push(dedupKey);

    let summary = summaries.find((s) => s.service === entry.service);
    if (!summary) {
      summary = { service: entry.service, total: 0, errorCount: 0, latencies: [] };
      summaries.push(summary);
    }

    summary.total += 1;
    if (entry.level === "ERROR") {
      summary.errorCount += 1;
    }
    summary.latencies.push(entry.latencyMs);
  }

  summaries.sort((a, b) => a.service.localeCompare(b.service));
  for (const s of summaries) {
    s.latencies.sort((a, b) => a - b);
  }
  return summaries;
}
