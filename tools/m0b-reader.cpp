// Independent M0b and M2 check. No FFmpeg, audio device, sink or file writes.
// From an x64 VS Developer PowerShell, in a scratch directory:
// cl /nologo /std:c++17 /O2 /W4 /WX /EHsc "$repo\tools\m0b-reader.cpp"
// .\m0b-reader.exe "$directory"
// .\m0b-reader.exe "$syncDirectory" --replay   (or --replay-1800)
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <filesystem>
#include <string>

#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "mfplat.lib")
#pragma comment(lib, "mfreadwrite.lib")
#pragma comment(lib, "mfuuid.lib")
using Microsoft::WRL::ComPtr;
using std::filesystem::path;

static void check(HRESULT hr) {
    if (FAILED(hr)) throw hr;
}

// Offline decoding only. Borrow the NV12 luma plane and read the center of
// the 128 x 128 marker. Never hold a sample across the next ReadSample call.
static BYTE luma(IMFSample* sample) {
    ComPtr<IMFMediaBuffer> buffer;
    check(sample->GetBufferByIndex(0, &buffer));
    ComPtr<IMF2DBuffer2> plane;
    check(buffer.As(&plane));
    BYTE *row = nullptr, *base = nullptr;
    LONG pitch = 0;
    DWORD length = 0;
    check(plane->Lock2DSize(MF2DBuffer_LockFlags_Read, &row, &pitch, &base, &length));
    const auto start = reinterpret_cast<uintptr_t>(base);
    const auto first = reinterpret_cast<uintptr_t>(row);
    const auto offset = 64LL * pitch + 64;
    const bool valid = base && row && pitch >= 1920 && pitch <= 8192 &&
        first >= start && first - start < length &&
        static_cast<uintptr_t>(offset) < length - (first - start);
    const BYTE value = valid ? row[offset] : 0;
    check(plane->Unlock2D());
    if (!valid) throw E_UNEXPECTED;
    return value;
}

static bool video(const path& file, const std::wstring& name, bool replay) {
    std::printf("%ls NV12", name.c_str());
    ComPtr<IMFSourceReader> reader;
    check(MFCreateSourceReaderFromURL(file.c_str(), nullptr, &reader));
    constexpr DWORD stream = static_cast<DWORD>(MF_SOURCE_READER_FIRST_VIDEO_STREAM);
    check(reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_ALL_STREAMS), FALSE));
    check(reader->SetStreamSelection(stream, TRUE));
    ComPtr<IMFMediaType> type;
    check(MFCreateMediaType(&type));
    check(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    check(type->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12));
    check(reader->SetCurrentMediaType(stream, nullptr, type.Get()));
    bool ok = true;
    for (int second : replay ? std::array{1, 6, 11} : std::array{1, 16, 26}) {
        const LONGLONG marker = second * 10000000LL;
        PROPVARIANT start{};
        start.vt = VT_I8;
        start.hVal.QuadPart = marker - 1500000; // seek 150 ms early
        check(reader->SetCurrentPosition(GUID_NULL, start));
        LONGLONG dark = -1;
        bool found = false;
        for (int i = 0; i < 180; ++i) {
            ComPtr<IMFSample> sample;
            DWORD flags = 0;
            LONGLONG pts = 0;
            check(reader->ReadSample(stream, 0, nullptr, &flags, &pts, &sample));
            if (flags & ~(MF_SOURCE_READERF_STREAMTICK | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED))
                throw E_UNEXPECTED;
            if (i == 0 || (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED)) {
                ComPtr<IMFMediaType> format;
                check(reader->GetCurrentMediaType(stream, &format));
                UINT32 w = 0, h = 0;
                GUID subtype{};
                check(MFGetAttributeSize(format.Get(), MF_MT_FRAME_SIZE, &w, &h));
                check(format->GetGUID(MF_MT_SUBTYPE, &subtype));
                if (w != 1920 || (h != 1080 && h != 1088) || subtype != MFVideoFormat_NV12)
                    throw E_UNEXPECTED;
                if (h == 1088) { // AVC macroblock padding below the display area
                    MFVideoArea area{};
                    UINT32 size = 0;
                    check(format->GetBlob(MF_MT_MINIMUM_DISPLAY_APERTURE,
                        reinterpret_cast<BYTE*>(&area), sizeof area, &size));
                    if (size != sizeof area || area.Area.cx != 1920 || area.Area.cy != 1080 ||
                        area.OffsetX.value || area.OffsetY.value || area.OffsetX.fract ||
                        area.OffsetY.fract) throw E_UNEXPECTED;
                }
            }
            if (!sample || pts < start.hVal.QuadPart) continue;
            if (pts > marker + 500000) break;
            const BYTE y = luma(sample.Get());
            if (y <= 64) {
                dark = pts;
                continue;
            }
            found = y >= 200 && dark >= 0 && pts > dark && pts - dark <= 250000 &&
                pts >= marker - 500000;
            std::printf(" %ds=%+.3fms", second, (pts - marker) / 10000.0);
            break;
        }
        ok &= found;
    }
    std::puts(ok ? " PASS" : " FAIL");
    return ok;
}

