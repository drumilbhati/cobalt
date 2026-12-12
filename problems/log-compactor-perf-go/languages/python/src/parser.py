from dataclasses import dataclass
from typing import Dict, Optional


@dataclass(frozen=True)
class LogEntry:
    timestamp: int
    service: str
    request_id: str
    level: str
    latency_ms: int


def parse_log_line(line: str) -> Optional[LogEntry]:
    trimmed = line.strip()
    if not trimmed:
        return None

    kv: Dict[str, str] = {}
    for field_token in trimmed.split():
        if "=" not in field_token:
            continue
        k, v = field_token.split("=", 1)
        kv[k.lower()] = v

    svc = kv.get("svc", "")
    req = kv.get("req", "")
    lvl = kv.get("level", "")
    if not svc or not req or not lvl:
        return None

    try:
        ts = int(kv.get("ts", ""))
        lat = int(kv.get("latency", ""))
    except ValueError:
        return None

    if lat < 0:
        return None

    return LogEntry(timestamp=ts, service=svc, request_id=req, level=lvl, latency_ms=lat)
