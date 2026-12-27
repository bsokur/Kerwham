// Standalone Kerwham M0 test window. Run motion.exe [new.csv] and close
// with Q or the normal window Close command. CSV is flushed only at exit.
// Build from x64 VS Developer PowerShell (Windows SDK 10.0.26100.0):
// cl /nologo /std:c++17 /O2 /W4 /WX /EHsc motion.cpp /link /subsystem:windows
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_3.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <cstdio>
#include <cstdlib>
#include <vector>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "d3d11.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "d3dcompiler.lib")
using Microsoft::WRL::ComPtr;

constexpr wchar_t title[] = L"Kerwham-M0-motion";
constexpr UINT width = 1920, height = 1080;
constexpr size_t maxRows = 16000; // 240 s at nominal 60 Hz, plus a hard limit

struct Sample {
    UINT id{};
    LARGE_INTEGER before{}, after{};
    HRESULT presentHr{}, countHr{}, statsHr{};
    UINT presentCount{};
    DXGI_FRAME_STATISTICS stats{};
};

static void check(HRESULT hr) {
    if (FAILED(hr)) throw hr;
}

static LRESULT CALLBACK windowProc(HWND window, UINT msg, WPARAM key, LPARAM data) {
    if (msg == WM_CLOSE || (msg == WM_KEYDOWN && key == 'Q')) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(window, msg, key, data);
}

// One full-screen triangle. A rotating pattern of moving bands, checks and
// a bright sweep changes every refresh. The marker is a pixel-aligned binary
// counter, least significant bit on the left, as in tools/M0-Motion.ps1.
constexpr char shader[] = R"(
cbuffer Source : register(b0) { uint frame; };
float4 vs(uint v : SV_VertexID) : SV_POSITION {
    return float4(v == 1 ? 3 : -1, v == 2 ? -3 : 1, 0, 1);
}
float4 ps(float4 pos : SV_Position) : SV_TARGET {
    uint2 p = uint2(pos.xy);
    if (p.x >= 64 && p.x < 1088 && p.y >= 96 && p.y < 160) {
        float level = (frame >> ((p.x - 64) / 64)) & 1;
        return float4(level, level, level, 1);
    }
    uint2 a = p + uint2(frame * 5, frame * 3);
    float3 color = frac(float3(a.x, a.y, a.x + a.y) / float3(960,540,1280));
    if (((a.x / 80 + a.y / 60) & 1) != 0) color = color.brg * 0.6;
    if ((1920 + p.x - (frame * 11) % 1920) % 1920 < 24)
        color = float3(1, 0.9, 0.2);
    return float4(color, 1);
}
)";

static ComPtr<ID3DBlob> compile(const char* entry, const char* model) {
    ComPtr<ID3DBlob> code;
    check(D3DCompile(shader, sizeof(shader) - 1, nullptr, nullptr, nullptr,
                     entry, model, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &code, nullptr));
    return code;
}

struct WaitHandle {
    HANDLE handle;
    ~WaitHandle() { if (handle) CloseHandle(handle); }
};

// Select the adapter driving the primary display, even on hybrid laptops.
static ComPtr<IDXGIAdapter1> primaryAdapter(IDXGIFactory2* factory) {
    const auto monitor = MonitorFromPoint({0, 0}, MONITOR_DEFAULTTOPRIMARY);
    for (UINT i = 0; ; ++i) {
        ComPtr<IDXGIAdapter1> adapter;
        check(factory->EnumAdapters1(i, &adapter));
        for (UINT j = 0; ; ++j) {
            ComPtr<IDXGIOutput> output;
            const HRESULT hr = adapter->EnumOutputs(j, &output);
            if (hr == DXGI_ERROR_NOT_FOUND) break;
            check(hr);
            DXGI_OUTPUT_DESC desc{};
            check(output->GetDesc(&desc));
            if (desc.AttachedToDesktop && desc.Monitor == monitor) return adapter;
        }
    }
}