// Correlate each channel with all three known tones, in 10 ms bins.
// Every bin spans an integer number of periods for all three frequencies.
constexpr int hz[] = {600, 1200, 2400};
constexpr int rate = 48000, binSize = 480;
struct Bin {
    double re[2][3]{}, im[2][3]{};
    void add(int n, const BYTE* frame) {
        short pcm[2];
        std::memcpy(pcm, frame, sizeof pcm);
        for (int f = 0; f < 3; ++f) {
            const double a = 6.283185307179586 * hz[f] * (n % binSize) / rate;
            for (int ch = 0; ch < 2; ++ch) {
                re[ch][f] += pcm[ch] * std::cos(a);
                im[ch][f] += pcm[ch] * std::sin(a);
            }
        }
    }
    double level(int ch, int f) const {
        return std::hypot(re[ch][f], im[ch][f]) / (16384 * binSize);
    }
};

// Seek before the pulse. Decode a fixed 500 ms window at original sample
// times so a delayed source cannot pass by resetting the first PCM PTS to 0.
static bool pulse(IMFSourceReader* reader, DWORD stream, int tones, int ms) {
    PROPVARIANT start{};
    start.vt = VT_I8;
    start.hVal.QuadPart = (ms - 250) * 10000LL;
    check(reader->SetCurrentPosition(GUID_NULL, start));
    Bin bins[50]{};
    bool complete = false;
    for (int i = 0; i < 1600; ++i) {
        ComPtr<IMFSample> sample;
        DWORD flags = 0, actual = 0;
        LONGLONG time = 0;
        check(reader->ReadSample(stream, 0, &actual, &flags, &time, &sample));
        if (actual != stream || (flags & ~MF_SOURCE_READERF_STREAMTICK) != 0 ||
            time < -10000000 || time > 310000000) throw E_UNEXPECTED;
        if (!sample) continue;
        const auto offset = std::llround((time - start.hVal.QuadPart) * 0.0048);
        if (offset >= 50 * binSize) {
            complete = true;
            break;
        }
        ComPtr<IMFMediaBuffer> buffer;
        check(sample->ConvertToContiguousBuffer(&buffer));
        BYTE* data = nullptr;
        DWORD size = 0, capacity = 0;
        check(buffer->Lock(&data, &capacity, &size));
        const bool valid = data && size && size <= capacity && size <= 262144 && size % 4 == 0;
        if (valid) {
            for (DWORD n = 0; n < size / 4; ++n) {
                const auto at = offset + n;
                if (at >= 0 && at < 50 * binSize)
                    bins[at / binSize].add(static_cast<int>(at), data + n * 4);
            }
        }
        check(buffer->Unlock());
        if (!valid) throw E_UNEXPECTED;
    }
    if (!complete) throw E_UNEXPECTED;
    bool ok = true;
    for (int ch = 0; ch < 2; ++ch) {
        double peaks[3]{}, other = 0;
        for (int f = 0; f < 3; ++f) {
            for (const auto& bin : bins)
                peaks[f] = std::max(peaks[f], bin.level(ch, f));
            if (!(tones & (1 << f))) other = std::max(other, peaks[f]);
        }
        for (int tone = 0; tone < 3; ++tone) {
            if (!(tones & (1 << tone))) continue;
            const double expected = peaks[tone];
            int first = 0;
            while (first < 50 && bins[first].level(ch, tone) < expected / 2) ++first;
            const int delta = first * 10 - 250;
            const double ratio = other / std::max(expected, 1e-9);
            std::printf(" %dms/ch%d/%dHz=%+dms,%.4f", ms, ch, hz[tone], delta, ratio);
            if (std::abs(delta) > 50 || expected < 0.01 || ratio > 0.1) ok = false;
        }
    }
    return ok;
}

