#pragma once

// Qwen3-ASR-1.7B and Qwen3-ForcedAligner-0.6B use the same audio tower
// topology and decoder, with different text widths and output projections.
#ifdef YINGZI_CUDA
static int64_t gpu_budget() {
    size_t available = 0, total = 0;
    if (cudaMemGetInfo(&available, &total) != cudaSuccess)
        return 0;
    auto stats = c10::cuda::CUDACachingAllocator::getDeviceStats(0);
    return (available + stats.reserved_bytes[0].current - stats.allocated_bytes[0].current) >> 20;
}

static void release_cache() { c10::cuda::CUDACachingAllocator::emptyCache(); }
#else
static int64_t gpu_budget() { return 0; }
static void release_cache() {}
#endif

class Qwen {
    using I = int64_t;
    using Tokens = vector<I>;
    using Batch = vector<Tokens>;
    struct KV {
        Tensor key, value;
    };

    at::Device device;
    at::ScalarType dtype;
    map<string, Tensor> weights;
    Tensor frequencies, position;
    bool align;
#ifdef YINGZI_CUDA
    static constexpr I capacity = 512;
    struct Replay {
        I batch;
        vector<KV> cache;
        Tensor token, position, rope, mask, output, column;
        at::cuda::CUDAGraph graph;
        Replay(I n, const at::TensorOptions &opts) : batch(n) {
            for (int i = 0; i < 28; ++i) {
                auto k = at::zeros({n, 8, capacity, 128}, opts);
                cache.push_back({k, at::zeros_like(k)});
            }
            token = at::zeros({n, 1}, opts.dtype(at::kLong));
            rope = at::zeros_like(token);
            position = at::zeros({1}, token.options());
            column = at::zeros_like(position);
            mask = at::zeros({n, capacity}, opts.dtype(at::kBool));
            output = at::zeros({capacity, n}, token.options());
        }
    };
    unique_ptr<Replay> replay;
    bool graph_failed = false;
#endif
    string graph_status;

    // Map a shard once. Conversion to FP32 on CPU or transfer to CUDA always
    // makes a private copy before the read-only mapping leaves this scope.
    void read_shard(const fs::path &file, bool tied) {
        HANDLE raw = CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                                 OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        require(raw != INVALID_HANDLE_VALUE, "Cannot open safetensors file");
        unique_ptr<void, decltype(&CloseHandle)> handle(raw, CloseHandle);
        LARGE_INTEGER size{};
        require(GetFileSizeEx(raw, &size) && size.QuadPart >= 8, "Truncated safetensors file");
        auto bytes = uint64_t(size.QuadPart);
        unique_ptr<void, decltype(&CloseHandle)> mapping(
            CreateFileMappingW(raw, nullptr, PAGE_READONLY, 0, 0, nullptr), CloseHandle);
        require(bool(mapping), "Cannot map safetensors file");
        unique_ptr<void, decltype(&UnmapViewOfFile)> view(
            MapViewOfFile(mapping.get(), FILE_MAP_READ, 0, 0, 0), UnmapViewOfFile);
        require(bool(view), "Cannot read mapped safetensors file");
        auto data = static_cast<char *>(view.get());
        uint64_t len = 0;
        memcpy(&len, data, 8);
        require(len > 0 && len <= 16 * 1024 * 1024 && len + 8 <= bytes, "Invalid safetensors header");
        auto info = json::parse(data + 8, data + 8 + len);
        for (const auto &[key, entry] : info.items()) {
            if (key == "__metadata__" || (tied && key == "thinker.lm_head.weight"))
                continue;
            auto offsets = entry.at("data_offsets").get<Tokens>();
            auto dims = entry.at("shape").get<Tokens>();
            require(entry.at("dtype") == "BF16" && offsets.size() == 2 && offsets[0] >= 0 &&
                        offsets[1] > offsets[0] && uint64_t(offsets[1]) <= bytes - (8 + len),
                    "Invalid BF16 tensor");
            I count = 1;
            for (I n : dims) {
                require(n > 0 && n <= (400000000 / count), "Unsupported tensor size");
                count *= n;
            }
            require(offsets[1] - offsets[0] == 2 * count, "Inconsistent tensor size");
            require((len + offsets[0]) % 2 == 0, "Invalid BF16 offset");
            auto buf = at::from_blob(data + 8 + len + offsets[0], dims, at::kBFloat16);
            weights.emplace(key, buf.to(device, dtype));
        }
    }
    const Tensor &w(const string &key) const {
        auto it = weights.find(key);
        if (it == weights.end())
            throw runtime_error("Missing model tensor: " + key);
        return it->second;
    }
    Tensor linear(const Tensor &x, const string &name, bool bias = false) const {
        return at::linear(x, w(name + ".weight"), bias ? w(name + ".bias") : Tensor());
    }
    Tensor norm(const Tensor &x, const string &name) const {
        return at::layer_norm(x, {x.size(-1)}, w(name + ".weight"), w(name + ".bias"));
    }
    Tensor rms(const Tensor &x, const string &name) const {
        auto f = x.to(at::kFloat);
        auto scale = at::rsqrt(f.square().mean(-1, true) + 1e-6);
        return (f * scale).to(dtype) * w(name + ".weight");
    }

