"""Local inference scheduling only. These tests never load weights or touch the GPU."""
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch

from tools import inference as inf


class Oom(RuntimeError):
    pass


class SessionTests(unittest.TestCase):
    def setUp(self):
        torch = MagicMock()
        torch.cuda.OutOfMemoryError = Oom
        self.enterContext(patch.dict(sys.modules, torch=torch))
        self.budget = self.enterContext(patch.object(inf, "budget", return_value=8000))
        self.load = self.enterContext(patch.object(inf, "load", side_effect=lambda k, d: (k, d)))
        self.clear = self.enterContext(patch.object(inf, "clear_gpu"))
        self.session = inf.Session()
        self.session.batch = 4
        self.session.parallel = True
        self.addCleanup(self.session.pool.shutdown)

    def test_switching_alignment_directory_invalidates_only_aligner(self):
        s = self.session
        self.load.side_effect = lambda *args: args
        request = {"kind": "align", "device": "cpu", "rows": []}
        with patch.object(inf, "read_batch", return_value=[]), patch.object(s, "infer", return_value=[]):
            s.dispatch(request)
            s.dispatch(dict(request, align_model="custom"))
            self.assertEqual(s.models["align"][1], ("align", "cpu", "custom"))
            s.dispatch(dict(request, align_model="custom"))
            self.assertEqual(self.load.call_count, 2)
            s.dispatch(request)
            self.assertEqual(s.models["align"][1], ("align", "cpu"))

    def test_warm_reuse_and_explicit_cpu(self):
        s = self.session
        s.ensure("asr")
        s.ensure("align")
        s.ensure("asr")
        self.assertEqual(self.load.call_count, 2)
        s.dispatch({"kind": "warm", "device": "cpu"})
        self.assertEqual(set(s.models), {"vad"})
        self.assertEqual(self.clear.call_count, 2)

    def test_low_budget_defers_prefetch_and_reclaims_before_cpu(self):
        s = self.session
        s.ensure("asr")
        self.budget.side_effect = lambda: 500 if s.gpu("asr") else 5000
        self.assertFalse(s.ensure("align", speculative=True))
        self.assertTrue(s.gpu("asr"))
        s.ensure("align")
        self.assertTrue(s.gpu("align"))
        self.assertNotIn("asr", s.models)
        self.budget.side_effect = None
        self.budget.return_value = 500
        s.trim()
        self.assertFalse(s.models)
        s.ensure("asr")
        self.assertFalse(s.gpu("asr"))

    def test_load_oom_and_cooldown(self):
        self.load.side_effect = [Oom(), "cpu-model"]
        s = self.session
        s.ensure("asr")
        s.ensure("asr")
        self.assertEqual(s.models["asr"], ("cpu", "cpu-model"))
        self.assertEqual(self.load.call_count, 2)
        self.assertTrue(s.stats["cpu_fallback"])

    def test_low_memory_releases_graphs_before_weights(self):
        s = self.session
        s.ensure("asr")
        s.ensure("align")
        graphs = {4: object()}
        s.models["asr"] = ("cuda", MagicMock(model=MagicMock(graphs=graphs)))
        self.budget.side_effect = lambda: 950 if graphs else 1200
        s.trim()
        self.assertFalse(graphs)
        self.assertTrue(s.stats["graphs_released"])
        self.assertTrue(s.gpu("asr") and s.gpu("align"))
        self.clear.assert_not_called()

    def test_batch_oom_halves_then_falls_back_without_reordering(self):
        s = self.session
        s.ensure("asr")
        rows = [1, 2, 3, 4]

        def run(kind, model, audio, group, req):
            if model[1] == "cuda" and (len(group) > 2 or 3 in group):
                raise Oom()
            return list(group)

        with patch.object(inf, "run_model", side_effect=run):
            out = s.infer("asr", [([1], 16000)] * 4, rows, {})
        self.assertEqual(out, rows)
        self.assertEqual(s.stats["asr"], [2, 1, 1])
        self.assertTrue(s.stats["cpu_fallback"])
        self.assertFalse(s.gpu("asr"))

    def test_optional_alignment_failure_preserves_speech_and_prefetch(self):
        s = self.session
        req = {"kind": "asr", "device": "auto", "rows": [[0, 1]], "next": [[1, 2]],
               "previous": [{"start": 2, "end": 3}]}

        def run(kind, model, audio, rows, env):
            if kind == "align":
                raise ValueError("defer")
            return rows

        with tempfile.NamedTemporaryFile() as f, patch.object(inf, "run_model", side_effect=run), \
                patch.object(inf, "read_batch", return_value=[([1], 16000)]) as read:
            req["wav"] = f.name
            self.assertEqual(s.dispatch(req), {"rows": [[0, 1]], "aligned": None})
            self.assertTrue(s.stats["deferred"])
            req.update(rows=req["next"], next=[], previous=[])
            self.assertEqual(s.dispatch(req)["rows"], [[1, 2]])
            self.assertTrue(s.stats["prefetch_hit"])
            self.assertEqual(read.call_count, 3)
            self.assertIsNone(s.prefetched)


if __name__ == "__main__":
    unittest.main()
