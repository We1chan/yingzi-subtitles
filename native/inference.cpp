// Native CPU/CUDA inference. Only a UTF-8 JSON description and a borrowed
// float buffer cross the MSVC <-> Rust boundary.
#include <windows.h>
#include <ATen/ATen.h>
#include <ATen/Parallel.h>
#include <c10/core/InferenceMode.h>
#ifdef YINGZI_CUDA
#include <ATen/cuda/CUDAGraph.h>
#include <c10/cuda/CUDACachingAllocator.h>
#include <c10/cuda/CUDAGuard.h>
#endif
#include <json.hpp>
#define ORT_API_MANUAL_INIT
#include <onnxruntime_cxx_api.h>
#include <filesystem>
#include <fstream>
#include <future>
#include <map>
#include <optional>
#include <vector>

using at::Tensor;
using json = nlohmann::json;
using namespace std;
namespace fs = std::filesystem;

static void require(bool condition, const char *error) {
    if (!condition)
        throw runtime_error(error);
}

static Tensor ids(const vector<int64_t> &indices, at::Device dev) {
    return at::tensor(indices, at::kLong).to(dev);
}

static json floats(Tensor t) {
    t = t.to(at::kCPU, at::kFloat).contiguous();
    return vector<float>(t.data_ptr<float>(), t.data_ptr<float>() + t.numel());
}

// Slaney-normalized Whisper filters, or Kaldi's 80 triangular mel filters.
static Tensor mel_filters(bool kaldi) {
    auto mel = [=](double hz) {
        if (kaldi)
            return 1127. * log1p(hz / 700.);
        return hz < 1000. ? hz * 0.015 : 15. + log(hz / 1000.) * 27. / log(6.4);
    };
    auto hz = [](double m) { return m < 15. ? m / 0.015 : 1000. * exp((m - 15.) * log(6.4) / 27.); };
    const int bins = kaldi ? 80 : 128, fft = kaldi ? 512 : 400;
    const double low = mel(kaldi ? 20. : 0.);
    auto filter = at::zeros({bins, fft / 2 + 1}, at::kFloat);
    auto weights = filter.accessor<float, 2>();
    vector<double> edges;
    for (int i = 0; i < bins + 2; ++i) {
        double m = low + (mel(8000.) - low) * i / (bins + 1);
        edges.push_back(kaldi ? m : hz(m));
    }
    for (int i = 0; i < bins; ++i) {
        const auto l = edges[i], c = edges[i + 1], r = edges[i + 2];
        for (int j = 0; j <= fft / 2; ++j) {
            const double freq = j * 16000. / fft;
            const double x = kaldi ? mel(freq) : freq;
            weights[i][j] = (float)(max(0., min((x - l) / (c - l), (r - x) / (r - c))) *
                                    (kaldi ? 1. : 2. / (r - l)));
        }
    }
    return filter;
}

static Tensor log_mel(Tensor audio) {
    static const auto filter = mel_filters(false);
    static const auto window = at::hann_window(400);
    auto spectrum = at::stft(audio, 400, 160, 400, window, true, "reflect", false, true, true);
    auto mel = at::matmul(filter, spectrum.slice(-1, 0, -1).abs().square()).clamp_min_(1e-10).log10_();
    auto peak = std::get<0>(mel.flatten(1).max(1)).view({-1, 1, 1});
    return (at::maximum(mel, peak - 8.) + 4.) / 4.;
}

#include "acoustics.h"
#include "qwen.h"

// Output has thread-local lifetime through the next call. Never unwind
// through the FFI boundary, even when a model cannot fit in memory.
extern "C" __declspec(dllexport) const char *yingzi_infer(const char *request, const float *pcm,
                                                          size_t samples) noexcept {
    static thread_local string response;
    try {
        static const bool init = [] {
            at::set_num_threads(4);
            return true;
        }();
        c10::InferenceMode inference;
        auto req = json::parse(request);
        auto kind = req.at("kind").get<string>();
        auto audio = samples ? at::from_blob(const_cast<float *>(pcm), {int64_t(samples)}, at::kFloat)
                             : at::empty({0}, at::kFloat);
        static unique_ptr<AcousticModels> models;
        static unique_ptr<QwenSession> session;
        json result;
        if (kind == "release") {
            models.reset();
            session.reset();
            result = true;
        } else if (kind == "warm" || kind == "vad" || kind == "speaker") {
            if (!models)
                models = make_unique<AcousticModels>();
            result = models->run(kind, req, audio);
        } else {
            if (!session)
                session = make_unique<QwenSession>();
            result = session->run(kind, req, audio);
        }
        response = result.dump();
    } catch (const exception &e) {
        response = json{{"error", e.what()}}.dump(-1, ' ', false, json::error_handler_t::replace);
    } catch (...) {
        response = R"({"error":"Unexpected native inference error"})";
    }
    return response.c_str();
}
