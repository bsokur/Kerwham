// The installed headers alone define FFmpeg's public structs. Rust holds one
// opaque context on the writer thread. Replay verification has one synchronous
// cancellation poll. Nothing retains its borrowed argument or opens a URL.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <errno.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/intreadwrite.h>
#include <libswresample/swresample.h>

_Static_assert(LIBAVFORMAT_VERSION_INT == AV_VERSION_INT(63,16,100), "avformat pin");
_Static_assert(LIBAVCODEC_VERSION_INT == AV_VERSION_INT(63,24,100), "avcodec pin");
_Static_assert(LIBAVUTIL_VERSION_INT == AV_VERSION_INT(61,19,100), "avutil pin");
_Static_assert(LIBSWRESAMPLE_VERSION_INT == AV_VERSION_INT(7,6,100), "swresample pin");

enum { IO_BYTES = 65536, TICKS = 10000000, TARGET = 30*TICKS,
       TOLERANCE = TICKS/4, MAX_GAP = 2*TICKS, MAX_PACKET = 8*1024*1024 };
static const AVRational clock_base = { 1, TICKS };
#define MAX_REPLAY (INT64_C(302)*TICKS)
_Static_assert(AV_INPUT_BUFFER_PADDING_SIZE == 64, "replay writer reserve");

typedef struct {
    const void *job;
    int (*cancelled)(const void *);
    int fast;
} Control;

static int interrupted(const Control *control) {
    return control->cancelled && control->cancelled(control->job);
}

static int sdk_matches(void) {
    return avformat_version() == LIBAVFORMAT_VERSION_INT
        && avcodec_version() == LIBAVCODEC_VERSION_INT
        && avutil_version() == LIBAVUTIL_VERSION_INT
        && swresample_version() == LIBSWRESAMPLE_VERSION_INT
        && !strcmp(av_version_info(), "9.1-full_build-www.gyan.dev");
}

// Borrow one synchronous, seekable local file until context teardown. All calls
// are synchronous within libavformat. Rust retains ownership of the HANDLE.
static int read_buf(void *file, uint8_t *dst, int size) {
    DWORD n;
    if (size <= 0 || !ReadFile(file, dst, (DWORD)size, &n, NULL)) return AVERROR(EIO);
    return n ? (int)n : AVERROR_EOF;
}

// Preserve actionable failure classes across libavformat's AVIO boundary.
// mux.rs interprets these two errno values from the pinned Windows SDK build.
_Static_assert(AVERROR(ENOSPC) == -28 && AVERROR(EACCES) == -13, "write error codes");
static int write_error(DWORD code) {
    if (code == ERROR_DISK_FULL || code == ERROR_HANDLE_DISK_FULL) return AVERROR(ENOSPC);
    if (code == ERROR_ACCESS_DENIED) return AVERROR(EACCES);
    return AVERROR(EIO);
}

static int write_buf(void *file, const uint8_t *src, int size) {
    DWORD n;
    if (size <= 0) return AVERROR(EIO);
    if (!WriteFile(file, src, (DWORD)size, &n, NULL)) return write_error(GetLastError());
    return n == (DWORD)size ? size : AVERROR(EIO);
}

static int64_t seek_buf(void *file, int64_t offset, int whence) {
    LARGE_INTEGER dist, value;
    dist.QuadPart = offset;
    whence &= ~AVSEEK_FORCE;
    if (whence == AVSEEK_SIZE)
        return GetFileSizeEx(file, &value) ? value.QuadPart : AVERROR(EIO);
    if (whence < SEEK_SET || whence > SEEK_END) return AVERROR(EINVAL);
    // On Windows SEEK_SET/CUR/END coincide with FILE_BEGIN/CURRENT/END.
    return SetFilePointerEx(file, dist, &value, (DWORD)whence) ? value.QuadPart : AVERROR(EIO);
}

static AVIOContext *open_io(HANDLE file, int writing) {
    uint8_t *buf = av_malloc(IO_BYTES);
    if (!buf) return NULL;
    AVIOContext *io = avio_alloc_context(buf, IO_BYTES, writing, file,
        writing ? NULL : read_buf, writing ? write_buf : NULL, seek_buf);
    if (!io) av_free(buf);
    return io;
}