    Tensor encode(Tensor features) const {
        const string a = "thinker.audio_tower.";
        I n = features.size(1), width = min<I>(n, 100), chunks = (n + 99) / 100;
        auto x = at::constant_pad_nd(features, {0, chunks * width - n}, 0.)
                     .view({128, chunks, width})
                     .transpose(0, 1)
                     .unsqueeze(1)
                     .contiguous();
        for (int i = 1; i <= 3; ++i) {
            auto p = a + "conv2d" + to_string(i);
            x = at::gelu(at::conv2d(x, w(p + ".weight"), w(p + ".bias"), {2, 2}, {1, 1}));
        }
        I length = (n / 100) * 13 + (n % 100 + 7) / 8;
        // The reference projects contiguous (chunk, time, channel*frequency)
        // rows. A strided view selects a different BF16 matrix multiply.
        x = linear(x.permute({0, 3, 1, 2}).contiguous().flatten(2), a + "conv_out");
        x = (x + position.slice(0, 0, x.size(1))).flatten(0, 1).slice(0, 0, length);
        for (int i = 0; i < 24; ++i) {
            auto p = a + "layers." + to_string(i) + ".";
            auto h = norm(x, p + "self_attn_layer_norm");
            auto project = [&](const char *name) {
                return linear(h, p + "self_attn." + name + "_proj", true)
                    .view({1, length, 16, 64})
                    .transpose(1, 2);
            };
            auto context = at::scaled_dot_product_attention(project("q"), project("k"), project("v"));
            x = x +
                linear(context.transpose(1, 2).reshape({length, 1024}), p + "self_attn.out_proj", true);
            h = norm(x, p + "final_layer_norm");
            x = x + linear(at::gelu(linear(h, p + "fc1", true)), p + "fc2", true);
        }
        x = norm(x, a + "ln_post");
        return linear(at::gelu(linear(x, a + "proj1", true)), a + "proj2", true);
    }

