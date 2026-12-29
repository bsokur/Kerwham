#pragma once
#include "avc_config.h"
#include "avc_headers.h"

namespace kw {
using Microsoft::WRL::ComPtr;

// One encode in flight. The previous reconstructed picture remains readable
// while the current one is written into the other slice of the same array.
struct Compact {
    // The fixed SPS, rate control and reference strategy form one profile.
    // Limit the path to the integrated Radeon validated for this workload.
    static constexpr bool supports(UINT vendor, UINT chip, UINT w, UINT h, UINT fps, UINT mbps) noexcept {
        return vendor == 0x1002 && chip == 0x1638 && w == 1920 && h == 1080 && fps == 60 && mbps == 10;
    }

    Settings settings;
    ComPtr<ID3D12CommandQueue> queue;
    ComPtr<ID3D12CommandAllocator> allocator;
    ComPtr<ID3D12VideoEncodeCommandList2> commands;
    ComPtr<ID3D12Resource> pictures, bitstream, metadata, result;
    static constexpr UINT capacity = 4u << 20;
    UINT previous = 1, number = 0, refresh = 0;
    bool draining = false;
    int64_t time = -1;
    // The containing Display retains all input AVFrames until this
    // destructor finishes. One signal protects every shared resource.
    ComPtr<ID3D12Fence> completion;
    UINT64 target = 0;
    bool refreshPending = false;
    ~Compact() noexcept {
        // Cancellation can abandon a frame between submit and poll.
        // Never reset/release the allocator, input, or output early.
        if (completion && completion->GetCompletedValue() < target) {
            if (FAILED(completion->SetEventOnCompletion(target, nullptr))) {
                while (completion->GetCompletedValue() < target) Sleep(1);
            }
        }
    }
    std::unique_ptr<uint8_t[]> bytes;

    HRESULT open(ID3D12Device* gpu) noexcept {
        auto hr = settings.open(gpu);
        if (FAILED(hr)) return hr;
        if (!(settings.support & D3D12_VIDEO_ENCODER_SUPPORT_FLAG_RECONSTRUCTED_FRAMES_REQUIRE_TEXTURE_ARRAYS))
            return DXGI_ERROR_UNSUPPORTED;
        D3D12_COMMAND_QUEUE_DESC q{};
        q.Type = D3D12_COMMAND_LIST_TYPE_VIDEO_ENCODE;
        hr = gpu->CreateCommandQueue(&q, IID_PPV_ARGS(&queue));
        if (FAILED(hr)) return hr;
        hr = gpu->CreateCommandAllocator(q.Type, IID_PPV_ARGS(&allocator));
        if (FAILED(hr)) return hr;
        hr = gpu->CreateCommandList(0, q.Type, allocator.Get(), nullptr, IID_PPV_ARGS(&commands));
        if (FAILED(hr)) return hr;
        hr = commands->Close();
        if (FAILED(hr)) return hr;

        D3D12_HEAP_PROPERTIES local{D3D12_HEAP_TYPE_DEFAULT, D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
            D3D12_MEMORY_POOL_UNKNOWN, 1, 1};
        D3D12_RESOURCE_DESC texture{};
        texture.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
        texture.Width = 1920;
        texture.Height = 1088; // Whole macroblocks. The SPS crops eight luma rows.
        texture.DepthOrArraySize = 2;
        texture.MipLevels = 1;
        texture.Format = DXGI_FORMAT_NV12;
        texture.SampleDesc.Count = 1;
        texture.Flags = D3D12_RESOURCE_FLAG_VIDEO_ENCODE_REFERENCE_ONLY | D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
        hr = gpu->CreateCommittedResource(&local, D3D12_HEAP_FLAG_NONE, &texture,
            D3D12_RESOURCE_STATE_COMMON, nullptr, IID_PPV_ARGS(&pictures));
        if (FAILED(hr)) return hr;
        // Custom CPU-readable heap properties allow VIDEO_ENCODE_WRITE
        // transitions. Only metadata and compressed bytes are ever mapped.
        auto readback = gpu->GetCustomHeapProperties(0, D3D12_HEAP_TYPE_READBACK);
        auto buffer = [&](ComPtr<ID3D12Resource>& target, UINT size, D3D12_HEAP_PROPERTIES& heap) {
            D3D12_RESOURCE_DESC desc{};
            desc.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER;
            desc.Width = size;
            desc.Height = desc.DepthOrArraySize = desc.MipLevels = 1;
            desc.SampleDesc.Count = 1;
            desc.Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR;
            return gpu->CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc,
                D3D12_RESOURCE_STATE_COMMON, nullptr, IID_PPV_ARGS(&target));
        };
        hr = buffer(bitstream, capacity, readback);
        if (FAILED(hr)) return hr;
        const auto size = settings.resources.MaxEncoderOutputMetadataBufferSize;
        if (size > 65536) return E_INVALIDARG;
        hr = buffer(metadata, size, local);
        if (FAILED(hr)) return hr;
        hr = buffer(result, 65536, readback);
        if (FAILED(hr)) return hr;
        bytes.reset(new(std::nothrow) uint8_t[capacity]);
        return bytes ? S_OK : E_OUTOFMEMORY;
    }

