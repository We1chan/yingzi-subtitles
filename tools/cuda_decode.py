"""Optional greedy CUDA decoder for the pinned Qwen3-ASR Transformers backend."""
from types import SimpleNamespace

import torch
from transformers import StaticCache


# The audio prompt and generated tokens share this space. If we run out,
# retry via generate() with the original token limit, never truncate.
CAPACITY = 512
# qwen-asr 0.0.6 passes these in this order to thinker.generate(). With
# no thinker pad token, Transformers pads finished rows with the first EOS.
EOS = (151645, 151643)


class DecodeGraph:
    """One single-token step, replayable for different prompts of the same batch size."""

    def __init__(self, thinker, batch, eos=EOS):
        cfg = thinker.model.config
        device = thinker.device
        self.cache = StaticCache(config=cfg, max_cache_len=CAPACITY)
        self.cache.early_initialization(batch, cfg.num_key_value_heads, cfg.head_dim, thinker.dtype, device)
        self.mask = torch.zeros((batch, CAPACITY), dtype=torch.bool, device=device)
        self.position = torch.zeros(1, dtype=torch.long, device=device)
        self.rope = torch.zeros((batch, 1), dtype=torch.long, device=device)
        self.token = torch.zeros_like(self.rope)
        self.finished = torch.zeros_like(self.token, dtype=torch.bool)
        self.output = torch.empty((batch, CAPACITY), dtype=torch.long, device=device)
        self.index = torch.zeros_like(self.position)
        self.eos = eos
        self.graph = self._capture(thinker)

    def _capture(self, thinker):
        # Warm up the kernels on a side stream. Do not capture the variable
        # length audio encoder, prefill or text postprocessing.
        stream = torch.cuda.Stream()
        stream.wait_stream(torch.cuda.current_stream())
        with torch.cuda.stream(stream):
            for _ in range(2):
                self._step(thinker)
        graph = torch.cuda.CUDAGraph()
        with torch.cuda.graph(graph, stream=stream):
            self._step(thinker)
        return graph

    def _store(self, logits):
        token = logits.argmax(-1, keepdim=True)
        self.token.copy_(torch.where(self.finished, self.eos[0], token))
        self.finished.logical_or_((token == self.eos[0]) | (token == self.eos[1]))
        self.output.index_copy_(1, self.index, self.token)
        self.index.add_(1)

    def _step(self, thinker):
        self.mask.index_fill_(1, self.position, True)
        hidden = thinker.model(
            input_ids=self.token, past_key_values=self.cache, use_cache=True,
            attention_mask=self.mask[:, None, None, :], position_ids=self.rope,
            cache_position=self.position,
        ).last_hidden_state
        self._store(thinker.lm_head(hidden)[:, -1])
        self.position.add_(1)
        self.rope.add_(1)

    def decode(self, thinker, inputs, limit):
        ids = inputs["input_ids"]
        width = ids.shape[1]
        prefill = thinker(**inputs, use_cache=True)
        # Copy the real prompt (including its left padding), then mask all
        # unused cache entries. Never carry a prior request's positions or EOS.
        for dst, src in zip(self.cache.layers, prefill.past_key_values.layers, strict=True):
            dst.keys[:, :, :width].copy_(src.keys)
            dst.values[:, :, :width].copy_(src.values)
        self.mask.zero_()
        self.mask[:, :width].copy_(inputs["attention_mask"])
        self.position.fill_(width)
        self.rope.copy_(prefill.rope_deltas + width)
        self.finished.zero_()
        self.index.zero_()
        self._store(prefill.logits[:, -1])
        del prefill

        # Only poll the host every four tokens. Finished rows emit padding
        # until all the other rows have reached EOS.
        count = 1
        end = min(limit, CAPACITY - width + 1)
        done = False
        while count < end and not done:
            for _ in range(min(4, end - count)):
                self.graph.replay()
                count += 1
            done = self.finished.all().item()
        if not done and count < limit:
            return None
        return SimpleNamespace(sequences=torch.cat((ids, self.output[:, :count]), dim=1))


class CudaDecoder:
    """Expose the generate/device/dtype interface used by qwen-asr 0.0.6."""

    def __init__(self, model, lock, budget):
        self.model = model
        self.device = model.device
        self.dtype = model.dtype
        self.lock = lock
        self.budget = budget
        self.graphs = {}
        config = model.generation_config
        self.disabled = (config.do_sample or config.num_beams != 1
                         or config.eos_token_id != sorted(EOS) or config.pad_token_id != EOS[1])
        self.status = None

    def _eligible(self, inputs):
        batch, width = inputs["input_ids"].shape
        if self.disabled or batch < 2 or width > CAPACITY - 64:
            return False
        if self.budget() < 1200:
            self.graphs.clear()
            return False
        # Transformers omits the attention mask entirely for unpadded
        # batches and switches SDPA kernels. Forcing a static mask there
        # changes rounding enough to sometimes change the selected word.
        return not inputs["attention_mask"].all().item()

    def _graph(self, batch):
        if batch in self.graphs:
            self.status = "replay"
            return self.graphs[batch]
        # Capture cannot race GPU work on the aligner stream. Replay can.
        with self.lock:
            # At most two batch sizes resident, ~56 MiB of KV per row.
            if len(self.graphs) >= 2:
                self.graphs.pop(next(iter(self.graphs)))
            self.graphs[batch] = DecodeGraph(self.model.thinker, batch)
        self.status = "capture"
        return self.graphs[batch]

    @torch.inference_mode()
    def generate(self, *, max_new_tokens, **inputs):
        self.status = "eager"
        try:
            if self._eligible(inputs):
                batch = inputs["input_ids"].shape[0]
                result = self._graph(batch).decode(self.model.thinker, inputs, max_new_tokens)
                if result is not None:
                    return result
                self.status = "overflow"
        except Exception as exc:
            self.graphs.clear()
            self.disabled = True
            self.status = f"fallback: {type(exc).__name__}"
        # Leave the exception scope and release the graph before retrying.
        return self.model.generate(max_new_tokens=max_new_tokens, **inputs)
