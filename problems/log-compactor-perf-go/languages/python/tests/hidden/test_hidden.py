import time
import unittest

from src.compactor import compact_logs


class HiddenCompactorTests(unittest.TestCase):
    def test_compact_logs_latency_budget_50k(self) -> None:
        lines = []
        for i in range(50_000):
            lvl = "ERROR" if i % 10 == 0 else "INFO"
            lines.append(
                f"ts={1_700_000 + i} svc=svc-{i % 10} req=req-{i % 40_000} level={lvl} latency={(i * 17) % 500}"
            )
        payload = "\n".join(lines)

        start = time.perf_counter()
        out = compact_logs(payload)
        elapsed_ms = (time.perf_counter() - start) * 1000.0

        self.assertEqual(len(out), 10)
        self.assertEqual(sum(s.total for s in out), 40_000)
        self.assertLessEqual(
            elapsed_ms,
            250.0,
            f"compact_logs took {elapsed_ms:.1f}ms on 50k lines (budget: 250ms)",
        )