static void present(HWND window, std::vector<Sample>& log) {
    ComPtr<IDXGIFactory2> factory;
    check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)));
    auto adapter = primaryAdapter(factory.Get());
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    constexpr D3D_FEATURE_LEVEL level = D3D_FEATURE_LEVEL_11_0;
    check(D3D11CreateDevice(adapter.Get(), D3D_DRIVER_TYPE_UNKNOWN, nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, &level, 1, D3D11_SDK_VERSION,
        &device, nullptr, &context));

    DXGI_SWAP_CHAIN_DESC1 desc{};
    desc.Width = width;
    desc.Height = height;
    desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = 2;
    desc.Scaling = DXGI_SCALING_NONE;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    desc.AlphaMode = DXGI_ALPHA_MODE_IGNORE;
    desc.Flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
    ComPtr<IDXGISwapChain1> swap;
    check(factory->CreateSwapChainForHwnd(device.Get(), window, &desc, nullptr, nullptr, &swap));
    check(factory->MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES));
    ComPtr<IDXGISwapChain2> queue;
    check(swap.As(&queue));
    check(queue->SetMaximumFrameLatency(1));
    WaitHandle ready{queue->GetFrameLatencyWaitableObject()};
    if (!ready.handle) throw E_FAIL;

    ComPtr<ID3D11Texture2D> target;
    ComPtr<ID3D11RenderTargetView> view;
    check(swap->GetBuffer(0, IID_PPV_ARGS(&target)));
    check(device->CreateRenderTargetView(target.Get(), nullptr, &view));
    const auto vertex = compile("vs", "vs_5_0");
    const auto pixel = compile("ps", "ps_5_0");
    ComPtr<ID3D11VertexShader> vs;
    ComPtr<ID3D11PixelShader> ps;
    check(device->CreateVertexShader(vertex->GetBufferPointer(), vertex->GetBufferSize(), nullptr, &vs));
    check(device->CreatePixelShader(pixel->GetBufferPointer(), pixel->GetBufferSize(), nullptr, &ps));
    D3D11_BUFFER_DESC buffer{};
    buffer.ByteWidth = 16;
    buffer.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
    ComPtr<ID3D11Buffer> source;
    check(device->CreateBuffer(&buffer, nullptr, &source));

    const D3D11_VIEWPORT viewport{0, 0, 1920, 1080, 0, 1};
    context->RSSetViewports(1, &viewport);
    context->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    context->VSSetShader(vs.Get(), nullptr, 0);
    context->PSSetShader(ps.Get(), nullptr, 0);
    context->PSSetConstantBuffers(0, 1, source.GetAddressOf());
    ShowWindow(window, SW_SHOWNORMAL);
    const auto deadline = GetTickCount64() + 240000;
    while (GetTickCount64() < deadline) {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) return;
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        const auto wait = MsgWaitForMultipleObjectsEx(1, &ready.handle, 250, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        if (wait == WAIT_TIMEOUT || wait == WAIT_OBJECT_0 + 1) continue;
        if (wait != WAIT_OBJECT_0 || log.size() >= maxRows) throw E_FAIL;

        Sample row{};
        row.id = static_cast<UINT>(log.size());
        const UINT constants[] = {row.id, 0, 0, 0};
        context->UpdateSubresource(source.Get(), 0, nullptr, constants, 0, 0);
        context->OMSetRenderTargets(1, view.GetAddressOf(), nullptr);
        context->Draw(3, 0);
        QueryPerformanceCounter(&row.before);
        row.presentHr = swap->Present(1, 0);
        QueryPerformanceCounter(&row.after);
        row.countHr = swap->GetLastPresentCount(&row.presentCount);
        // Statistics can lag, repeat or be unavailable. Join by present count,
        // never by the row where DXGI delivered the observation.
        row.statsHr = swap->GetFrameStatistics(&row.stats);
        log.push_back(row);
        check(row.presentHr);
    }
}

static bool save(FILE* file, const std::vector<Sample>& log) {
    LARGE_INTEGER hz{};
    QueryPerformanceFrequency(&hz);
    if (std::fputs("id,qpc_hz,before_qpc,after_qpc,present_hr,count_hr,present_count,"
                   "stats_hr,stats_present_count,present_refresh_count,sync_refresh_count,sync_qpc\n",
                   file) < 0) return false;
    for (const auto& row : log) {
        const auto& s = row.stats;
        if (std::fprintf(file, "%u,%lld,%lld,%lld,%ld,%ld,%u,%ld,%u,%u,%u,%lld\n",
            row.id, hz.QuadPart, row.before.QuadPart, row.after.QuadPart,
            row.presentHr, row.countHr, row.presentCount, row.statsHr, s.PresentCount,
            s.PresentRefreshCount, s.SyncRefreshCount, s.SyncQPCTime.QuadPart) < 0) return false;
    }
    return std::fflush(file) == 0;
}

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, PWSTR, int) {
    if (__argc > 2) return 2;
    if (!SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)) return 3;
    DEVMODEW mode{};
    mode.dmSize = sizeof(mode);
    if (!EnumDisplaySettingsW(nullptr, ENUM_CURRENT_SETTINGS, &mode) ||
        mode.dmPelsWidth < width || mode.dmPelsHeight < height ||
        (mode.dmDisplayFrequency != 59 && mode.dmDisplayFrequency != 60)) return 4;
    WNDCLASSW wc{};
    wc.hInstance = instance;
    wc.lpszClassName = title;
    wc.lpfnWndProc = windowProc;
    if (!RegisterClassW(&wc)) return 5;
    HWND window = CreateWindowExW(WS_EX_APPWINDOW, title, title, WS_POPUP, 0, 0, width, height,
                                  nullptr, nullptr, instance, nullptr);
    if (!window) return 6;
    FILE* file = nullptr;
    if (_wfopen_s(&file, __argc == 2 ? __wargv[1] : L"motion.csv", L"wx") != 0) {
        DestroyWindow(window);
        return 7;
    }
    std::vector<Sample> log;
    int result = 0;
    try {
        log.reserve(maxRows);
        present(window, log);
    } catch (HRESULT hr) {
        result = hr;
    } catch (...) {
        result = 8;
    }
    DestroyWindow(window);
    if (!save(file, log)) result = 9;
    if (std::fclose(file) != 0) result = 10;
    return result;
}
