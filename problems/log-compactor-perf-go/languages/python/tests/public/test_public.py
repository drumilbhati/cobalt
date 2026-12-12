import unittest

from src.compactor import ServiceSummary, compact_logs


class PublicCompactorTests(unittest.TestCase):
    def test_basic_deduplication_and_sorting(self) -> None:
        raw = """
ts=100 svc=billing req=r2 level=INFO latency=40
ts=101 svc=auth req=r1 level=ERROR latency=12
ts=102 svc=billing req=r1 level=INFO latency=15
ts=103 svc=billing req=r2 level=ERROR latency=999
malformed line here
"""
        got = compact_logs(raw)
        want = [
            ServiceSummary(service="auth", total=1, error_count=1, latencies=[12]),
            ServiceSummary(service="billing", total=2, error_count=0, latencies=[15, 40]),
        ]
        self.assertEqual(got, want)