static void close_io(AVIOContext **io) {
    if (*io) {
        // FFmpeg may have replaced the original buffer while probing.
        av_freep(&(*io)->buffer);
        avio_context_free(io);
    }
}

typedef struct {
    AVFormatContext *format;
    AVIOContext *io;
    AVPacket *packet;
    int replay;
} Mux;

void kw_free(Mux *m) {
    if (!m) return;
    av_packet_free(&m->packet);
    avformat_free_context(m->format);
    close_io(&m->io);
    free(m);
}

// This proof accepts only two-byte AAC-LC AudioSpecificConfig at 48 kHz,
// stereo. Keep one independent configuration and timeline per input.
// Rust validates each handler against its source before handing off the
// bounded UTF-8 buffer. av_dict_set copies the name during kw_open.
typedef struct {
    uint32_t source, start_sample, units;
    uint8_t asc[2];
    char label[90];
} Audio;
_Static_assert(sizeof(Audio) == 104, "Rust Audio layout");
enum { PLAYBACK_MIX = 5, SOUND_MIX = 6, AUDIO_LIMIT = PLAYBACK_MIX + 1 };

static int valid_audio(const Audio *a, uint32_t n, int video) {
    if (n > AUDIO_LIMIT || (!video && n != 1)) return 0;
    // The shared mix precedes MP4 originals or stands alone in M4A.
    // M4A has no IDR lead-in and holds up to 300 s of whole AAC units.
    const uint32_t mix = video ? PLAYBACK_MIX : SOUND_MIX;
    const uint32_t first_source = (n && a[0].source == mix) ? 1 : 0;
    if (first_source && video && n < 2) return 0;
    for (uint32_t i = 0; i < n; ++i) {
        if ((i >= first_source && a[i].source >= PLAYBACK_MIX)
            || (i > first_source && a[i-1].source >= a[i].source)
            || !a[i].label[0] || !memchr(a[i].label, 0, sizeof a[i].label)
            || a[i].asc[0] != 0x11 || a[i].asc[1] != 0x90 || !a[i].units
            || a[i].units > 302*48000/1024 || a[i].start_sample > 302*48000 - 1024*a[i].units
            || (!video && (a[i].start_sample || a[i].units > 300*48000/1024))) return 0;
    }
    return 1;
}

static int supported_size(int width, int height) {
    // The replay format and NV12 surfaces share the same 4:2:0 bounds.
    return width >= 2 && width <= 3840 && height >= 2 && height <= 2160
        && !(width & 1) && !(height & 1);
}

static int square_pixels(AVRational sar) {
    // MP4 and AVC may omit a redundant 1:1 sample aspect ratio.
    return !sar.num || (sar.num > 0 && sar.num == sar.den);
}

static int add_video(AVFormatContext *fmt, const uint8_t *avcc, int size,
                     int width, int height) {
    if (size < 7 || size > 131072 || avcc[0] != 1 || (avcc[4] & 3) != 3)
        return AVERROR_INVALIDDATA;
    AVStream *s = avformat_new_stream(fmt, NULL);
    if (!s) return AVERROR(ENOMEM);
    s->time_base = clock_base;
    // Both rates admit variable pacing, dropped inputs and static heartbeats.
    // MP4 sample durations determine the actual average on demux.
    s->sample_aspect_ratio = (AVRational){1,1};
    s->disposition = AV_DISPOSITION_DEFAULT;
    AVCodecParameters *p = s->codecpar;
    p->codec_type = AVMEDIA_TYPE_VIDEO;
    p->codec_id = AV_CODEC_ID_H264;
    p->format = AV_PIX_FMT_YUV420P;
    p->width = width;
    p->height = height;
    p->sample_aspect_ratio = s->sample_aspect_ratio;
    p->color_range = AVCOL_RANGE_MPEG;
    p->color_primaries = AVCOL_PRI_BT709;
    p->color_trc = AVCOL_TRC_BT709;
    p->color_space = AVCOL_SPC_BT709;
    p->field_order = AV_FIELD_PROGRESSIVE;
    p->extradata = av_mallocz((size_t)size + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!p->extradata) return AVERROR(ENOMEM);
    memcpy(p->extradata, avcc, (size_t)size);
    p->extradata_size = size; // owned by codecpar until avformat_free_context
    return 0;
}

