#pragma once
#include <windows.h>
#include <d3d12.h>
#include <d3d12video.h>
#include <wrl/client.h>

namespace kw {
struct Settings final {
    // Descriptors point within this instance. Keep it on its original owner.
    Settings() = default;
    Settings(const Settings&) = delete;
    Settings& operator=(const Settings&) = delete;

    D3D12_VIDEO_ENCODER_PROFILE_H264 mainProfile = D3D12_VIDEO_ENCODER_PROFILE_H264_MAIN;
    D3D12_VIDEO_ENCODER_LEVELS_H264 avcLevel = D3D12_VIDEO_ENCODER_LEVELS_H264_42;
    D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264 h264{
        D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_FLAG_ENABLE_CABAC_ENCODING,
        D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_DIRECT_MODES_DISABLED,
        D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION_H264_SLICES_DEBLOCKING_MODE_0_ALL_LUMA_CHROMA_SLICE_BLOCK_EDGES_ALWAYS_FILTERED};
    D3D12_VIDEO_ENCODER_SEQUENCE_GOP_STRUCTURE_H264 gop{60, 1, 2, 2, 3};
    D3D12_VIDEO_ENCODER_RATE_CONTROL_CBR bitrate{0, 0, 0, 0, 10000000, 10000000, 7500000};
    D3D12_VIDEO_ENCODER_PICTURE_RESOLUTION_DESC resolution{1920, 1080};

    D3D12_VIDEO_ENCODER_PROFILE_DESC profile{sizeof(mainProfile), {&mainProfile}};
    D3D12_VIDEO_ENCODER_LEVEL_SETTING level{sizeof(avcLevel), {&avcLevel}};
    D3D12_VIDEO_ENCODER_CODEC_CONFIGURATION config{sizeof(h264), {&h264}};
    D3D12_VIDEO_ENCODER_SEQUENCE_CONTROL_DESC sequence{};
    D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOURCE_REQUIREMENTS resources{};
    D3D12_VIDEO_ENCODER_SUPPORT_FLAGS support{};
    D3D12_VIDEO_ENCODER_VALIDATION_FLAGS validation{};
    D3D12_FEATURE_DATA_VIDEO_ENCODER_RESOLUTION_SUPPORT_LIMITS limits{};
    D3D12_VIDEO_ENCODER_PROFILE_H264 suggestedProfile{};
    D3D12_VIDEO_ENCODER_LEVELS_H264 suggestedLevel{};
    Microsoft::WRL::ComPtr<ID3D12VideoEncoder> encoder;
    Microsoft::WRL::ComPtr<ID3D12VideoEncoderHeap> heap;

    HRESULT open(ID3D12Device* device) noexcept {
        if (!device || encoder || heap) return E_INVALIDARG;
        Microsoft::WRL::ComPtr<ID3D12VideoDevice3> video;
        HRESULT hr = device->QueryInterface(IID_PPV_ARGS(&video));
        if (FAILED(hr)) return hr;
        constexpr auto codec = D3D12_VIDEO_ENCODER_CODEC_H264;
        constexpr auto format = DXGI_FORMAT_NV12;
        D3D12_VIDEO_ENCODER_LEVELS_H264 lowest{}, highest{};
        D3D12_FEATURE_DATA_VIDEO_ENCODER_PROFILE_LEVEL levels{
            0, codec, profile, FALSE, {sizeof(lowest), {&lowest}}, {sizeof(highest), {&highest}}};
        hr = video->CheckFeatureSupport(D3D12_FEATURE_VIDEO_ENCODER_PROFILE_LEVEL, &levels, sizeof(levels));
        if (FAILED(hr)) return hr;
        if (!levels.IsSupported || avcLevel < lowest || avcLevel > highest) return DXGI_ERROR_UNSUPPORTED;
        sequence.PictureTargetResolution = resolution;
        sequence.CodecGopSequence = {sizeof(gop), {&gop}};
        sequence.SelectedLayoutMode = D3D12_VIDEO_ENCODER_FRAME_SUBREGION_LAYOUT_MODE_FULL_FRAME;
        auto& rate = sequence.RateControl;
        rate.Mode = D3D12_VIDEO_ENCODER_RATE_CONTROL_MODE_CBR;
        rate.TargetFrameRate = {60, 1};
        rate.Flags = D3D12_VIDEO_ENCODER_RATE_CONTROL_FLAG_ENABLE_VBV_SIZES;
        rate.ConfigParams.DataSize = sizeof(bitrate);
        rate.ConfigParams.pConfiguration_CBR = &bitrate;

        D3D12_FEATURE_DATA_VIDEO_ENCODER_SUPPORT check{};
        check.Codec = codec;
        check.InputFormat = format;
        check.CodecConfiguration = config;
        check.CodecGopSequence = sequence.CodecGopSequence;
        check.RateControl = rate;
        check.SubregionFrameEncoding = sequence.SelectedLayoutMode;
        check.ResolutionsListCount = 1;
        check.pResolutionList = &resolution;
        check.MaxReferenceFramesInDPB = 1;
        check.SuggestedProfile = {sizeof(suggestedProfile), {&suggestedProfile}};
        check.SuggestedLevel = {sizeof(suggestedLevel), {&suggestedLevel}};
        check.pResolutionDependentSupport = &limits;
        hr = video->CheckFeatureSupport(D3D12_FEATURE_VIDEO_ENCODER_SUPPORT, &check, sizeof(check));
        support = check.SupportFlags;
        validation = check.ValidationFlags;
        if (FAILED(hr)) return hr;
        if (validation || !(support & D3D12_VIDEO_ENCODER_SUPPORT_FLAG_GENERAL_SUPPORT_OK))
            return DXGI_ERROR_UNSUPPORTED;
        resources.Codec = codec;
        resources.Profile = profile;
        resources.InputFormat = format;
        resources.PictureTargetResolution = resolution;
        hr = video->CheckFeatureSupport(D3D12_FEATURE_VIDEO_ENCODER_RESOURCE_REQUIREMENTS, &resources, sizeof(resources));
        if (FAILED(hr)) return hr;
        if (!resources.IsSupported || !resources.MaxEncoderOutputMetadataBufferSize)
            return DXGI_ERROR_UNSUPPORTED;
        D3D12_VIDEO_ENCODER_DESC enc{0,D3D12_VIDEO_ENCODER_FLAG_NONE,codec,profile,format,config,
            D3D12_VIDEO_ENCODER_MOTION_ESTIMATION_PRECISION_MODE_MAXIMUM};
        hr = video->CreateVideoEncoder(&enc, IID_PPV_ARGS(&encoder));
        if (FAILED(hr)) return hr;
        D3D12_VIDEO_ENCODER_HEAP_DESC desc{};
        desc.EncodeCodec = codec;
        desc.EncodeProfile = profile;
        desc.EncodeLevel = level;
        desc.ResolutionsListCount = 1;
        desc.pResolutionList = &resolution;
        return video->CreateVideoEncoderHeap(&desc, IID_PPV_ARGS(&heap));
    }
};
}