    HRESULT record(ID3D12Resource* input, bool idr) noexcept {
        // Poll retired the previous encode before this allocator reset.
        auto hr = allocator->Reset();
        if (FAILED(hr)) return hr;
        hr = commands->Reset(allocator.Get());
        if (FAILED(hr)) return hr;
        const UINT dst = previous ^ 1u;
        UINT index = 0;
        ID3D12Resource* reference = pictures.Get();
        D3D12_VIDEO_ENCODER_ENCODEFRAME_INPUT_ARGUMENTS in{};
        D3D12_VIDEO_ENCODER_ENCODEFRAME_OUTPUT_ARGUMENTS out{};
        D3D12_VIDEO_ENCODER_PICTURE_CONTROL_CODEC_DATA_H264 frame{};
        D3D12_VIDEO_ENCODER_REFERENCE_PICTURE_DESCRIPTOR_H264 prior{};
        in.SequenceControlDesc = settings.sequence;
        in.pInputFrame = input;
        auto& control = in.PictureControlDesc;
        control.Flags = D3D12_VIDEO_ENCODER_PICTURE_CONTROL_FLAG_USED_AS_REFERENCE_PICTURE;
        control.PictureControlCodecData.DataSize = sizeof(frame);
        control.PictureControlCodecData.pH264PicData = &frame;
        if (idr) {
            number = 0;
            refresh = (refresh + 1) & 65535;
            frame.FrameType = D3D12_VIDEO_ENCODER_FRAME_TYPE_H264_IDR_FRAME;
            frame.idr_pic_id = refresh;
        } else {
            frame.FrameType = D3D12_VIDEO_ENCODER_FRAME_TYPE_H264_P_FRAME;
            frame.FrameDecodingOrderNumber = number;
            frame.PictureOrderCountNumber = number * 2;
            prior.FrameDecodingOrderNumber = number - 1;
            prior.PictureOrderCountNumber = (number - 1) * 2;
            frame.List0ReferenceFramesCount = 1;
            frame.pList0ReferenceFrames = &index;
            frame.ReferenceFramesReconPictureDescriptorsCount = 1;
            frame.pReferenceFramesReconPictureDescriptors = &prior;
            control.ReferenceFrames = {1, &reference, &previous};
        }
        out.Bitstream.pBuffer = bitstream.Get();
        out.ReconstructedPicture = {pictures.Get(), dst};
        out.EncoderOutputMetadata.pBuffer = metadata.Get();

        auto barrier = [](ID3D12Resource* r, D3D12_RESOURCE_STATES from,
                           D3D12_RESOURCE_STATES to, UINT sub = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES) {
            D3D12_RESOURCE_BARRIER b{};
            b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
            b.Transition = {r, sub, from, to};
            return b;
        };
        constexpr auto common = D3D12_RESOURCE_STATE_COMMON;
        constexpr auto read = D3D12_RESOURCE_STATE_VIDEO_ENCODE_READ;
        constexpr auto write = D3D12_RESOURCE_STATE_VIDEO_ENCODE_WRITE;
        // Batch independent transitions at each operation boundary. Only
        // the metadata changes state between the encode and resolve.
        D3D12_RESOURCE_BARRIER transitions[8] = {
            barrier(input, common, read),
            barrier(bitstream.Get(), common, write),
            barrier(metadata.Get(), common, write),
            barrier(result.Get(), common, write)
        };
        // Two array slices, both luma (0,1) and chroma (2,3).
        for (UINT s = 0; s < 4; ++s)
            transitions[4 + s] = barrier(pictures.Get(), common, (s % 2 == dst) ? write : read, s);
        commands->ResourceBarrier(8, transitions);
        commands->EncodeFrame(settings.encoder.Get(), settings.heap.Get(), &in, &out);
        const auto resolveInput = barrier(metadata.Get(), write, read);
        commands->ResourceBarrier(1, &resolveInput);
        D3D12_VIDEO_ENCODER_RESOLVE_METADATA_INPUT_ARGUMENTS resolve{
            D3D12_VIDEO_ENCODER_CODEC_H264, settings.profile, DXGI_FORMAT_NV12,
            settings.resolution, {metadata.Get(), 0}};
        D3D12_VIDEO_ENCODER_RESOLVE_METADATA_OUTPUT_ARGUMENTS resolved{{result.Get(), 0}};
        commands->ResolveEncoderOutputMetadata(&resolve, &resolved);
        // Resolve left the metadata readable. Restore all other resources
        // from the exact states used above, including both NV12 planes.
        transitions[2] = resolveInput;
        for (auto& b : transitions) {
            b.Transition.StateBefore = b.Transition.StateAfter;
            b.Transition.StateAfter = common;
        }
        commands->ResourceBarrier(8, transitions);
        previous = dst;
        ++number;
        return commands->Close();
    }