static bool inspect(const path& file, const wchar_t* name, DWORD audioCount, DWORD index,
                    int tones, int count, int first) {
    std::printf("%ls expected_mask=%d", name, tones);
    ComPtr<IMFSourceReader> reader;
    check(MFCreateSourceReaderFromURL(file.c_str(), nullptr, &reader));
    // The Windows MP4 source can enumerate tracks in reverse mux order.
    // Inspect the first native type before choosing an index. Independently
    // require the decoded tones to match, even if the selection looks right.
    ComPtr<IMFMediaType> native;
    check(reader->GetNativeMediaType(0, 0, &native));
    GUID major{};
    check(native->GetGUID(MF_MT_MAJOR_TYPE, &major));
    const DWORD stream = major == MFMediaType_Video ? index + 1 : audioCount - 1 - index;
    BOOL selected = FALSE;
    check(reader->GetStreamSelection(stream, &selected));
    std::printf(" stream=%lu initially_selected=%d", stream, selected);
    // A mix has multiple tones. Require Windows to select it unaided.
    if ((tones & (tones - 1)) && !selected) {
        std::puts(" FAIL");
        return false;
    }
    check(reader->SetStreamSelection(static_cast<DWORD>(MF_SOURCE_READER_ALL_STREAMS), FALSE));
    check(reader->SetStreamSelection(stream, TRUE));
    ComPtr<IMFMediaType> type;
    check(MFCreateMediaType(&type));
    check(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Audio));
    check(type->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_PCM));
    check(reader->SetCurrentMediaType(stream, nullptr, type.Get()));
    ComPtr<IMFMediaType> pcm;
    check(reader->GetCurrentMediaType(stream, &pcm));
    if (MFGetAttributeUINT32(pcm.Get(), MF_MT_AUDIO_NUM_CHANNELS, 0) != 2 ||
        MFGetAttributeUINT32(pcm.Get(), MF_MT_AUDIO_SAMPLES_PER_SECOND, 0) != rate ||
        MFGetAttributeUINT32(pcm.Get(), MF_MT_AUDIO_BITS_PER_SAMPLE, 0) != 16 ||
        MFGetAttributeUINT32(pcm.Get(), MF_MT_AUDIO_BLOCK_ALIGNMENT, 0) != 4) throw E_UNEXPECTED;
    bool ok = true;
    for (int i = 0; i < count; ++i)
        ok &= pulse(reader.Get(), stream, tones, first + i * 5000);
    std::puts(ok ? " PASS" : " FAIL");
    return ok;
}

// Each M2 save is published under a unique generated name in its own test
// directory. Never guess which file to inspect after a stale or partial run.
static path fixture(const path& folder, const std::wstring& name, bool replay) {
    if (!replay) return folder / (L"Kerwham-M0b-" + name);
    path file;
    for (const auto& entry : std::filesystem::directory_iterator(folder / path(name).stem())) {
        if (!file.empty() || !entry.is_regular_file() || entry.is_symlink() ||
            entry.path().extension() != path(name).extension()) throw E_INVALIDARG;
        file = entry.path();
    }
    if (file.empty()) throw E_INVALIDARG;
    return file;
}

