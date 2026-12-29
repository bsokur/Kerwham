// Hardware AVC on the same physical adapter as WGC. Three NV12 resources,
// each shared by D3D11 and D3D12 on that adapter. Only compressed bytes
// cross the C ABI. No heap shared across adapters and no CPU pixel maps.
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <d3d11_4.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <memory>
#include <new>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <libavutil/hwcontext_d3d12va.h>
extern "C" {
#include <libavcodec/avcodec.h>
#include <libavutil/hwcontext.h>
#include <libavutil/opt.h>
}
#include "encoder/compact.h"

using Microsoft::WRL::ComPtr;
namespace {
constexpr uint32_t slots = 3;
constexpr int ticks = 10000000;
struct SharedHandle {
    HANDLE value{};
    ~SharedHandle() { if (value) CloseHandle(value); }
};
struct Slot {
    AVFrame *frame{};
    ComPtr<ID3D11Texture2D> image;
    ComPtr<ID3D11Fence> ready;
    ~Slot() { av_frame_free(&frame); }
    AVD3D12VAFrame *descriptor() const {
        return reinterpret_cast<AVD3D12VAFrame*>(frame->data[0]);
    }
    bool available() const {
        // FFmpeg 9.1 retains its input and uses this same fence for the
        // video queue. Both CPU ownership and GPU completion are required.
        return av_frame_is_writable(frame) &&
            ready->GetCompletedValue() == descriptor()->sync_ctx.fence_value;
    }
    int open(ID3D11Device5 *device, ID3D12Device *gpu, AVBufferRef *pool) {
        if (!(frame = av_frame_alloc())) return -1;
        int rc = av_hwframe_get_buffer(pool, frame, 0);
        if (rc < 0) return rc;
        auto *surface = descriptor();
        if (!surface || !surface->texture || surface->subresource_index ||
            surface->flags != AV_D3D12VA_FRAME_FLAG_NONE || !av_frame_is_writable(frame)) return -2;
        SharedHandle texture, fence;
        auto hr = gpu->CreateSharedHandle(surface->texture, nullptr, GENERIC_ALL, nullptr, &texture.value);
        if (FAILED(hr)) return hr;
        hr = device->OpenSharedResource1(texture.value, IID_PPV_ARGS(&image));
        if (FAILED(hr)) return hr;
        D3D11_TEXTURE2D_DESC desc{};
        image->GetDesc(&desc);
        if (desc.Format != DXGI_FORMAT_NV12 || desc.ArraySize != 1 || desc.MipLevels != 1 ||
            desc.Width != static_cast<UINT>(frame->width) || desc.Height != static_cast<UINT>(frame->height) ||
            !(desc.BindFlags & D3D11_BIND_RENDER_TARGET)) return -3;
        // FFmpeg owns this frame and its event. Replace its initially private,
        // unused fence with an equally owned, shareable one before first use.
        ComPtr<ID3D12Fence> shared;
        hr = gpu->CreateFence(0, D3D12_FENCE_FLAG_SHARED, IID_PPV_ARGS(&shared));
        if (FAILED(hr)) return hr;
        hr = gpu->CreateSharedHandle(shared.Get(), nullptr, GENERIC_ALL, nullptr, &fence.value);
        if (FAILED(hr)) return hr;
        hr = device->OpenSharedFence(fence.value, IID_PPV_ARGS(&ready));
        if (FAILED(hr)) return hr;
        if (!surface->sync_ctx.fence || surface->sync_ctx.fence_value) return -4;
        surface->sync_ctx.fence->Release();
        surface->sync_ctx.fence = shared.Detach();
        return 0;
    }
};

struct Display {
    ComPtr<ID3D11DeviceContext4> context;
    AVBufferRef *hw{};
    AVBufferRef *frames{};
    AVCodecContext *codec{};
    AVPacket *packet{};
    Slot inputs[slots];
    std::unique_ptr<kw::Compact> compact;
    ~Display() {
        compact.reset();
        av_packet_free(&packet);
        avcodec_free_context(&codec);
        av_buffer_unref(&frames);
        av_buffer_unref(&hw);
    }
    int open(ID3D11Device *capture, uint32_t w, uint32_t h, uint32_t fps, uint32_t mbps) {
        if (avcodec_version() != LIBAVCODEC_VERSION_INT || avutil_version() != LIBAVUTIL_VERSION_INT ||
            strcmp(av_version_info(), "9.1-full_build-www.gyan.dev") != 0) return -5;
        ComPtr<ID3D11Device5> device;
        auto hr = capture->QueryInterface(IID_PPV_ARGS(&device));
        if (FAILED(hr)) return hr;
        ComPtr<ID3D11DeviceContext> immediate;
        capture->GetImmediateContext(&immediate);
        hr = immediate.As(&context);
        if (FAILED(hr)) return hr;
        ComPtr<IDXGIDevice> dxgi;
        hr = capture->QueryInterface(IID_PPV_ARGS(&dxgi));
        if (FAILED(hr)) return hr;
        ComPtr<IDXGIAdapter> adapter;
        hr = dxgi->GetAdapter(&adapter);
        if (FAILED(hr)) return hr;
        DXGI_ADAPTER_DESC desc{};
        hr = adapter->GetDesc(&desc);
        if (FAILED(hr)) return hr;
        const auto *implementation = avcodec_find_encoder_by_name("h264_d3d12va");
        if (!implementation || implementation->id != AV_CODEC_ID_H264) return -6;
        hw = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_D3D12VA);
        if (!hw) return -7;
        auto *owner = reinterpret_cast<AVHWDeviceContext*>(hw->data);
        auto *d = static_cast<AVD3D12VADeviceContext*>(owner->hwctx);
        // With a supplied device, FFmpeg 9.1 uninitializes the video interface
        // but skips its device_create callback that installs device_free.
        // Tie our CreateDevice reference to the last hardware context ref.
        owner->free = [](AVHWDeviceContext *ctx) {
            auto& device = static_cast<AVD3D12VADeviceContext*>(ctx->hwctx)->device;
            if (device) device->Release();
            device = nullptr;
        };
        hr = D3D12CreateDevice(adapter.Get(), D3D_FEATURE_LEVEL_11_0, IID_PPV_ARGS(&d->device));
        if (FAILED(hr)) return hr;
        const auto id = d->device->GetAdapterLuid();
        if (id.HighPart != desc.AdapterLuid.HighPart || id.LowPart != desc.AdapterLuid.LowPart) return -8;
        int rc = av_hwdevice_ctx_init(hw);
        if (rc < 0) return rc;
        frames = av_hwframe_ctx_alloc(hw);
        if (!frames) return -9;
        auto *pool = reinterpret_cast<AVHWFramesContext*>(frames->data);
        pool->format = AV_PIX_FMT_D3D12;
        pool->sw_format = AV_PIX_FMT_NV12;
        pool->width = static_cast<int>(w);
        pool->height = static_cast<int>(h);
        auto *native = static_cast<AVD3D12VAFramesContext*>(pool->hwctx);
        native->heap_flags = D3D12_HEAP_FLAG_SHARED;
        native->resource_flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS;
        if ((rc = av_hwframe_ctx_init(frames)) < 0) return rc;
        for (auto& slot : inputs) {
            if ((rc = slot.open(device.Get(), d->device, frames)) < 0) return rc;
        }
        if (kw::Compact::supports(desc.VendorId, desc.DeviceId, w, h, fps, mbps)) {
            compact.reset(new(std::nothrow) kw::Compact);
            if (!compact) return E_OUTOFMEMORY;
            hr = compact->open(d->device);
            if (SUCCEEDED(hr)) {
                fprintf(stderr, "Hardware H.264 D3D12 %ux%u %u fps, %u Mb/s, two slices, LUID %08lx:%08lx\n",
                        w, h, fps, mbps, static_cast<unsigned long>(id.HighPart), id.LowPart);
                return 0;
            }
            // Only capability rejection before the first frame may select
            // the existing hardware encoder on this same adapter.
            if (hr != DXGI_ERROR_UNSUPPORTED && hr != E_NOINTERFACE) return hr;
            compact.reset();
            fprintf(stderr, "Two-slice encoding unsupported, using h264_d3d12va\n");
        }
        codec = avcodec_alloc_context3(implementation);
        packet = av_packet_alloc();
        if (!packet || !codec || !(codec->hw_frames_ctx = av_buffer_ref(frames))) return -10;
        codec->width = static_cast<int>(w);
        codec->height = static_cast<int>(h);
        codec->pix_fmt = AV_PIX_FMT_D3D12;
        codec->sw_pix_fmt = AV_PIX_FMT_NV12;
        codec->profile = AV_PROFILE_H264_MAIN;
        codec->time_base = {1, ticks};
        codec->framerate = {static_cast<int>(fps), 1};
        codec->sample_aspect_ratio = {1, 1};
        codec->bit_rate = static_cast<int64_t>(mbps) * 1000000;
        codec->rc_max_rate = codec->bit_rate;
        codec->rc_buffer_size = static_cast<int>(codec->bit_rate);
        codec->gop_size = static_cast<int>(fps);
        codec->max_b_frames = 0;
        codec->color_range = AVCOL_RANGE_MPEG;
        codec->color_primaries = AVCOL_PRI_BT709;
        codec->colorspace = AVCOL_SPC_BT709;
        codec->color_trc = AVCOL_TRC_BT709;
        codec->thread_count = 1;
        if ((rc = av_opt_set_int(codec->priv_data, "async_depth", 1, 0)) < 0) return rc;
        if ((rc = avcodec_open2(codec, implementation, nullptr)) < 0) return rc;
        if (codec->has_b_frames || codec->max_b_frames || codec->pix_fmt != AV_PIX_FMT_D3D12 ||
            codec->sw_pix_fmt != AV_PIX_FMT_NV12 || codec->profile != AV_PROFILE_H264_MAIN ||
            codec->width != pool->width || codec->height != pool->height ||
            codec->framerate.num != static_cast<int>(fps) || codec->framerate.den != 1 ||
            codec->bit_rate != static_cast<int64_t>(mbps) * 1000000 || codec->gop_size != static_cast<int>(fps) ||
            codec->color_range != AVCOL_RANGE_MPEG || codec->color_primaries != AVCOL_PRI_BT709 ||
            codec->colorspace != AVCOL_SPC_BT709 || codec->color_trc != AVCOL_TRC_BT709 ||
            codec->time_base.num != 1 || codec->time_base.den != ticks) return -11;
        fprintf(stderr, "Hardware H.264 D3D12 %ux%u %u fps, %u Mb/s, LUID %08lx:%08lx\n",
                w, h, fps, mbps, static_cast<unsigned long>(id.HighPart), id.LowPart);
        return 0;
    }
};
}