static int add_audio(AVFormatContext *fmt, const Audio *a, int first) {
    AVStream *s = avformat_new_stream(fmt, NULL);
    if (!s) return AVERROR(ENOMEM);
    s->time_base = (AVRational){1,48000};
    s->disposition = first ? AV_DISPOSITION_DEFAULT : 0;
    AVCodecParameters *p = s->codecpar;
    p->codec_type = AVMEDIA_TYPE_AUDIO;
    p->codec_id = AV_CODEC_ID_AAC;
    p->profile = AV_PROFILE_AAC_LOW;
    p->sample_rate = 48000;
    p->frame_size = 1024;
    p->bit_rate = (a->source == PLAYBACK_MIX || a->source == SOUND_MIX) ? 160000 : 128000;
    av_channel_layout_default(&p->ch_layout, 2);
    p->extradata = av_mallocz(2 + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!p->extradata) return AVERROR(ENOMEM);
    memcpy(p->extradata, a->asc, 2);
    p->extradata_size = 2;
    return av_dict_set(&s->metadata, "handler_name", a->label, 0);
}

int kw_open(HANDLE file, const uint8_t *avcc, int size, const Audio *audio,
            uint32_t n, int replay, int width, int height, Mux **out) {
    if (!sdk_matches()) return AVERROR(ENOSYS);
    if (!valid_audio(audio, n, size != 0) || !supported_size(width, height))
        return AVERROR_INVALIDDATA;
    Mux *m = calloc(1, sizeof(*m));
    if (!m) return AVERROR(ENOMEM);
    m->replay = replay;
    AVDictionary *options = NULL;
    // The iPod muxer checks the suffix for its M4A brand. Only custom AVIO
    // performs I/O. No user path is passed to FFmpeg.
    int ret = avformat_alloc_output_context2(&m->format, NULL, size ? "mp4" : "ipod",
                                              size ? NULL : "audio.m4a");
    if (ret < 0) goto fail;
    if (size && (ret = add_video(m->format, avcc, size, width, height)) < 0) goto fail;
    for (uint32_t i = 0; i < n; ++i) {
        ret = add_audio(m->format, &audio[i], i == 0);
        if (ret < 0) goto fail;
    }
    // Preserve nonzero audio starts in whole samples, including edit lists.
    if (n || replay) {
        // Replay may end on any 100 ns tick. The common multiple of 10 MHz
        // and 48 kHz represents both AVC and AAC edit durations exactly.
        ret = av_dict_set(&options, "movie_timescale", replay ? "30000000" : "48000", 0);
        if (ret < 0) goto fail;
        ret = av_dict_set(&options, "use_editlist", "1", 0);
        if (ret < 0) goto fail;
    }
    ret = AVERROR(ENOMEM);
    m->io = open_io(file, 1);
    m->packet = av_packet_alloc();
    if (!m->io || !m->packet) goto fail;
    m->format->pb = m->io;
    m->format->flags |= AVFMT_FLAG_CUSTOM_IO;
    // No reader can see a replay before publication. Fill the bounded AVIO
    // buffer instead of writing each tiny AAC packet separately. Trailer,
    // avio_flush and the OS file sync must still succeed before verification.
    if (replay) m->format->flush_packets = 0;
    ret = avformat_write_header(m->format, &options);
    if (ret >= 0 && options) ret = AVERROR(EINVAL);
    if (ret >= 0) ret = m->io->error;
    if (ret < 0) goto fail;
    *out = m;
    return 0;
fail:
    av_dict_free(&options);
    kw_free(m);
    return ret;
}

// The synchronous muxer borrows each packet. Reuse the private staging
// allocation only while exclusive, and restore FFmpeg's zero padding even
// when a short AAC packet follows a large video packet. Size is bounded by
// kw_write. Release before growth so the writer never owns two buffers.
static int stage_packet(AVPacket *p, const uint8_t *bytes, int size) {
    if (!p->buf || p->data != p->buf->data || !av_buffer_is_writable(p->buf)
        || p->buf->size < (size_t)size + AV_INPUT_BUFFER_PADDING_SIZE) {
        av_packet_unref(p);
        int ret = av_new_packet(p, size);
        if (ret < 0) return ret;
    }
    p->size = size;
    memcpy(p->data, bytes, (size_t)size);
    memset(p->data + size, 0, AV_INPUT_BUFFER_PADDING_SIZE);
    return 0;
}

