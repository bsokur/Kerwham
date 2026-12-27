// Windows 11 x64. All audio services are owned and polled by one MTA thread.
// No activation callback refers to a capture session or any Rust allocation.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <wrl.h>
#include <initguid.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audioclientactivationparams.h>
#include <functiondiscoverykeys_devpkey.h>
#include <memory>
#include <new>

using namespace Microsoft::WRL;

namespace {
constexpr UINT32 max_frames = 12'000;
struct Endpoint {
    wchar_t id[1024];
    wchar_t name[512];
};
static_assert(sizeof(Endpoint) == 3072);

struct Value {
    PROPVARIANT value = {};
    ~Value() { PropVariantClear(&value); }
};

// Treat virtual render endpoints, Stereo Mix and unknown form factors as
// ineligible. Repeat the check on the selected device at activation.
HRESULT describe(IMMDevice* device, Endpoint* result) noexcept {
    DWORD state = 0;
    HRESULT hr = device->GetState(&state);
    if (FAILED(hr)) return hr;
    if (state != DEVICE_STATE_ACTIVE) return AUDCLNT_E_DEVICE_INVALIDATED;
    ComPtr<IMMEndpoint> endpoint;
    hr = device->QueryInterface(IID_PPV_ARGS(&endpoint));
    if (FAILED(hr)) return hr;
    EDataFlow flow = eAll;
    hr = endpoint->GetDataFlow(&flow);
    if (FAILED(hr)) return hr;
    if (flow != eCapture) return S_FALSE;

    ComPtr<IPropertyStore> properties;
    hr = device->OpenPropertyStore(STGM_READ, &properties);
    if (FAILED(hr)) return hr;
    Value form;
    hr = properties->GetValue(PKEY_AudioEndpoint_FormFactor, &form.value);
    if (FAILED(hr)) return hr;
    if (form.value.vt != VT_UI4 || (form.value.ulVal != Microphone &&
        form.value.ulVal != Headset && form.value.ulVal != Handset)) return S_FALSE;
    Value name;
    hr = properties->GetValue(PKEY_Device_FriendlyName, &name.value);
    if (FAILED(hr)) return hr;
    if (name.value.vt != VT_LPWSTR || !name.value.pwszVal || !name.value.pwszVal[0])
        return S_FALSE;
    LPWSTR id = nullptr;
    hr = device->GetId(&id);
    if (FAILED(hr)) return hr;
    // Only copy complete, terminated strings. No alias with the Rust outputs.
    const size_t ni = id ? wcsnlen(id, _countof(result->id)) : 0;
    const size_t nn = wcsnlen(name.value.pwszVal, _countof(result->name));
    if (ni && ni < _countof(result->id) && nn < _countof(result->name)) {
        memcpy(result->id, id, (ni + 1) * sizeof(wchar_t));
        memcpy(result->name, name.value.pwszVal, (nn + 1) * sizeof(wchar_t));
    } else {
        hr = E_INVALIDARG;
    }
    CoTaskMemFree(id);
    return hr;
}

HRESULT devices(IMMDeviceEnumerator** out) noexcept {
    return CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_INPROC_SERVER,
                            IID_PPV_ARGS(out));
}

// ActivateAudioInterfaceAsync retains the completion object until completion
// and operation release. Even a late callback owns the event and parameters.
// The PROPVARIANT blob borrows its sibling member, so it must not be cleared.
class Activation final : public RuntimeClass<RuntimeClassFlags<ClassicCom>,
        IActivateAudioInterfaceCompletionHandler, FtmBase> {
public:
    AUDIOCLIENT_ACTIVATION_PARAMS params{};
    PROPVARIANT blob{};
    HANDLE ready = CreateEventW(nullptr, TRUE, FALSE, nullptr);

    ~Activation() override { if (ready) CloseHandle(ready); }

    HRESULT STDMETHODCALLTYPE ActivateCompleted(IActivateAudioInterfaceAsyncOperation*) noexcept override {
        return SetEvent(ready) ? S_OK : HRESULT_FROM_WIN32(GetLastError());
    }
};

HRESULT loopback(DWORD pid, IAudioClient** out) noexcept {
    auto completion = Make<Activation>();
    if (!completion || !completion->ready) return E_OUTOFMEMORY;
    completion->params.ActivationType = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
    completion->params.ProcessLoopbackParams = {pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE};
    completion->blob.vt = VT_BLOB;
    completion->blob.blob.cbSize = sizeof(completion->params);
    completion->blob.blob.pBlobData = reinterpret_cast<BYTE*>(&completion->params);
    ComPtr<IActivateAudioInterfaceAsyncOperation> operation;
    HRESULT hr = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        __uuidof(IAudioClient), &completion->blob, completion.Get(), &operation);
    if (FAILED(hr)) return hr;
    DWORD wait = WaitForSingleObject(completion->ready, 5000);
    if (wait != WAIT_OBJECT_0)
        return HRESULT_FROM_WIN32(wait == WAIT_TIMEOUT ? ERROR_TIMEOUT : GetLastError());
    ComPtr<IUnknown> service;
    HRESULT activated = E_UNEXPECTED;
    hr = operation->GetActivateResult(&activated, &service);
    if (FAILED(hr)) return hr;
    if (FAILED(activated)) return activated;
    return service ? service->QueryInterface(IID_PPV_ARGS(out)) : E_UNEXPECTED;
}

