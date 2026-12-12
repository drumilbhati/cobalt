from dataclasses import dataclass, field
from typing import List

from src.parser import parse_log_line


@dataclass
class ServiceSummary:
    service: str
    total: int = 0
    error_count: int = 0
    latencies: List[int] = field(default_factory=list)


def compact_logs(raw: str) -> List[ServiceSummary]:
    """
    BUG (Performance Regression): Uses an O(N^2) linear scan over `seen_keys`
    and `summaries`.
    """
    seen_keys: List[str] = []
    summaries: List[ServiceSummary] = []

    for line in raw.splitlines():
        entry = parse_log_line(line)
        if entry is None:
            continue

        dedup_key = f"{entry.service}:::{entry.request_id}"
        if dedup_key in seen_keys:
            continue
        seen_keys.append(dedup_key)

        target = None
        for summary in summaries:
            if summary.service == entry.service:
                target = summary
                break
        if target is None:
            target = ServiceSummary(service=entry.service)
            summaries.append(target)

        target.total += 1
        if entry.level == "ERROR":
            target.error_count += 1
        target.latencies.append(entry.latency_ms)

    summaries.sort(key=lambda s: s.service)
    for summary in summaries:
        summary.latencies.sort()
    return summaries