    Tensor decode(Tensor x, const Tensor &positions, const optional<Tensor> &mask, vector<KV> &cache,
                  I offset, const Tensor &slot = {}) const {
        I batch = x.size(0), length = x.size(1);
        auto angle = positions.unsqueeze(-1).to(at::kFloat) * frequencies;
        angle = at::cat({angle, angle}, -1).unsqueeze(1);
        auto cosines = angle.cos().to(dtype), sines = angle.sin().to(dtype);
        auto rotate = [&](Tensor t) {
            auto halves = t.chunk(2, -1);
            return t * cosines + at::cat({-halves[1], halves[0]}, -1) * sines;
        };
        for (int i = 0; i < 28; ++i) {
            auto p = "thinker.model.layers." + to_string(i) + ".";
            auto s = p + "self_attn.";
            auto h = rms(x, p + "input_layernorm");
            auto project = [&](const string &name) {
                return linear(h, s + name + "_proj").view({batch, length, -1, 128});
            };
            auto q = rotate(rms(project("q"), s + "q_norm").transpose(1, 2));
            auto k = rotate(rms(project("k"), s + "k_norm").transpose(1, 2));
            auto v = project("v").transpose(1, 2);
            if (slot.defined()) {
                auto &kv = cache.at(i);
                kv.key.index_copy_(2, slot, k);
                kv.value.index_copy_(2, slot, v);
                k = kv.key;
                v = kv.value;
            } else if (!align) {
                auto &kv = cache.at(i);
                kv.key.narrow(2, offset, length).copy_(k);
                kv.value.narrow(2, offset, length).copy_(v);
                if (offset) {
                    k = kv.key.narrow(2, 0, offset + length);
                    v = kv.value.narrow(2, 0, offset + length);
                }
            }
            bool gqa = device.is_cuda() && !mask.has_value();
            if (!gqa) {
                auto repeat = [=](Tensor t) {
                    return t.unsqueeze(2)
                        .expand({batch, 8, 2, t.size(2), 128})
                        .reshape({batch, 16, t.size(2), 128});
                };
                k = repeat(k);
                v = repeat(v);
            }
            auto context = at::scaled_dot_product_attention(
                q, k, v, mask, 0., length > 1 && !mask.has_value(), nullopt, gqa);
            x = x + linear(context.transpose(1, 2).reshape({batch, length, 2048}), s + "o_proj");
            h = rms(x, p + "post_attention_layernorm");
            auto gate = at::silu(linear(h, p + "mlp.gate_proj"));
            x = x + linear(gate * linear(h, p + "mlp.up_proj"), p + "mlp.down_proj");
        }
        return rms(x, "thinker.model.norm");
    }
#ifdef YINGZI_CUDA
    // Capture only the repeated one-token step. Audio and prefill keep
    // their actual lengths. All graph inputs and KV storage are persistent.
    void step(Replay &r) const {
        r.mask.index_fill_(1, r.position, true);
        auto x = at::embedding(w("thinker.model.embed_tokens.weight"), r.token);
        auto mask = r.mask.view({r.batch, 1, 1, capacity});
        auto h = decode(x, r.rope, mask, r.cache, 0, r.position);
        r.token.copy_(linear(h.select(1, 0), "thinker.lm_head").argmax(-1, true));
        r.output.index_copy_(0, r.column, r.token.t());
        r.column.add_(1);
        r.position.add_(1);
        r.rope.add_(1);
    }

    void capture(Replay &r) const {
        c10::cuda::getCurrentCUDAStream().synchronize();
        auto stream = c10::cuda::getStreamFromPool();
        c10::cuda::CUDAStreamGuard guard(stream);
        step(r);
        step(r);
        stream.synchronize();
        r.graph.capture_begin();
        try {
            step(r);
        } catch (...) {
            r.graph.capture_end();
            throw;
        }
        r.graph.capture_end();
        stream.synchronize();
    }