int kw_write(Mux *m, uint32_t stream, const uint8_t *bytes, int size, int64_t pts, int64_t duration, int idr) {
    const int64_t limit = m->replay ? MAX_REPLAY : TARGET;
    if (stream >= m->format->nb_streams || size <= 0 || size > (m->replay ? 4*1024*1024 : MAX_PACKET)
        || pts < 0 || pts >= limit || duration <= 0
        || duration > limit - pts + (m->replay ? 0 : TOLERANCE)) return AVERROR(EINVAL);
    AVStream *s = m->format->streams[stream];
    if (s->codecpar->codec_type == AVMEDIA_TYPE_AUDIO && size > 8192) return AVERROR(EINVAL);
    AVPacket *p = m->packet;
    int ret = stage_packet(p, bytes, size);
    if (ret < 0) return ret;
    p->pts = p->dts = pts;
    p->duration = duration;
    p->flags = idr ? AV_PKT_FLAG_KEY : 0;
    p->stream_index = (int)stream;
    av_packet_rescale_ts(p, clock_base, s->time_base);
    p->duration = av_rescale_q(pts + duration, clock_base, s->time_base) - p->pts;
    ret = p->duration > 0 ? av_write_frame(m->format, p) : AVERROR_INVALIDDATA;
    return ret < 0 ? ret : m->io->error;
}

int kw_finish(Mux *m) {
    av_packet_unref(m->packet);
    int ret = av_write_trailer(m->format);
    avio_flush(m->io);
    return ret < 0 ? ret : m->io->error;
}


// Validate every AVCC length and require agreement between VCL NALs and
// sample flags. FFmpeg's generic key flag alone is insufficient for H.264.
static int is_idr(const AVPacket *p) {
    if (!p->data || p->size < 5 || p->size > MAX_PACKET) return AVERROR_INVALIDDATA;
    int vcl = -1;
    size_t at = 0, end = (size_t)p->size;
    while (at < end) {
        if (end - at < 5) return AVERROR_INVALIDDATA;
        size_t n = AV_RB32(p->data + at);
        at += 4;
        if (!n || n > end - at || (p->data[at] & 128)) return AVERROR_INVALIDDATA;
        int type = p->data[at] & 31;
        if (type == 1 || type == 5) {
            int idr = type == 5;
            if (n < 2 || (vcl >= 0 && vcl != idr)) return AVERROR_INVALIDDATA;
            vcl = idr;
        } else if (type < 6 || type > 12) {
            return AVERROR_INVALIDDATA;
        }
        at += n;
    }
    if (vcl != !!(p->flags & AV_PKT_FLAG_KEY)) return AVERROR_INVALIDDATA;
    return vcl;
}

// The sequential pass consumes interleaved AAC alongside video. Seek tests
// use separate decoder state and never advance these packet counters.
typedef struct {
    const Audio *tracks;
    uint32_t n;
    uint32_t *stage;
    AVCodecContext *ctx[AUDIO_LIMIT];
    uint32_t seen[AUDIO_LIMIT];
} AudioPass;

static int audio_packet(AudioPass *pass, int video, AVPacket *p, AVFrame *frame);

