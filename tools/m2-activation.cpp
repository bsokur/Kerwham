// Standalone M2 handle control. Build separately in an x64 developer shell.
// No capture, audio, D3D device, media samples or Kerwham code. Only count
// this process's handles after all per-cycle COM objects have been released.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <dxgi1_6.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mftransform.h>
#include <wrl/client.h>
#include <cstdio>
#include <system_error>
#include <thread>
#include <utility>

namespace {
using Microsoft::WRL::ComPtr;

HRESULT adapter_id(LUID& id) {
    ComPtr<IDXGIFactory6> factory;
    HRESULT hr = CreateDXGIFactory1(IID_PPV_ARGS(&factory));
    if (FAILED(hr)) return hr;
    ComPtr<IDXGIAdapter1> adapter;
    hr = factory->EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        IID_PPV_ARGS(&adapter));
    if (FAILED(hr)) return hr;
    DXGI_ADAPTER_DESC1 desc{};
    hr = adapter->GetDesc1(&desc);
    if (FAILED(hr)) return hr;
    if (desc.Flags != 0) return DXGI_ERROR_UNSUPPORTED;
    id = desc.AdapterLuid;
    return S_OK;
}

// Release counts are diagnostic. Never release a reference a second time.
struct Counts {
    ULONG transform = 0;
    ULONG activation = 0;
};

// Match every candidate attribute, including the CLSID and opaque hardware
// URL. Keep the preferred entry on missing identity, comparison failure or tie.
bool simpler_alias(IMFActivate* candidate, IMFActivate* choice) {
    GUID clsid{};
    UINT32 length = 0, count = 0, current = 0;
    BOOL matches = FALSE;
    return SUCCEEDED(candidate->GetGUID(MFT_TRANSFORM_CLSID_Attribute, &clsid)) && clsid != GUID{} &&
        SUCCEEDED(candidate->GetStringLength(MFT_ENUM_HARDWARE_URL_Attribute, &length)) &&
        length != 0 && SUCCEEDED(candidate->GetCount(&count)) &&
        SUCCEEDED(choice->GetCount(&current)) && count < current &&
        SUCCEEDED(candidate->Compare(choice, MF_ATTRIBUTES_MATCH_OUR_ITEMS, &matches)) &&
        matches;
}

enum class Mode { Enumerate, Activate, Matched };

HRESULT probe(const LUID& id, Mode mode, Counts& refs) {
    ComPtr<IMFAttributes> attrs;
    HRESULT hr = MFCreateAttributes(&attrs, 1);
    if (FAILED(hr)) return hr;
    hr = attrs->SetBlob(MFT_ENUM_ADAPTER_LUID,
        reinterpret_cast<const UINT8*>(&id), sizeof(id));
    if (FAILED(hr)) return hr;
    MFT_REGISTER_TYPE_INFO in{MFMediaType_Video, MFVideoFormat_NV12};
    MFT_REGISTER_TYPE_INFO out{MFMediaType_Video, MFVideoFormat_H264};
    IMFActivate** items = nullptr;
    UINT32 count = 0;
    hr = MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
        &in, &out, attrs.Get(), &items, &count);
    if (FAILED(hr)) return hr;
    if (!items) return MF_E_TOPO_CODEC_NOT_FOUND;

    // MFTEnum2 transfers one reference per entry and one task-allocated array.
    // Only the matched phase may replace the first candidate with an alias.
    ComPtr<IMFActivate> choice;
    for (UINT32 i = 0; i < count; ++i) {
        ComPtr<IMFActivate> item;
        item.Attach(items[i]);
        if (item && (!choice || (mode == Mode::Matched && simpler_alias(item.Get(), choice.Get()))))
            choice = std::move(item);
    }
    CoTaskMemFree(items);
    if (!choice) return MF_E_TOPO_CODEC_NOT_FOUND;
    if (mode != Mode::Enumerate) {
        ComPtr<IMFTransform> encoder;
        hr = choice->ActivateObject(IID_PPV_ARGS(&encoder));
        if (SUCCEEDED(hr)) hr = choice->ShutdownObject();
        refs.transform = encoder.Reset();
    }
    refs.activation = choice.Reset();
    return hr;
}

HRESULT cycle(const LUID& id, Mode mode, Counts& refs) {
    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (FAILED(hr)) return hr;
    hr = MFStartup(MF_VERSION, MFSTARTUP_LITE);
    if (SUCCEEDED(hr)) {
        hr = probe(id, mode, refs);
        const HRESULT stopped = MFShutdown();
        if (SUCCEEDED(hr)) hr = stopped;
    }
    CoUninitialize();
    return hr;
}

HRESULT trace() {
    LUID id{};
    HRESULT hr = adapter_id(id);
    if (FAILED(hr)) return hr;
    constexpr const char* phases[] = {"enumerate", "activate", "activate-new-thread", "matched"};
    for (unsigned phase = 0; phase < _countof(phases); ++phase) {
        DWORD baseline = 0;
        bool growth = false;
        for (unsigned i = 1; i <= 10; ++i) {
            Counts refs{};
            if (phase == 2) {
                // Join before sampling or reading any of this thread's results.
                std::thread worker([&] { hr = cycle(id, Mode::Activate, refs); });
                worker.join();
            } else {
                const Mode mode = phase == 0 ? Mode::Enumerate :
                    phase == 1 ? Mode::Activate : Mode::Matched;
                hr = cycle(id, mode, refs);
            }
            if (FAILED(hr)) return hr;
            Sleep(300);
            DWORD handles = 0;
            if (!GetProcessHandleCount(GetCurrentProcess(), &handles))
                return HRESULT_FROM_WIN32(GetLastError());
            std::printf("%s %u handles=%lu transform_refs=%lu activation_refs=%lu\n",
                phases[phase], i, handles, refs.transform, refs.activation);
            if (i == 1) baseline = handles;
            if (handles > baseline) growth = true;
        }
        if (phase == 3 && growth) return E_FAIL;
    }
    return S_OK;
}
} // namespace

int main() {
    try {
        const HRESULT hr = trace();
        if (SUCCEEDED(hr)) return 0;
        std::fprintf(stderr, "M2 activation probe failed (0x%08lx)\n",
            static_cast<unsigned long>(hr));
    } catch (const std::system_error&) {
        std::fprintf(stderr, "M2 activation probe could not start a worker\n");
    }
    return 1;
}