extern "C" int kw_display_open(ID3D11Device *device, uint32_t w, uint32_t h,
        uint32_t fps, uint32_t mbps, Display **out) noexcept {
    std::unique_ptr<Display> encoder(new(std::nothrow) Display);
    if (!encoder) return -12;
    int rc = encoder->open(device, w, h, fps, mbps);
    if (rc < 0) { fprintf(stderr, "Open display GPU failed %d\n",rc); return rc; }
    *out = encoder.release();
    return 0;
}

// The live pump may convert into another available slot while the
// previous encode runs, but must poll its sole output before submission.
extern "C" int kw_display_pending(Display *e) noexcept {
    return e->compact && e->compact->completion ? 1 : 0;
}

// requested == slots selects any free input. A heartbeat must reacquire
// its own slot and pass the identical ownership and fence checks.
extern "C" int kw_display_acquire(Display *e, uint32_t requested,
        uint32_t *index, ID3D11Texture2D **image) noexcept {
    if (e->compact && e->compact->draining) return 0;
    for (uint32_t i = 0; i < slots; ++i) {
        if (requested != slots && requested != i) continue;
        auto& slot = e->inputs[i];
        if (slot.ready->GetCompletedValue() == UINT64_MAX) return -13;
        if (!slot.available()) continue;
        *index = i;
        *image = slot.image.Get();
        (*image)->AddRef();
        return 1;
    }
    return 0;
}