    static HRESULT copy(ID3D12Resource* from, void* dst, size_t size) noexcept {
        D3D12_RANGE range{0, size}, written{};
        void* data = nullptr;
        auto hr = from->Map(0, &range, &data);
        if (FAILED(hr)) return hr;
        memcpy(dst, data, size);
        from->Unmap(0, &written);
        return S_OK;
    }
    HRESULT submit(AVD3D12VAFrame* input, int64_t pts, bool force) noexcept {
        if (draining || completion || pts < 0) return E_UNEXPECTED;
        // Rust requests the first IDR and each whole-second crossing.
        // The frame-count bound also keeps frame_num within its six bits.
        const bool idr = force || !number || number == 60;
        auto hr = record(input->texture, idr);
        if (FAILED(hr)) return hr;
        auto& sync = input->sync_ctx;
        // D3D11 already signalled the converted input. The GPU must
        // finish the encode before the slot or allocator can be reused.
        hr = queue->Wait(sync.fence, sync.fence_value);
        if (FAILED(hr)) return hr;
        ID3D12CommandList* list = commands.Get();
        queue->ExecuteCommandLists(1, &list);
        hr = queue->Signal(sync.fence, ++sync.fence_value);
        if (FAILED(hr)) {
            // Execute already borrowed all of the command resources. Keep
            // them alive until a completion signal or device removal.
            while (sync.fence->GetCompletedValue() != UINT64_MAX &&
                   FAILED(queue->Signal(sync.fence, sync.fence_value))) Sleep(1);
            while (sync.fence->GetCompletedValue() < sync.fence_value) Sleep(1);
            return hr;
        }
        completion = sync.fence;
        target = sync.fence_value;
        refreshPending = idr;
        time = pts;
        return S_OK;
    }

    int poll(const uint8_t** data, uint32_t* sizeOut, int64_t* pts, int64_t* dts) noexcept {
        if (!completion) return draining ? 2 : 0;
        const auto done = completion->GetCompletedValue();
        if (done < target) return 0;
        if (done != target) return DXGI_ERROR_DEVICE_REMOVED;
        completion.Reset();
        const bool idr = refreshPending;
        D3D12_VIDEO_ENCODER_OUTPUT_METADATA info{};
        auto hr = copy(result.Get(), &info, sizeof(info));
        if (FAILED(hr)) return hr;
        constexpr auto headers = kw::main_1080p60();
        const size_t prefix = idr ? headers.size() : 0;
        const auto size = info.EncodedBitstreamWrittenBytesCount;
        if (info.EncodeErrorFlags || info.WrittenSubregionsCount != 1 ||
            size == 0 || size > capacity - prefix) return E_FAIL;
        if (idr) memcpy(bytes.get(), headers.data(), prefix);
        hr = copy(bitstream.Get(), bytes.get() + prefix, size);
        if (FAILED(hr)) return hr;
        *data = bytes.get();
        *sizeOut = static_cast<UINT>(size + prefix);
        *pts = *dts = time;
        return 1;
    }
};

static_assert(Compact::supports(0x1002, 0x1638, 1920, 1080, 60, 10));
static_assert(!Compact::supports(0x1002, 0x73df, 1920, 1080, 60, 10));
static_assert(!Compact::supports(0x1002, 0x1638, 2560, 1440, 60, 10));
static_assert(!Compact::supports(0x1002, 0x1638, 1920, 1080, 30, 10));
static_assert(!Compact::supports(0x1002, 0x1638, 1920, 1080, 60, 15));
}
