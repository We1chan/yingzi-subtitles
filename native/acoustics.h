#pragma once

// Silero and the optional speaker model use the ONNX CPU execution provider.
// Preserve the previous 64 samples and the recurrent tensor for each 512-sample hop.
class AcousticModels {
    Ort::Env env{nullptr};
    Ort::Session vad{nullptr}, speaker{nullptr};
    Ort::MemoryInfo memory{nullptr};

    Ort::Session load(const fs::path &file, int threads) {
        Ort::SessionOptions options;
        options.SetInterOpNumThreads(1);
        options.SetIntraOpNumThreads(threads);
        return Ort::Session(env, file.c_str(), options);
    }
    template <class T> Ort::Value input(T *p, size_t n, vector<int64_t> shape) {
        return Ort::Value::CreateTensor<T>(memory, p, n, shape.data(), shape.size());
    }
    // ONNX Runtime sessions accept concurrent Run calls. All other state is local.
    vector<float> predict(const float *samples, int64_t total) {
        vector<float> state(256), chunk(576), probabilities;
        int64_t rate = 16000;
        const char *in[] = {"input", "state", "sr"}, *out[] = {"output", "stateN"};
        Ort::Value args[] = {input(chunk.data(), 576, {1, 576}), input(state.data(), 256, {2, 1, 128}),
                             input(&rate, 1, {})};
        for (int64_t offset = 0; offset < total; offset += 512) {
            auto used = min<int64_t>(512, total - offset);
            copy_n(samples + offset, used, chunk.begin() + 64);
            fill(chunk.begin() + 64 + used, chunk.end(), 0.f);
            auto values = vad.Run(Ort::RunOptions{nullptr}, in, args, 3, out, 2);
            require(values[0].GetTensorTypeAndShapeInfo().GetElementCount() == 1 &&
                        values[1].GetTensorTypeAndShapeInfo().GetElementCount() == state.size(),
                    "Invalid Silero output");
            probabilities.push_back(*values[0].GetTensorData<float>());
            copy_n(values[1].GetTensorData<float>(), state.size(), state.begin());
            copy_n(chunk.begin() + 512, 64, chunk.begin());
        }
        return probabilities;
    }
    Tensor embedding(Tensor audio) {
        static const auto filters = mel_filters(true);
        static const auto window = at::hamming_window(400, false);
        if (audio.numel() < 16000)
            audio = audio.repeat({(15999 / audio.numel()) + 1}).slice(0, 0, 16000);
        auto frames = audio.unfold(0, 400, 160);
        frames = frames - frames.mean(1, true);
        auto prev = at::cat({frames.slice(1, 0, 1), frames.slice(1, 0, -1)}, 1);
        auto power = at::fft_rfft((frames - prev * 0.97) * window, 512).abs().square();
        auto mel = at::matmul(power, filters.t()).clamp_min_(numeric_limits<float>::epsilon()).log_();
        if (!speaker) {
            // Compute 20 MFCCs when the speaker model is absent.
            static const auto dct = at::cos((at::arange(80, at::kFloat) + .5).view({80, 1}) *
                                            at::arange(1, 21, at::kFloat) * (acos(-1.) / 80.)) *
                                    sqrt(2. / 80.);
            auto cep = at::matmul(mel, dct);
            return at::cat({cep.mean(0), cep.std(0, false)});
        }
        mel = (mel - mel.mean(0, true)).contiguous();
        auto x = input(mel.data_ptr<float>(), mel.numel(), {1, mel.size(0), 80});
        const char *in[] = {"x"}, *out[] = {"embedding"};
        auto value = speaker.Run(Ort::RunOptions{nullptr}, in, &x, 1, out, 1);
        int64_t dim = value[0].GetTensorTypeAndShapeInfo().GetElementCount();
        return at::from_blob(value[0].GetTensorMutableData<float>(), {dim}, at::kFloat).clone();
    }

public:
    AcousticModels() {
        auto lib = LoadLibraryW(L"onnxruntime.dll");
        require(lib != nullptr, "Cannot load onnxruntime.dll");
        auto base = reinterpret_cast<decltype(&OrtGetApiBase)>(GetProcAddress(lib, "OrtGetApiBase"));
        require(base != nullptr, "ONNX Runtime API unavailable");
        auto api = base()->GetApi(ORT_API_VERSION);
        require(api != nullptr, "ONNX Runtime version too old");
        Ort::InitApi(api);
        env = Ort::Env(ORT_LOGGING_LEVEL_ERROR, "yingzi");
        memory = Ort::MemoryInfo::CreateCpu(OrtArenaAllocator, OrtMemTypeDefault);
    }
    json run(const string &kind, const json &req, Tensor audio) {
        if (kind != "speaker") {
            if (!vad)
                vad = load(L"runtime-native/inference/silero_vad.onnx", 1);
            if (kind == "warm")
                return true;
            // Each range starts from a fresh recurrent state, as in a separate request.
            vector<future<vector<float>>> jobs;
            auto samples = audio.data_ptr<float>();
            for (auto n : req.at("lengths").get<vector<int64_t>>()) {
                jobs.push_back(async(launch::async, [=] { return predict(samples, n); }));
                samples += n;
            }
            json result = json::array();
            for (auto &job : jobs)
                result.push_back(job.get());
            return result;
        }
        if (!speaker && fs::exists(L"models/speaker.onnx"))
            speaker = load(L"models/speaker.onnx", 3);
        vector<Tensor> features;
        for (auto &row : audio.split_with_sizes(req.at("lengths").get<vector<int64_t>>())) {
            require(row.numel() > 0, "Empty speaker segment");
            auto v = embedding(row);
            features.push_back(v / v.norm().clamp_min(1e-7));
        }
        auto x = at::stack(features);
        if (!speaker)
            x = (x - x.mean(0)) / (x.std(0, false) + 1e-6);
        json result = json::array();
        for (auto &v : x.unbind())
            result.push_back(floats(v));
        return result;
    }
};