    optional<Batch> fast_decode(Tensor x, Tensor pos, const optional<Tensor> &mask, Tensor pad) {
        I n = x.size(0), width = x.size(1);
        if (!device.is_cuda() || !mask || width > capacity - 64 || graph_failed ||
            GetEnvironmentVariableW(L"YINGZI_NATIVE_EAGER", nullptr, 0))
            return nullopt;
        if (!replay || replay->batch != n) {
            replay.reset();
            if (gpu_budget() < 800)
                return nullopt;
            replay = make_unique<Replay>(n, x.options());
            capture(*replay);
            graph_status = "capture";
        } else
            graph_status = "replay";
        auto &r = *replay;
        auto hidden = decode(x, pos, mask, r.cache, 0);
        r.mask.zero_();
        r.mask.slice(1, 0, width).copy_(at::arange(width, pad.options()) >= pad);
        r.position.fill_(width);
        r.rope.copy_(width - pad);
        r.token.copy_(linear(hidden.select(1, -1), "thinker.lm_head").argmax(-1, true));
        r.output[0].copy_(r.token.flatten());
        r.column.fill_(1);
        Batch rows(n);
        vector<bool> done(n, false);
        I limit = capacity - width + 1;
        for (I begin = 0; begin < limit; begin += 8) {
            I end = min<I>(begin + 8, limit);
            for (I j = max<I>(begin, 1); j < end; ++j)
                r.graph.replay();
            auto chunk = r.output.slice(0, begin, end).cpu().contiguous();
            auto data = chunk.data_ptr<I>();
            for (I j = 0; j < chunk.numel(); ++j) {
                I id = data[j], i = j % n;
                if (id == 151643 || id == 151645)
                    done[i] = true;
                if (!done[i])
                    rows[i].push_back(id);
            }
            if (all_of(done.begin(), done.end(), [](bool b) { return b; }))
                return rows;
        }
        graph_status = "overflow";
        return nullopt;
    }

#endif

public:
    string status() const { return graph_status; }
    void release_graph() {
#ifdef YINGZI_CUDA
        replay.reset();
#endif
    }
    Qwen(const fs::path &dir, bool alignment, bool gpu)
        : device(gpu ? at::kCUDA : at::kCPU), dtype(gpu ? at::kBFloat16 : at::kFloat),
          align(alignment) {
        ifstream input(dir / "config.json");
        require(bool(input), "Qwen model config.json not found");
        auto cfg = json::parse(input).at("thinker_config");
        auto &text = cfg.at("text_config");
        require(text.at("num_hidden_layers") == 28 && text.at("hidden_size") == (align ? 1024 : 2048) &&
                    text.at("head_dim") == 128 && text.at("num_key_value_heads") == 8 &&
                    cfg.at("audio_config").at("encoder_layers") == 24,
                "Unsupported Qwen checkpoint");
        bool tied = !align && text.value("tie_word_embeddings", false);
        for (auto &file : fs::directory_iterator(dir))
            if (file.path().extension() == ".safetensors")
                read_shard(file.path(), tied);
        if (tied)
            weights.emplace("thinker.lm_head.weight", w("thinker.model.embed_tokens.weight"));
        frequencies = (1. / at::pow(1000000., at::arange(64, at::kFloat) / 64.)).to(device);
        auto scales = at::exp(at::arange(512, at::kFloat) * (-log(10000.) / 511.));
        auto angles = at::arange(13, at::kFloat).unsqueeze(1) * scales;
        position = at::cat({angles.sin(), angles.cos()}, 1).to(device, dtype);
    }
    Batch run(const json &req, Tensor pcm) {
        auto lengths = req.at("lengths").get<Tokens>();
        auto prompts = req.at("tokens").get<Batch>();
        I batch = lengths.size();
        require(batch > 0 && batch <= 4 && prompts.size() == batch, "Invalid Qwen batch size");
        I samples = *max_element(lengths.begin(), lengths.end());
        require(samples <= 480000 && *min_element(lengths.begin(), lengths.end()) > 0,
                "Unsupported segment length");
        samples = max<I>(samples, 400);
        auto padded = at::zeros({batch, samples}, at::kFloat);
        I index = 0;
        for (auto &wave : pcm.split_with_sizes(lengths))
            padded[index++].slice(0, 0, wave.numel()).copy_(wave);
        auto features = log_mel(padded).to(device, dtype);
        vector<Tensor> sound;
        Tokens left, audio_pos;
        I width = 0;
        for (I i = 0; i < batch; ++i) {
            I frames = min<I>(features.size(2), (lengths[i] + 159) / 160);
            sound.push_back(encode(features[i].slice(1, 0, frames)));
            auto &prompt = prompts[i];
            auto pad = find(prompt.begin(), prompt.end(), 151676);
            require(pad != prompt.end(), "Missing audio token");
            audio_pos.push_back(pad - prompt.begin());
            prompt.insert(pad, sound[i].size(0) - 1, 151676);
            width = max<I>(width, prompt.size());
        }
        require(width <= 4096, "Qwen prompt exceeds 4096 tokens");
        Tokens all;
        for (auto &prompt : prompts) {
            left.push_back(width - prompt.size());
            all.insert(all.end(), left.back(), 151643);
            all.insert(all.end(), prompt.begin(), prompt.end());
        }
        auto token = ids(all, device).view({batch, width});
        const auto &emb = w("thinker.model.embed_tokens.weight");
        auto x = at::embedding(emb, token);
        for (I i = 0; i < batch; ++i)
            x[i].narrow(0, left[i] + audio_pos[i], sound[i].size(0)).copy_(sound[i]);
        auto pad = ids(left, device).view({batch, 1});
        auto pos = at::arange(width, pad.options()) - pad;
        bool padded_batch = *max_element(left.begin(), left.end()) > 0;
        optional<Tensor> mask;
        if (padded_batch) {
            mask = (pos >= 0).view({batch, 1, 1, width}).expand({batch, 1, width, width}).tril();
            pos.masked_fill_(pos < 0, 1);
        }
        graph_status = "eager";
#ifdef YINGZI_CUDA
        if (!align) {
            try {
                auto result = fast_decode(x, pos, mask, pad);
                if (result)
                    return *result;
            } catch (const c10::OutOfMemoryError &) {
                // A smaller batch may still use a graph. Let the session decide.
                replay.reset();
                throw;
            } catch (const exception &e) {
                graph_status = string("fallback: ") + e.what();
                graph_failed = true;
                replay.reset();
            }
        }
#endif
        vector<KV> cache;
        if (!align) {
            for (int i = 0; i < 28; ++i) {
                auto k = at::empty({batch, 8, width + 512, 128}, x.options());
                cache.push_back({k, at::empty_like(k)});
            }
        }
        auto hidden = decode(x, pos, mask, cache, 0);
        Batch output(batch);
        if (align) {
            auto winners = linear(hidden, "thinker.lm_head").argmax(-1).cpu().contiguous();
            auto p = winners.data_ptr<I>();
            for (I i = 0; i < batch * width; ++i)
                if (all[i] == 151705)
                    output[i / width].push_back(p[i] * 80);
            return output;
        }
        vector<bool> done(batch, false);
        for (I step = 0; step < 512; ++step) {
            auto next = linear(hidden.select(1, -1), "thinker.lm_head").argmax(-1, true);
            auto cpu = next.cpu().contiguous();
            for (I i = 0; i < batch; ++i) {
                I id = cpu.data_ptr<I>()[i];
                if (id == 151643 || id == 151645)
                    done[i] = true;
                if (!done[i])
                    output[i].push_back(id);
            }
            if (all_of(done.begin(), done.end(), [](bool b) { return b; }) || step == 511)
                break;
            I offset = width + step;
            if (padded_batch)
                mask = (at::arange(offset + 1, pad.options()) >= pad).view({batch, 1, 1, offset + 1});
            hidden = decode(at::embedding(emb, next), offset - pad, mask, cache, offset);
        }
        return output;
    }
};