// Open a fresh decoder for each seek. Decode from the preceding IDR until
// reaching the target. Both sequential policies drain and check EOF.
static int decode(AVFormatContext *fmt, uint32_t count, int64_t target,
                  const Control *control, AudioPass *audio) {
    AVStream *s = fmt->streams[0];
    AVRational tb = s->time_base;
    const int idr_only = control->fast && !target;
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_H264);
    if (!codec) return AVERROR_DECODER_NOT_FOUND;
    AVCodecContext *ctx = avcodec_alloc_context3(codec);
    AVPacket *p = av_packet_alloc();
    AVFrame *frame = av_frame_alloc();
    int ret = AVERROR(ENOMEM);
    if (!ctx || !p || !frame) goto done;
    ret = avcodec_parameters_to_context(ctx, s->codecpar);
    if (ret < 0) goto done;
    ctx->pkt_timebase = tb;
    ctx->thread_count = 1;
    // Only sequential replay validation discards pixels without deblocking.
    // Full can drain delayed frames at EOF. Seeks need immediate output.
    if (control->job && !target) {
        ctx->skip_loop_filter = AVDISCARD_ALL;
        if (!idr_only) {
            ctx->thread_type = FF_THREAD_FRAME;
            ctx->thread_count = 2;
        }
    }
    // The decoder can align its backing planes beyond a single macroblock
    // (e.g. 3440 -> 3456). Keep allocation bounded and check visible size
    // independently on every decoded frame below.
    ctx->max_pixels = FFALIGN(s->codecpar->width, 128) * FFALIGN(s->codecpar->height, 32);
    ctx->err_recognition = AV_EF_EXPLODE | AV_EF_BITSTREAM | AV_EF_BUFFER;
    ret = avcodec_open2(ctx, codec, NULL);
    if (ret < 0) goto done;
    if (target) {
        ret = av_seek_frame(fmt, 0, av_rescale_q(target, clock_base, tb), AVSEEK_FLAG_BACKWARD);
        if (ret < 0) goto done;
    }

    uint32_t packets = 0, submitted = 0, frames = 0;
    int64_t end = 0, last_idr = 0, last_idr_pts = -1, last_frame = -1;
    for (;;) {
        if (interrupted(control)) { ret = AVERROR_EXIT; goto done; }
        ret = av_read_frame(fmt, p);
        int eof = ret == AVERROR_EOF;
        if (ret < 0 && !eof) goto done;
        if (!eof && p->stream_index != 0) {
            if (audio) {
                ret = audio_packet(audio, 1, p, frame);
                if (ret < 0) {
                    *audio->stage = 4;
                    goto done;
                }
            }
            av_packet_unref(p);
            continue;
        }
        if (!eof) {
            int idr = is_idr(p);
            if (idr < 0 || p->stream_index != 0 || (p->flags & AV_PKT_FLAG_CORRUPT)
                || p->pts < 0 || p->pts != p->dts || p->duration <= 0
                || p->duration > s->duration || p->pts > s->duration - p->duration
                || ++packets > count) goto invalid;
            int64_t now = av_rescale_q(p->pts, tb, clock_base);
            if (packets == 1) {
                if (!idr || now > target || target - now > MAX_GAP) goto invalid;
            } else if (p->pts != end || now - last_idr > MAX_GAP) goto invalid;
            end = p->pts + p->duration;
            if (idr) {
                last_idr = now;
                last_idr_pts = p->pts;
            } else if (idr_only) {
                // The packet still contributes to timing, count and GOP checks.
                av_packet_unref(p);
                continue;
            }
            ++submitted;
        }
        ret = avcodec_send_packet(ctx, eof ? NULL : p);
        av_packet_unref(p);
        if (ret < 0) goto done;
        for (;;) {
            ret = avcodec_receive_frame(ctx, frame);
            if (ret == AVERROR(EAGAIN) && !eof) break;
            if (ret == AVERROR_EOF && eof) {
                if (target || packets != count || !submitted || frames != submitted || end != s->duration
                    || av_rescale_q(end, tb, clock_base) - last_idr > MAX_GAP)
                    goto invalid;
                ret = 0;
                goto done;
            }
            if (ret < 0) goto done;
            if ((frame->flags & (AV_FRAME_FLAG_CORRUPT | AV_FRAME_FLAG_INTERLACED))
                || frame->decode_error_flags || frame->format != AV_PIX_FMT_YUV420P
                || frame->width != s->codecpar->width || frame->height != s->codecpar->height
                || !square_pixels(frame->sample_aspect_ratio)
                || (frame->color_range != AVCOL_RANGE_UNSPECIFIED && frame->color_range != AVCOL_RANGE_MPEG)
                || (frame->colorspace != AVCOL_SPC_UNSPECIFIED && frame->colorspace != AVCOL_SPC_BT709)
                || (frame->color_trc != AVCOL_TRC_UNSPECIFIED && frame->color_trc != AVCOL_TRC_BT709)
                || (frame->color_primaries != AVCOL_PRI_UNSPECIFIED && frame->color_primaries != AVCOL_PRI_BT709)
                || frame->pict_type == AV_PICTURE_TYPE_B || ctx->has_b_frames
                || frame->pts <= last_frame || ++frames > submitted
                || (idr_only && frame->pts != last_idr_pts)
                || ((frames == 1 || idr_only) && !(frame->flags & AV_FRAME_FLAG_KEY))) goto invalid;
            last_frame = frame->pts;
            // A very short clip or a static tail can have no later PTS.
            // Accept the decoded frame containing the requested instant.
            if (target && frames == packets && av_rescale_q(end, tb, clock_base) > target) {
                ret = 0;
                goto done;
            }
        }
    }
