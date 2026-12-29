#pragma once
#include <array>
#include <cstddef>
#include <cstdint>

namespace kw {
// Fixed H.264 Main, 1920x1080p60, 10 Mb/s, 60 pictures per GOP,
// one short-term reference, no B pictures. Headers precede each IDR.
constexpr auto main_1080p60() noexcept {
    struct Writer {
        std::array<std::uint8_t, 41> out{};
        std::size_t used = 0;
        unsigned byte = 0, bits = 0, zeros = 0;

        constexpr void nal(unsigned type) noexcept {
            for (unsigned i = 0; i < 3; ++i) out[used++] = 0;
            out[used++] = 1;
            out[used++] = static_cast<std::uint8_t>((3u << 5) | type);
            zeros = 0;
        }
        constexpr void put(unsigned value, unsigned count = 1) noexcept {
            while (count) {
                byte = byte * 2 + ((value >> --count) & 1u);
                if (++bits != 8) continue;
                // Protect start-code prefixes in the byte stream.
                if (zeros == 2 && byte <= 3) {
                    out[used++] = 3;
                    zeros = 0;
                }
                out[used++] = static_cast<std::uint8_t>(byte);
                zeros = byte ? 0 : zeros + 1;
                byte = bits = 0;
            }
        }
        constexpr void ue(unsigned value) noexcept {
            unsigned leading = 0;
            for (auto n = value + 1; n > 1; n >>= 1) ++leading;
            put(0, leading);
            put(value + 1, leading + 1);
        }
        constexpr void finish() noexcept {
            put(1); // rbsp_stop_one_bit
            if (bits) put(0, 8 - bits);
        }
    };
    constexpr auto result = []() constexpr {
        Writer w;
        w.nal(7);
        w.put(77, 8); // Main profile
        w.put(0b01001100, 8); // constraints 1, 4 and 5
        w.put(42, 8); // level 4.2
        w.ue(0); // SPS id
        w.ue(2); // six frame_num bits
        w.ue(2); // picture order from frame_num
        w.ue(1); // one reference frame
        w.put(0); // gaps disallowed
        w.ue(1920 / 16 - 1);
        w.ue(1088 / 16 - 1);
        w.put(1); w.put(1); // progressive, direct 8x8 inference
        w.put(1); // crop four 4:2:0 units from the bottom
        w.ue(0); w.ue(0); w.ue(0); w.ue(4);
        w.put(1); // VUI
        w.put(1); w.put(1, 8); // square samples
        w.put(0); // no overscan info
        w.put(1); w.put(5, 3); w.put(0); // video signal, unspecified format, limited
        w.put(1); w.put(1, 8); w.put(1, 8); w.put(1, 8); // BT.709
        w.put(0); // no chroma location info
        w.put(1); w.put(1, 32); w.put(120, 32); w.put(1); // 120 / (2 * 1) fps
        w.put(0); w.put(0); w.put(0); // no NAL/VCL HRD or pic_struct
        w.put(1); w.put(1); // restrictions, vectors may cross picture boundaries
        w.ue(0); w.ue(0); // picture and macroblock denominators
        w.ue(15); w.ue(15); // log2 horizontal and vertical vector bounds
        w.ue(0); w.ue(1); // no reorder, single decoded reference
        w.finish();

        w.nal(8);
        w.ue(0); w.ue(0); // PPS id and SPS id
        w.put(1); w.put(0); // CABAC, no field order delta
        w.ue(0); w.ue(0); w.ue(0); // single slice group, one active reference per list
        w.put(0); w.put(0, 2); // no weighted prediction
        w.ue(0); w.ue(0); w.ue(0); // signed zeros: QP and QS offsets, chroma offset
        w.put(1); w.put(0); w.put(0); // deblocking control, no constrained intra or redundancy
        w.finish();
        return w;
    }();
    static_assert(result.used == result.out.size() && result.bits == 0);
    return result.out;
}
}