static bool verify(const path& folder, bool replay, bool realtime) {
    if (!folder.is_absolute() || GetDriveTypeW(folder.root_path().c_str()) != DRIVE_FIXED)
        throw E_INVALIDARG;
    bool ok = true;
    for (int slot = replay ? -1 : 0; slot < (replay ? 11 : 8); ++slot) {
        const bool includeDiscord = slot >= 8;
        const int mask = slot < 0 ? 7 : (includeDiscord ? slot - 3 : slot);
        const int mix = includeDiscord ? mask : (replay && (mask & 3) == 3 ? 3 : 0);
        const std::wstring name = slot < 0 ? L"warm.mp4" :
            (includeDiscord ? L"mix" : L"") + std::to_wstring(mask) + L".mp4";
        const auto file = fixture(folder, name, replay);
        ok &= video(file, name, replay);
        const DWORD tracks = (mask & 1) + ((mask >> 1) & 1) + ((mask >> 2) & 1) + (mix ? 1 : 0);
        DWORD index = 0;
        if (mix) ok &= inspect(file, name.c_str(), tracks, index++, mix, 3, 1000);
        for (int f = 0; f < 3; ++f) {
            if (mask & (1 << f))
                ok &= inspect(file, name.c_str(), tracks, index++, 1 << f, replay ? 3 : 6,
                              !replay && f == 2 ? 1120 : 1000);
        }
    }
    if (replay) {
        const wchar_t* labels[] = {L"Game.m4a", L"Microphone.m4a", L"Discord.m4a"};
        // First retained whole AU after the 15 s lower bound. The PCM
        // sources began 0, 3 and 6 ms after the common origin.
        const int cut = (realtime ? 1785 : 15) * rate;
        for (int f = 0; f < 3; ++f) {
            const int offset = ((144*f - cut) % 1024 + 1024) % 1024;
            const int first = 1000 - (offset + 24) / 48;
            ok &= inspect(fixture(folder, labels[f], true), labels[f], 1, 0, 1 << f, 3, first);
        }
        return ok;
    }
    const auto single = [&](const wchar_t* name, int tone, int count, int first) {
        return inspect(fixture(folder, name, false), name, 1, 0, 1 << tone, count, first);
    };
    // F9 origin is the first complete AU at/after 15 s. Subtract offsets
    // of 304, 896 and 512 samples respectively and round to the nearest ms.
    ok &= single(L"Game.m4a", 0, 3, 994);
    ok &= single(L"Microphone.m4a", 1, 3, 981);
    ok &= single(L"Discord.m4a", 2, 3, 1109);
    // Short retains five confirmed silent blocks before Discord's source.
    ok &= single(L"Short.m4a", 2, 2, 1107);
    ok &= single(L"Early.m4a", 0, 1, 250);
    return ok;
}

int wmain(int argc, wchar_t** argv) {
    const bool realtime = argc == 3 && !std::wcscmp(argv[2], L"--replay-1800");
    const bool replay = realtime || (argc == 3 && !std::wcscmp(argv[2], L"--replay"));
    if ((!replay && argc != 2) || FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) return 2;
    int result = 1;
    if (SUCCEEDED(MFStartup(MF_VERSION, MFSTARTUP_LITE))) {
        try {
            if (verify(argv[1], replay, realtime)) result = 0;
        } catch (HRESULT hr) {
            std::printf(" MF error 0x%08lX\n", static_cast<unsigned long>(hr));
        } catch (...) {
            std::puts(" Invalid fixture or allocation failure.");
        }
        if (FAILED(MFShutdown())) result = 1;
    }
    CoUninitialize();
    return result;
}