extern "C" int kw_display_submit(Display *e, uint32_t index, int64_t pts, int idr) noexcept {
    if (index >= slots) return -14;
    if (e->compact && (e->compact->completion || e->compact->draining)) return E_UNEXPECTED;
    auto& slot = e->inputs[index];
    if (!slot.available()) return -15;
    auto& sync = slot.descriptor()->sync_ctx;
    if (sync.fence_value >= UINT64_MAX - 2) return -16;
    // Publish the D3D11 video processor writes before the encoder queues the
    // D3D12 wait. Its completion signal advances the same per-slot timeline.
    auto hr = e->context->Signal(slot.ready.Get(), sync.fence_value + 1);
    if (FAILED(hr)) return hr;
    ++sync.fence_value;
    e->context->Flush();
    if (e->compact) return e->compact->submit(slot.descriptor(), pts, idr != 0);
    slot.frame->pts = pts;
    slot.frame->duration = (ticks + e->codec->framerate.num/2) / e->codec->framerate.num;
    slot.frame->pict_type = idr ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
    return avcodec_send_frame(e->codec, slot.frame);
}

extern "C" int kw_display_poll(Display *e, const uint8_t **data, uint32_t *size,
        int64_t *pts, int64_t *dts) noexcept {
    if (e->compact) return e->compact->poll(data, size, pts, dts);
    av_packet_unref(e->packet);
    int rc = avcodec_receive_packet(e->codec, e->packet);
    if (rc == AVERROR(EAGAIN)) return 0;
    if (rc == AVERROR_EOF) return 2;
    if (rc < 0) return rc;
    if (e->packet->size <= 0 || (e->packet->flags & AV_PKT_FLAG_CORRUPT)) return -17;
    *data = e->packet->data;
    *size = static_cast<uint32_t>(e->packet->size);
    *pts = e->packet->pts;
    *dts = e->packet->dts;
    return 1;
}

extern "C" int kw_display_drain(Display *e) noexcept {
    if (e->compact) {
        e->compact->draining = true;
        return 0;
    }
    return avcodec_send_frame(e->codec, nullptr);
}

extern "C" void kw_display_close(Display *e) noexcept { delete e; }