invalid:
    ret = AVERROR_INVALIDDATA;
done:
    av_frame_free(&frame);
    av_packet_free(&p);
    avcodec_free_context(&ctx);
    return ret;
}

// The checked AAC-LC profile produces one stereo frame of 1024 samples
// without decoder delay. The caller still owns the compressed packet.
static int decode_unit(AVCodecContext *ctx, AVPacket *p, AVFrame *frame) {
    int ret = avcodec_send_packet(ctx, p);
    if (ret < 0) return ret;
    ret = avcodec_receive_frame(ctx, frame);
    if (ret < 0) return ret;
    if (frame->pts != p->pts || frame->nb_samples != 1024 || frame->sample_rate != 48000
        || frame->ch_layout.nb_channels != 2 || frame->decode_error_flags
        || (frame->flags & AV_FRAME_FLAG_CORRUPT)) return AVERROR_INVALIDDATA;
    av_frame_unref(frame);
    return 0;
}

// Exercise the actual index of every selected replay stream. Flush decoder
// state and require the requested packet to be reachable after seeking.
static int seek_audio(AVFormatContext *fmt, AVCodecContext *ctx, AVPacket *packet,
                      AVFrame *frame, int stream, int64_t target, const Control *control) {
    int ret = av_seek_frame(fmt, stream, target, AVSEEK_FLAG_BACKWARD);
    if (ret < 0) return ret;
    avcodec_flush_buffers(ctx);
    while ((ret = av_read_frame(fmt, packet)) >= 0) {
        if (interrupted(control)) return AVERROR_EXIT;
        if (packet->stream_index == stream && packet->pts >= target) {
            if (packet->pts != target) return AVERROR_INVALIDDATA;
            ret = decode_unit(ctx, packet, frame);
            av_packet_unref(packet);
            return ret;
        }
        av_packet_unref(packet);
    }
    return ret;
}

static int audio_packet(AudioPass *pass, int video, AVPacket *p, AVFrame *frame) {
    if (p->stream_index < video) return AVERROR_INVALIDDATA;
    unsigned i = (unsigned)(p->stream_index - video);
    if (i >= pass->n) return AVERROR_INVALIDDATA;
    const Audio *a = &pass->tracks[i];
    uint32_t seen = pass->seen[i];
    if (seen >= a->units || p->pts != p->dts || p->duration != 1024
        || p->pts != a->start_sample + 1024*seen || p->size <= 0 || p->size > 8192
        || (p->flags & AV_PKT_FLAG_CORRUPT)) return AVERROR_INVALIDDATA;
    size_t len = 0;
    const uint8_t *skip = av_packet_get_side_data(p, AV_PKT_DATA_SKIP_SAMPLES, &len);
    if (skip && (len != 10 || AV_RL32(skip) || !video || seen+1 != a->units
        || !a->start_sample || a->start_sample >= 1024
        || AV_RL32(skip+4) != a->start_sample)) return AVERROR_INVALIDDATA;
    int ret = decode_unit(pass->ctx[i], p, frame);
    if (ret >= 0) pass->seen[i]++;
    return ret;
}