class QwenSession {
    unique_ptr<Qwen> asr, aligner;
    fs::path align_path;
    bool gpu = false;
    static bool cuda() {
#ifdef YINGZI_CUDA
        static const bool available = [] {
            int count = 0;
            cudaDeviceProp prop{};
            return cudaGetDeviceCount(&count) == cudaSuccess && count > 0 &&
                   cudaGetDeviceProperties(&prop, 0) == cudaSuccess && prop.major >= 8;
        }();
        return available;
#else
        return false;
#endif
    }

public:
    json run(const string &kind, const json &req, Tensor pcm) {
        bool align = kind == "align";
        require(align || kind == "asr", "Unsupported request");
        bool use_cuda = req.at("device") != "cpu" && cuda();
        auto dir = fs::u8path(req.at("model").get<string>());
        if (gpu != use_cuda) {
            asr.reset();
            aligner.reset();
            if (gpu)
                release_cache();
            gpu = use_cuda;
        }
        if (align && dir != align_path) {
            aligner.reset();
            align_path = dir;
        }
        auto &model = align ? aligner : asr;
        auto &other = align ? asr : aligner;
        auto lengths = req.at("lengths").get<vector<int64_t>>();
        const int64_t rows = lengths.size();
        // Four long rows only pay off on a GPU.
        if (!gpu && rows > 2 && *max_element(lengths.begin(), lengths.end()) > 16 * 16000)
            return {{"retry", 2}};
        if (!model && other && (!gpu || gpu_budget() < (align ? 2100 : 4650))) {
            other.reset();
            if (gpu)
                release_cache();
        }
        try {
            if (!model)
                model = make_unique<Qwen>(dir, align, gpu);
            auto result = model->run(req, pcm);
            return {{"device", gpu ? "cuda" : "cpu"}, {"graph", model->status()}, {"ids", result}};
        } catch (const c10::OutOfMemoryError &) {
            if (!gpu || req.at("device") != "auto")
                throw;
            // Shrinking the batch is far cheaper than moving the model to the CPU.
            if (model && (other || rows > 1)) {
                auto next = other ? rows : rows / 2;
                other.reset();
                model->release_graph();
                release_cache();
                return {{"retry", next}, {"oom", true}};
            }
            asr.reset();
            aligner.reset();
            release_cache();
            gpu = false;
            model = make_unique<Qwen>(dir, align, false);
            return {{"device", "cpu"}, {"graph", "oom-fallback"}, {"ids", model->run(req, pcm)}};
        }
    }
};