struct Input {
    ComPtr<IMMDevice> mic;
    ComPtr<IAudioClient> client;
    ComPtr<IAudioCaptureClient> packets;
    ULONGLONG next_check = 0;
    bool running = false;

    HRESULT microphone(LPCWSTR id) noexcept {
        ComPtr<IMMDeviceEnumerator> list;
        HRESULT hr = devices(&list);
        if (FAILED(hr)) return hr;
        hr = list->GetDevice(id, &mic);
        if (FAILED(hr)) return hr;
        Endpoint endpoint{};
        hr = describe(mic.Get(), &endpoint);
        if (FAILED(hr)) return hr;
        if (hr != S_OK || wcscmp(endpoint.id, id) != 0) return E_ACCESSDENIED;
        return mic->Activate(__uuidof(IAudioClient), CLSCTX_INPROC_SERVER,
                             nullptr, reinterpret_cast<void**>(client.GetAddressOf()));
    }
};
}

extern "C" HRESULT kw_mics(Endpoint* results, UINT32 capacity, UINT32* count, bool only_default) noexcept {
    if (!results || !capacity || !count) return E_INVALIDARG;
    *count = 0;
    ComPtr<IMMDeviceEnumerator> list;
    HRESULT hr = devices(&list);
    if (FAILED(hr)) return hr;
    ComPtr<IMMDeviceCollection> available;
    UINT total = 1;
    if (!only_default) {
        hr = list->EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE, &available);
        if (FAILED(hr)) return hr;
        hr = available->GetCount(&total);
        if (FAILED(hr)) return hr;
        if (total > capacity) return HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER);
    }
    for (UINT n = 0; n < total; ++n) {
        ComPtr<IMMDevice> device;
        hr = only_default ? list->GetDefaultAudioEndpoint(eCapture, eConsole, &device)
                          : available->Item(n, &device);
        if (FAILED(hr)) return hr;
        hr = describe(device.Get(), &results[*count]);
        if (FAILED(hr)) return hr;
        if (hr == S_OK) ++*count;
    }
    return S_OK;
}

extern "C" HRESULT kw_audio_open(DWORD pid, LPCWSTR id, Input** out) noexcept {
    if (!out || (pid != 0) == (id != nullptr) || pid == GetCurrentProcessId()) return E_INVALIDARG;
    auto audio = std::unique_ptr<Input>(new (std::nothrow) Input);
    if (!audio) return E_OUTOFMEMORY;
    HRESULT hr = id ? audio->microphone(id) : loopback(pid, &audio->client);
    if (FAILED(hr)) return hr;
    // Virtual process clients need an explicit PCM format. Shared mode handles
    // source rate and channel conversion without falling back to the system mix.
    const WAVEFORMATEX pcm{WAVE_FORMAT_PCM, 2, 48000, 192000, 4, 16, 0};
    DWORD flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
    if (pid) flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
    hr = audio->client->Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1'000'000, 0, &pcm, nullptr);
    if (FAILED(hr)) return hr;
    UINT32 frames = 0;
    hr = audio->client->GetBufferSize(&frames);
    if (FAILED(hr)) return hr;
    if (!frames || frames > max_frames) return AUDCLNT_E_BUFFER_SIZE_ERROR;
    hr = audio->client->GetService(IID_PPV_ARGS(&audio->packets));
    if (FAILED(hr)) return hr;
    *out = audio.release();
    return S_OK;
}

// Prepare every requested client and encoder before starting any input.
extern "C" HRESULT kw_audio_start(Input* audio) noexcept {
    HRESULT hr = audio->client->Start();
    if (SUCCEEDED(hr)) audio->running = true;
    return hr;
}

extern "C" HRESULT kw_audio_poll(Input* audio, short* pcm, UINT32 capacity,
        UINT64* time, UINT32* frames, DWORD* flags) noexcept {
    // GetBuffer also propagates invalidation. Check the bound endpoint on
    // idle reads in case a disabled device stops providing packets.
    if (audio->mic && GetTickCount64() >= audio->next_check) {
        audio->next_check = GetTickCount64() + 100;
        DWORD state = 0;
        HRESULT hr = audio->mic->GetState(&state);
        if (FAILED(hr)) return hr;
        if (state != DEVICE_STATE_ACTIVE) return AUDCLNT_E_DEVICE_INVALIDATED;
    }
    BYTE* data = nullptr;
    HRESULT hr = audio->packets->GetBuffer(&data, frames, flags, nullptr, time);
    if (FAILED(hr)) return hr;
    if (hr == AUDCLNT_S_BUFFER_EMPTY) return S_FALSE;
    if (!*frames) return E_UNEXPECTED;

    // Every nonempty acquisition reaches ReleaseBuffer here, even on a bad
    // length or missing pointer. A silent packet need not contain readable data.
    if (*frames > capacity || *frames > max_frames) hr = AUDCLNT_E_BUFFER_SIZE_ERROR;
    else if (*flags & AUDCLNT_BUFFERFLAGS_SILENT) memset(pcm, 0, *frames * 4u);
    else if (!data) hr = E_POINTER;
    else memcpy(pcm, data, *frames * 4u);
    HRESULT released = audio->packets->ReleaseBuffer(*frames);
    return FAILED(released) ? released : hr;
}

extern "C" HRESULT kw_audio_close(Input* audio) noexcept {
    HRESULT hr = audio->running ? audio->client->Stop() : S_OK;
    delete audio; // Capture service, audio client and endpoint, in that order.
    return hr;
}
