export interface LogEntry {
  timestamp: number;
  service: string;
  requestId: string;
  level: string;
  latencyMs: number;
}

export function parseLogLine(line: string): LogEntry | null {
  const trimmed = line.trim();
  if (!trimmed) {
    return null;
  }

  const kv = new Map<string, string>();
  for (const field of trimmed.split(/\s+/)) {
    const eq = field.indexOf("=");
    if (eq <= 0) {
      continue;
    }
    kv.set(field.slice(0, eq).toLowerCase(), field.slice(eq + 1));
  }

  const service = kv.get("svc") ?? "";
  const requestId = kv.get("req") ?? "";
  const level = kv.get("level") ?? "";
  if (!service || !requestId || !level) {
    return null;
  }

  const timestamp = Number.parseInt(kv.get("ts") ?? "", 10);
  const latencyMs = Number.parseInt(kv.get("latency") ?? "", 10);
  if (Number.isNaN(timestamp) || Number.isNaN(latencyMs) || latencyMs < 0) {
    return null;
  }

  return { timestamp, service, requestId, level, latencyMs };
}
