"""Local model adapter. Persistent per-application model cache. All project, network and UI logic lives in Rust."""
import contextlib
from concurrent.futures import ThreadPoolExecutor
import gc
import queue
import threading
import time
import json
import os
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
os.environ.update(HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1",
                  TOKENIZERS_PARALLELISM="false", TORCH_HOME=str(ROOT / ".cache/torch"),
                  HF_HOME=str(ROOT / ".cache/huggingface"))
os.environ.setdefault("OMP_NUM_THREADS", "4")
CUDA_CAPTURE_LOCK = threading.Lock()


def samples(path, a, b):
    import soundfile as sf
    with sf.SoundFile(path) as f:
        if f.samplerate != 16000 or f.channels != 1:
            raise ValueError("推理音频格式无效")
        f.seek(round(a * 16000))
        return f.read(max(1, round(b * 16000) - f.tell()), dtype="float32"), 16000


def graph_supported():
    # The cache layout and generation defaults belong to these exact backends.
    from importlib.metadata import PackageNotFoundError, version
    try:
        return (version("qwen-asr") == "0.0.6" and version("transformers") == "4.57.6"
                and version("torch").split("+")[0] == "2.8.0")
    except PackageNotFoundError:
        return False


def load(kind, device, align_path=None):
    import torch
    if kind == "vad":
        from silero_vad import load_silero_vad
        return load_silero_vad(onnx=True)
    if kind == "speaker":
        model = ROOT / "models/speaker.onnx"
        if model.is_file():
            import onnxruntime as ort
            opts = ort.SessionOptions()
            opts.intra_op_num_threads = 3
            return ort.InferenceSession(str(model), opts, providers=["CPUExecutionProvider"])
        return None
    from qwen_asr import Qwen3ASRModel, Qwen3ForcedAligner
    cuda = device == "cuda"
    options = dict(device_map="cuda:0" if cuda else "cpu", dtype=torch.bfloat16 if cuda else torch.float32,
                   attn_implementation="sdpa", local_files_only=True)
    if kind == "asr":
        asr = Qwen3ASRModel.from_pretrained(str(ROOT / "models/Qwen3-ASR-1.7B"),
                                           max_inference_batch_size=4, max_new_tokens=512, **options)
        if cuda and os.environ.get("YINGZI_CUDA_GRAPH", "1") != "0" and graph_supported():
            if __package__:
                from .cuda_decode import CudaDecoder
            else:
                from cuda_decode import CudaDecoder
            asr.model = CudaDecoder(asr.model, CUDA_CAPTURE_LOCK, budget)
        return asr
    if kind == "align":
        return Qwen3ForcedAligner.from_pretrained(str(align_path or ROOT / "models/Qwen3-ForcedAligner-0.6B"), **options)
    raise ValueError("未知推理请求")


def speakers(model, req):
    import numpy as np
    import torch
    from torchaudio.compliance.kaldi import fbank
    from sklearn.cluster import AgglomerativeClustering
    features = []
    for a, b in req["intervals"]:
        x, _ = samples(req["wav"], a, min(b, a + 15))
        if not len(x):
            raise ValueError("说话人片段超出音频范围")
        if len(x) < 16000:
            x = np.resize(x, 16000)
        mel = fbank(torch.from_numpy(x).unsqueeze(0), num_mel_bins=80, sample_frequency=16000,
                    dither=0.0, window_type="hamming").numpy()
        if model is not None:
            mel -= mel.mean(0, keepdims=True)
            v = model.run(None, {model.get_inputs()[0].name: mel[None]})[0].ravel()
        else:
            from scipy.fft import dct
            cep = dct(mel, type=2, axis=1, norm="ortho")[:, 1:21]
            v = np.r_[cep.mean(0), cep.std(0)]
        features.append(v / max(1e-7, np.linalg.norm(v)))
    data = np.array(features)
    if model is None:
        data = (data - data.mean(0)) / (data.std(0) + 1e-6)
    count = min(max(int(req["count"]), 1), len(features))
    if count == 1:
        return [0] * len(features)
    # Bound memory when working with very long recordings.
    if len(data) > 2500:
        from sklearn.cluster import MiniBatchKMeans
        method = MiniBatchKMeans(n_clusters=count, random_state=0, n_init=5)
    else:
        method = AgglomerativeClustering(n_clusters=count, linkage="ward")
    return method.fit_predict(data).tolist()


def vad(model, req):
    import torch
    from silero_vad import get_speech_timestamps
    x, rate = samples(req["wav"], req["start"], req["end"])
    spans = get_speech_timestamps(torch.from_numpy(x), model, sampling_rate=rate,
                                  threshold=.35, min_speech_duration_ms=180,
                                  min_silence_duration_ms=350, speech_pad_ms=180, max_speech_duration_s=24)
    return [[s["start"] / rate, s["end"] / rate] for s in spans]


MIB = 1024 ** 2
LOAD_MIB = {"asr": 4800, "align": 2200}