// Validate all streams in one sequential read, then exercise each AAC index.
static int check_streams(AVFormatContext *fmt, uint32_t count, const Audio *audio, uint32_t n,
                         const Control *control, uint32_t *stage) {
    if (!n) {
        *stage = 1;
        return decode(fmt, count, 0, control, NULL);
    }
    *stage = 4;
    const int video = count != 0;
    AudioPass pass = {audio, n, stage, {0}, {0}};
    AVCodecContext **ctx = pass.ctx;
    AVPacket *p = av_packet_alloc();
    AVFrame *frame = av_frame_alloc();
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_AAC);
    int ret = AVERROR(ENOMEM);
    if (!p || !frame || !codec) goto done;
    for (uint32_t i = 0; i < n; ++i) {
        AVStream *s = fmt->streams[video+i];
        AVCodecParameters *par = s->codecpar;
        const AVDictionaryEntry *tag = av_dict_get(s->metadata, "handler_name", NULL, 0);
        if (s->id != s->index + 1 || s->disposition != (i ? 0 : AV_DISPOSITION_DEFAULT)
            || !tag || strcmp(tag->value, audio[i].label)
            || par->codec_type != AVMEDIA_TYPE_AUDIO || par->codec_id != AV_CODEC_ID_AAC
            || par->sample_rate != 48000 || par->ch_layout.nb_channels != 2
            || par->extradata_size != 2 || !par->extradata || memcmp(par->extradata, audio[i].asc, 2)
            || s->time_base.num != 1 || s->time_base.den != 48000
            || s->nb_frames != audio[i].units || s->duration != (int64_t)audio[i].units * 1024)
            goto invalid;
        ret = AVERROR(ENOMEM);
        ctx[i] = avcodec_alloc_context3(codec);
        if (!ctx[i]) goto done;
        ret = avcodec_parameters_to_context(ctx[i], par);
        if (ret < 0) goto done;
        ctx[i]->pkt_timebase = s->time_base;
        // Verify the entire encoded access unit. The pinned MOV demuxer can
        // signal a final discard equal to a positive sub-packet empty edit.
        // Check the signal below instead of silently trimming decoded PCM.
        ctx[i]->flags2 |= AV_CODEC_FLAG2_SKIP_MANUAL;
        ctx[i]->err_recognition = AV_EF_EXPLODE | AV_EF_BITSTREAM | AV_EF_BUFFER;
        ret = avcodec_open2(ctx[i], codec, NULL);
        if (ret < 0) goto done;
    }
    if (video) {
        *stage = 1;
        ret = decode(fmt, count, 0, control, &pass);
        if (ret < 0) goto done;
        *stage = 4;
    } else {
        while ((ret = av_read_frame(fmt, p)) >= 0) {
            if (interrupted(control)) { ret = AVERROR_EXIT; goto done; }
            ret = audio_packet(&pass, 0, p, frame);
            av_packet_unref(p);
            if (ret < 0) goto done;
        }
        if (ret != AVERROR_EOF) goto done;
    }
    for (uint32_t i = 0; i < n; ++i) {
        if (pass.seen[i] != audio[i].units || avcodec_send_packet(ctx[i], NULL) < 0
            || avcodec_receive_frame(ctx[i], frame) != AVERROR_EOF) goto invalid;
        if (control->job) {
            const uint32_t units[] = {pass.seen[i]/2, pass.seen[i]-1};
            for (unsigned j = 0; j < 2; ++j) {
                int64_t target = audio[i].start_sample + 1024*units[j];
                ret = seek_audio(fmt, ctx[i], p, frame, video + (int)i, target, control);
                if (ret < 0) goto done;
            }
        }
    }
    ret = 0;
    goto done;
invalid:
    ret = AVERROR_INVALIDDATA;
done:
    for (unsigned i = 0; i < AUDIO_LIMIT; ++i) avcodec_free_context(&ctx[i]);
    av_packet_free(&p);
    av_frame_free(&frame);
    return ret;
}

