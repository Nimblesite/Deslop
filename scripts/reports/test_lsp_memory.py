"""[LIVE-DELTA-HISTORY] [LIVE-SCHEDULER-HEAP-RETURN] Real macOS LSP regression."""
import os
from pathlib import Path
import tempfile
import unittest

from edit_cost import files_analysed
from idle_churn import ROOT, request
from lsp_heap_return import DEADLINE, MAX_RETAINED_FRACTION, PROBE, archive, change, running, snapshot
from lsp_report_history import REPORT_BUDGET, editor_samples


class EditorMemory(unittest.TestCase):
    def test_editor_history_and_withdrawal_release_memory(self):
        binary = Path(os.environ.get("LSP_BINARY", ROOT / "target/release/deslop-lsp")).resolve(strict=True)
        revision = os.environ.get("LSP_CORPUS_REVISION", "HEAD")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            with running(binary, root) as (child, _, _, count):
                self.assertEqual(count, 1)
                fresh_physical, fresh_live = snapshot(child.pid)
            workspace = root / "loaded"
            workspace.mkdir()
            archive(workspace, revision)
            with running(binary, workspace) as session:
                child, messages, observed, count = session
                self.assertGreater(count, 1)
                samples = editor_samples(session, workspace / PROBE)
                change(session, lambda: (workspace / "crates").rename(root / "withdrawn"))
                report = request(child, messages, "deslop/reportGet", 80, observed, DEADLINE)
                self.assertEqual(files_analysed(report), 1)
                self.assertEqual(report["clusters"], [])
                final_physical, final_live = snapshot(child.pid)

        sizes, live = zip(*samples)
        self.assertLessEqual(max(sizes) - min(sizes), min(sizes) // 10, "report size changed during edits")
        released = live[-1] - final_live
        self.assertGreater(released, 0, "withdrawing the corpus must release live allocations")
        with self.subTest(cause="full reports retained across editor edits"):
            self.assertLessEqual(live[-1] - live[0], REPORT_BUDGET * max(sizes),
                                 "live heap growth exceeded the two-report budget")
        with self.subTest(cause="withdrawn corpus remains live"):
            self.assertLessEqual(final_live - fresh_live, (live[-1] - fresh_live) * MAX_RETAINED_FRACTION)
        with self.subTest(cause="freed pages still charged to the server"):
            self.assertLessEqual(final_physical - fresh_physical, released * MAX_RETAINED_FRACTION,
                                 "physical footprint stayed above the one-file budget")


if __name__ == "__main__":
    unittest.main()