def budget():
    import torch
    if not torch.cuda.is_available():
        return 0
    # Driver free memory excludes unused blocks in our own CUDA allocator.
    reusable = torch.cuda.memory_reserved() - torch.cuda.memory_allocated()
    return (torch.cuda.mem_get_info()[0] + reusable) // MIB


def clear_gpu():
    import torch
    gc.collect()
    torch.cuda.empty_cache()


def read_batch(path, ranges):
    return [samples(path, a, b) for a, b in ranges]


def run_model(kind, model, audio, rows, req):
    if kind == "asr":
        result = model.transcribe(audio=audio, language=req.get("language") or None,
                                  context=req.get("context") or "")
        data = [{"text": r.text.strip(), "language": r.language or ""} for r in result]
    else:
        result = model.align(audio=audio, text=[r["text"] for r in rows],
                             language=[r["language"] for r in rows])
        data = [[dict(text=t.text, start_time=float(t.start_time), end_time=float(t.end_time))
                 for t in r.items] for r in result]
    if len(data) != len(audio):
        raise ValueError("模型返回的片段数不匹配")
    return data


class Session:
    def __init__(self):
        self.models = {}
        self.align_path = None
        self.stats = {}
        self.pool = ThreadPoolExecutor(max_workers=2)
        self.prefetched = None
        self.batch = max(1, min(4, int(os.environ.get("YINGZI_BATCH_SIZE", "4"))))
        self.parallel = os.environ.get("YINGZI_PIPELINE", "1") != "0"
        self.stream = None
        self.retry_gpu_at = {}

    def gpu(self, kind):
        return self.models.get(kind, (None,))[0] == "cuda"

    def decoder(self):
        if self.gpu("asr"):
            return getattr(self.models["asr"][1], "model", None)
        return None

    def evict(self, kind):
        if kind in self.models:
            gpu = self.gpu(kind)
            del self.models[kind]
            self.stats.setdefault("released", []).append(kind)
            if gpu:
                clear_gpu()

    def trim(self, keep=None):
        # Drop replay buffers before evicting either set of model weights.
        graphs = getattr(self.decoder(), "graphs", None)
        if graphs and budget() < 1200:
            graphs.clear()
            self.stats["graphs_released"] = True
        # Insertion order is least recently used first. Never evict a running model.
        for k in list(self.models):
            if k != keep and self.gpu(k) and budget() < 1024:
                self.evict(k)

    def load_model(self, kind, device):
        if kind == "align" and self.align_path:
            return load(kind, device, self.align_path)
        return load(kind, device)

    def ensure(self, kind, cpu=False, speculative=False):
        import torch
        if kind not in LOAD_MIB:
            if kind not in self.models:
                self.models[kind] = ("cpu", self.load_model(kind, "cpu"))
            return True
        if time.monotonic() < self.retry_gpu_at.get(kind, 0):
            cpu = True
        need = LOAD_MIB[kind]
        other = "asr" if kind == "align" else "align"
        if not cpu and self.gpu(kind):
            self.models[kind] = self.models.pop(kind)
            if not speculative:
                self.trim(keep=kind)
            return True
        if not cpu and not speculative and budget() < need and self.gpu(other):
            self.evict(other)
        target = "cuda" if not cpu and budget() >= need else "cpu"
        if speculative and target == "cpu":
            return False
        if self.models.get(kind, (None,))[0] == target:
            return True
        self.evict(kind)
        try:
            self.models[kind] = (target, self.load_model(kind, target))
            return True
        except torch.cuda.OutOfMemoryError:
            if target != "cuda":
                raise
        # Leave the exception scope before collecting any partially loaded tensors.
        clear_gpu()
        self.retry_gpu_at[kind] = time.monotonic() + 30
        if speculative:
            return False
        if self.gpu(other):
            self.evict(other)
        self.stats["cpu_fallback"] = True
        return self.ensure(kind, cpu=True)

    def infer(self, kind, audio, rows, req, speculative=False):
        import torch
        limit = 1
        if self.gpu(kind):
            free = budget()
            limit = min(self.batch, 4 if free >= 1900 else 2 if free >= 1200 else 1)
            # Bound padding for long segments.
            if max(len(a[0]) for a in audio) > 16 * 16000:
                limit = min(limit, 2)
        data = []
        start = 0
        while start < len(rows):
            end = min(start + limit, len(rows))
            try:
                part = run_model(kind, self.models[kind][1], audio[start:end], rows[start:end], req)
            except Exception as exc:
                oom = isinstance(exc, torch.cuda.OutOfMemoryError) and self.gpu(kind)
                if speculative or (end == start + 1 and not oom):
                    raise
            else:
                self.stats.setdefault(kind, []).append(end - start)
                if kind == "asr":
                    status = getattr(self.decoder(), "status", None)
                    if status is not None:
                        self.stats.setdefault("decode", []).append(status)
                data.extend(part)
                start = end
                continue
            if oom:
                clear_gpu()
            if end - start > 1:
                limit = max(1, (end - start) // 2)
                self.stats["split"] = True
            else:
                self.evict(kind)
                self.retry_gpu_at[kind] = time.monotonic() + 30
                self.ensure(kind, cpu=True)
                self.stats["cpu_fallback"] = True
                limit = 1
        return data

    def overlap(self, req, audio):
        import torch
        if not self.parallel or not req.get("previous") or not self.gpu("asr"):
            return None
        if budget() < (1800 if self.gpu("align") else 3400):
            return None
        try:
            if not self.ensure("align", speculative=True) or budget() < 1800:
                return None
            if self.stream is None:
                self.stream = torch.cuda.Stream()
            self.stream.wait_stream(torch.cuda.current_stream())
        except Exception:
            # A speculative failure never invalidates completed recognition.
            return None
        self.stats["overlap"] = True

        def align_previous():
            rows = req["previous"]
            wavs = read_batch(req["wav"], [(r["start"], r["end"]) for r in rows])
            with CUDA_CAPTURE_LOCK, torch.cuda.stream(self.stream):
                try:
                    return self.infer("align", wavs, rows, req, speculative=True)
                finally:
                    self.stream.synchronize()

        future = self.pool.submit(align_previous)
        try:
            rows = self.infer("asr", audio, req["rows"], req, speculative=True)
        except Exception:
            # Both streams must finish before a retry can free either model.
            future.exception()
            self.stats["serial_retry"] = True
            return None
        if future.exception() is not None:
            self.stats["deferred"] = True
            return {"rows": rows, "aligned": None}
        return {"rows": rows, "aligned": future.result()}

    def dispatch(self, req):
        self.stats = {}
        kind, path = req["kind"], req.get("wav")
        if kind in ("asr", "align"):
            path_override = req.get("align_model") or None
            if path_override != self.align_path:
                self.evict("align")
                self.align_path = path_override
                self.retry_gpu_at.pop("align", None)
        cpu = req["device"] == "cpu"
        if cpu:
            for name in LOAD_MIB:
                if self.gpu(name):
                    self.evict(name)
        if kind == "warm":
            return self.ensure("vad")
        self.ensure(kind, cpu=cpu)
        if kind == "vad":
            return vad(self.models[kind][1], req)
        if kind == "speaker":
            return speakers(self.models[kind][1], req)
        rows = req["rows"]
        if kind == "align":
            audio = read_batch(path, [(r["start"], r["end"]) for r in rows])
            return self.infer(kind, audio, rows, req)
        stat = os.stat(path)
        key = (path, stat.st_size, stat.st_mtime_ns)
        prefetched, self.prefetched = self.prefetched, None
        if prefetched and prefetched[0] == (key, rows):
            audio = prefetched[1].result()
            self.stats["prefetch_hit"] = True
        else:
            audio = read_batch(path, rows)
        if self.parallel and req.get("next"):
            ranges = req["next"]
            self.prefetched = ((key, ranges), self.pool.submit(read_batch, path, ranges))
        result = self.overlap(req, audio)
        if result is not None:
            return result
        return {"rows": self.infer(kind, audio, rows, req), "aligned": None}


def main():
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    server = sys.stdout
    inbox = queue.Queue()

    def receive():
        # On Windows the venv launcher may be the direct child of the GUI.
        # Closing the parent's pipe must also stop the actual inference process.
        try:
            if os.name == "nt":
                # A pending blocking pipe read can stall native imports on Windows.
                # Peek before reading so imports and cancellation can both progress.
                import _winapi
                import msvcrt
                handle = msvcrt.get_osfhandle(sys.stdin.fileno())
                buf = bytearray()
                while True:
                    count, _ = _winapi.PeekNamedPipe(handle, 0)
                    if not count:
                        time.sleep(0.01)
                        continue
                    chunk, _ = _winapi.ReadFile(handle, min(count, 65536))
                    if not chunk:
                        break
                    buf.extend(chunk)
                    while b"\n" in buf:
                        line, _, buf = buf.partition(b"\n")
                        inbox.put(line)
            else:
                for line in sys.stdin:
                    inbox.put(line)
        finally:
            os._exit(0)

    with contextlib.redirect_stdout(sys.stderr):
        threading.Thread(target=receive, daemon=True).start()
        import torch
        torch.set_num_threads(min(6, os.cpu_count() or 4))
        session = Session()
        while True:
            try:
                line = inbox.get(timeout=10)
            except queue.Empty:
                session.trim()
                # Return otherwise reusable blocks to other applications when idle.
                if torch.cuda.is_initialized() and torch.cuda.memory_reserved() - torch.cuda.memory_allocated() > 256 * MIB:
                    torch.cuda.empty_cache()
                continue
            try:
                data = session.dispatch(json.loads(line))
                result = {"data": data}
            except Exception as exc:
                result = {"error": f"本机推理失败 {str(exc)[:400]}"}
            session.trim()
            if os.environ.get("YINGZI_METRICS"):
                result["stats"] = dict(session.stats, models={k: d for k, (d, _) in session.models.items()},
                                       peak_mib=torch.cuda.max_memory_allocated() // MIB)
            print(json.dumps(result, ensure_ascii=False), file=server, flush=True)



if __name__ == "__main__":
    raise SystemExit(main())

