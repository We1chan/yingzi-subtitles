"""Exercise token handling with CPU tensors and a deterministic stand-in for GPU replay."""
from types import SimpleNamespace
from threading import Lock
import unittest
from unittest.mock import Mock, patch

import torch

from tools.cuda_decode import CAPACITY, CudaDecoder, DecodeGraph


class FakeThinker:
    device = torch.device("cpu")
    dtype = torch.float32

    def __init__(self):
        self.model = Mock(side_effect=self.forward)
        self.model.config = SimpleNamespace(
            num_key_value_heads=1, head_dim=2, num_hidden_layers=1,
            get_text_config=lambda **kwargs: self.model.config,
        )
        self.steps = []

    @staticmethod
    def lm_head(ids):
        return torch.nn.functional.one_hot(ids, num_classes=8).float()

    def __call__(self, input_ids, attention_mask, use_cache):
        keys = input_ids[:, None, :, None].expand(-1, 1, -1, 2).float()
        return SimpleNamespace(
            logits=self.lm_head(input_ids),
            past_key_values=SimpleNamespace(layers=[SimpleNamespace(keys=keys, values=keys)]),
            rope_deltas=(attention_mask - 1).sum(1, keepdim=True),
        )

    def forward(self, input_ids, past_key_values, attention_mask, position_ids, cache_position, use_cache):
        self.steps.append((attention_mask.clone(), position_ids.clone(), cache_position.item()))
        return SimpleNamespace(last_hidden_state=(input_ids + 1) % 8)


def cpu_graph(thinker):
    def capture(graph, model):
        return SimpleNamespace(replay=lambda: graph._step(model))

    with patch.object(DecodeGraph, "_capture", capture):
        return DecodeGraph(thinker, 2, [5, 6])


class GraphTests(unittest.TestCase):
    def test_mixed_completion_left_padding_and_reuse(self):
        thinker = FakeThinker()
        graph = cpu_graph(thinker)
        inputs = dict(input_ids=torch.tensor([[0, 1, 6], [1, 2, 3]]),
                      attention_mask=torch.tensor([[0, 1, 1], [1, 1, 1]]))
        result = graph.decode(thinker, inputs, 10)
        self.assertEqual(result.sequences[:, 3:].tolist(), [[6, 5, 5, 5, 5], [3, 4, 5, 5, 5]])
        mask, rope, pos = thinker.steps[0]
        self.assertEqual(pos, 3)
        self.assertEqual(rope.tolist(), [[2], [3]])
        self.assertEqual(mask[:, 0, 0, :4].int().tolist(), [[0, 1, 1, 1], [1, 1, 1, 1]])
        self.assertFalse(mask[:, :, :, 4:].any())

        shorter = dict(input_ids=torch.tensor([[1], [2]]), attention_mask=torch.ones(2, 1, dtype=torch.long))
        result = graph.decode(thinker, shorter, 2)
        self.assertEqual(result.sequences.tolist(), [[1, 1, 2], [2, 2, 3]])
        mask, rope, pos = thinker.steps[-1]
        self.assertEqual(pos, 1)
        self.assertEqual(rope.tolist(), [[1], [1]])
        self.assertFalse(mask[:, :, :, 2:].any())
        self.assertEqual(graph.cache.layers[0].keys[:, 0, 0, 0].tolist(), [1, 2])

    def test_full_cache_requires_fallback_instead_of_truncation(self):
        thinker = FakeThinker()
        graph = cpu_graph(thinker)
        ids = torch.ones(2, CAPACITY - 1, dtype=torch.long)
        self.assertIsNone(graph.decode(thinker, dict(input_ids=ids, attention_mask=ids), 10))
        self.assertEqual(thinker.steps[-1][-1], CAPACITY - 1)


class DecoderTests(unittest.TestCase):
    def setUp(self):
        self.model = Mock()
        self.model.generation_config = SimpleNamespace(
            do_sample=False, num_beams=1, eos_token_id=[151643, 151645], pad_token_id=151643,
        )
        self.free = Mock(return_value=5000)
        self.decoder = CudaDecoder(self.model, Lock(), self.free)
        self.graph = self.enterContext(patch("tools.cuda_decode.DecodeGraph"))

    def generate(self, batch=2, width=10, padded=True):
        ids = torch.ones(batch, width, dtype=torch.long)
        mask = ids.clone()
        if padded:
            mask[0, :3] = 0
        return self.decoder.generate(input_ids=ids, attention_mask=mask, max_new_tokens=512)

    def test_skip_unpadded_single_and_long_prompts(self):
        self.generate(padded=False)
        self.generate(batch=1)
        self.generate(width=CAPACITY)
        self.graph.assert_not_called()
        self.assertEqual(self.model.generate.call_count, 3)

    def test_reuse_across_lengths_and_bound_resident_shapes(self):
        for batch in (2, 4, 3):
            self.generate(batch)
            self.assertEqual(self.decoder.status, "capture")
            self.generate(batch, width=35)
            self.assertEqual(self.decoder.status, "replay")
        self.assertEqual(self.graph.call_count, 3)
        self.assertEqual(len(self.decoder.graphs), 2)
        self.free.return_value = 500
        self.assertIs(self.generate(3), self.model.generate.return_value)
        self.assertFalse(self.decoder.graphs)

    def test_capture_error_disables_graphs_for_this_model(self):
        self.graph.side_effect = RuntimeError("capture")
        for _ in range(2):
            self.assertIs(self.generate(), self.model.generate.return_value)
        self.graph.assert_called_once()
        self.assertEqual(self.model.generate.call_count, 2)

    def test_overflow_retries_full_input_without_changing_limit(self):
        self.graph.return_value.decode.return_value = None
        self.assertIs(self.generate(), self.model.generate.return_value)
        self.assertEqual(self.decoder.status, "overflow")
        args = self.model.generate.call_args.kwargs
        self.assertEqual(args["max_new_tokens"], 512)
        self.assertEqual(tuple(args["input_ids"].shape), (2, 10))
        self.assertEqual(args["attention_mask"].sum().item(), 17)