int kw_verify(HANDLE file, uint32_t count, const Audio *audio, uint32_t n, uint32_t *stage,
              int64_t expected, int width, int height,
              const void *job, int (*cancelled)(const void *), int fast) {
    *stage = 0;
    if ((fast && (!job || fast != 1)) || (job && !cancelled) || (!job && cancelled))
        return AVERROR(EINVAL);
    const Control control = {job, cancelled, fast};
    if (!sdk_matches()) return AVERROR(ENOSYS);
    int video = count != 0;
    if (!valid_audio(audio, n, video) || !supported_size(width, height)
        || count > 65536 || expected < 0 || expected > MAX_REPLAY)
        return AVERROR_INVALIDDATA;
    if (expected) {
        int64_t samples = av_rescale_q(expected, clock_base, (AVRational){1,48000});
        for (uint32_t i = 0; i < n; ++i) {
            int64_t end = audio[i].start_sample + 1024*audio[i].units;
            if (end > samples || (!video && end != samples)) return AVERROR_INVALIDDATA;
        }
    }
    const AVInputFormat *mov = av_find_input_format("mov");
    if (!mov) return AVERROR_DEMUXER_NOT_FOUND;
    AVIOContext *io = open_io(file, 0);
    if (!io) return AVERROR(ENOMEM);
    AVFormatContext *fmt = avformat_alloc_context();
    if (!fmt) {
        close_io(&io);
        return AVERROR(ENOMEM);
    }
    fmt->pb = io;
    fmt->max_streams = (int)n + video;
    fmt->flags |= AVFMT_FLAG_CUSTOM_IO;
    int ret = avformat_open_input(&fmt, NULL, mov, NULL);
    if (ret < 0) goto done; // frees and nulls fmt on failure
    ret = AVERROR_INVALIDDATA;
    if (fmt->nb_streams != n + video) goto done;
    if (!video) {
        ret = check_streams(fmt, count, audio, n, &control, stage);
        goto done;
    }
    AVStream *s = fmt->streams[0];
    AVCodecParameters *p = s->codecpar;
    if (s->id != 1 || s->time_base.num <= 0 || s->time_base.den <= 0 || s->duration <= 0
        || !(s->disposition & AV_DISPOSITION_DEFAULT) || s->nb_frames != count
        || p->codec_type != AVMEDIA_TYPE_VIDEO || p->codec_id != AV_CODEC_ID_H264
        || p->width != width || p->height != height || p->color_range != AVCOL_RANGE_MPEG
        || !square_pixels(s->sample_aspect_ratio) || !square_pixels(p->sample_aspect_ratio)
        || p->color_space != AVCOL_SPC_BT709 || p->color_primaries != AVCOL_PRI_BT709
        || p->color_trc != AVCOL_TRC_BT709 || !p->extradata || p->extradata_size < 7
        || p->extradata[0] != 1 || (p->extradata[4] & 3) != 3) goto done;
    int64_t duration = av_rescale_q(s->duration, s->time_base, clock_base);
    if (expected ? duration != expected : duration < TARGET - TOLERANCE || duration > TARGET + TOLERANCE)
        goto done;
    const int64_t targets[] = {0, expected ? duration/2 : 15*TICKS, expected ? duration-1 : 29*TICKS};
    ret = check_streams(fmt, count, audio, n, &control, stage);
    if (ret < 0) goto done;
    for (unsigned i = 1; i < 3; i++) {
        if (targets[i] == targets[i-1]) continue;
        *stage = i + 1;
        ret = decode(fmt, count, targets[i], &control, NULL);
        if (ret < 0) break;
    }
done:
    avformat_close_input(&fmt);
    if (ret >= 0 && io->error < 0 && io->error != AVERROR_EOF) ret = io->error;
    close_io(&io);
    return ret;
}

// Exercise the same staging helper with shrinking, shared and growing packets.
int kw_test_packet_reuse(void) {
    uint8_t bytes[256];
    memset(bytes, 0xa5, sizeof(bytes));
    AVPacket *p = av_packet_alloc();
    AVBufferRef *held = NULL;
    int ok = 0;
    if (!p || stage_packet(p, bytes, 128) < 0) goto done;
    uint8_t *first = p->data;
    if (stage_packet(p, bytes, 5) < 0 || p->data != first || p->size != 5) goto done;
    for (int i = 0; i < AV_INPUT_BUFFER_PADDING_SIZE; i++)
        if (p->data[5+i]) goto done;
    held = av_buffer_ref(p->buf);
    bytes[0] = 0;
    if (!held || stage_packet(p, bytes, 5) < 0 || held->data[0] != 0xa5) goto done;
    ok = stage_packet(p, bytes, 256) >= 0 && p->size == 256 && !memcmp(p->data, bytes, 256);
done:
    av_buffer_unref(&held);
    av_packet_free(&p);
    return ok;
}

// Only linked from Rust tests. Flush prior content and report a full disk
// on subsequent AVIO writes without filling a drive or closing the handle.
static int reject_write(void *file, const uint8_t *src, int size) {
    (void)file; (void)src; (void)size;
    return write_error(ERROR_DISK_FULL);
}
void kw_test_disk_full(Mux *m) {
    avio_flush(m->io);
    m->io->write_packet = reject_write;
}
