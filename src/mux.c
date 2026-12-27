// The installed headers alone define FFmpeg's public structs. Rust holds one
// opaque context on the writer thread. No Rust callbacks, URLs or shared state.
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

static int write_buf(void *file, const uint8_t *src, int size) {
    DWORD n;
    if (size <= 0 || !WriteFile(file, src, (DWORD)size, &n, NULL) || n != (DWORD)size)
        return AVERROR(EIO);
    return size;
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
} Mux;

void kw_free(Mux *m) {
    if (!m) return;
    av_packet_free(&m->packet);
    avformat_free_context(m->format);
    close_io(&m->io);
    free(m);
}

int kw_open(HANDLE file, const uint8_t *avcc, int size, Mux **out) {
    if (!sdk_matches()) return AVERROR(ENOSYS);
    if (size < 7 || size > 131072 || avcc[0] != 1 || (avcc[4] & 3) != 3)
        return AVERROR_INVALIDDATA;

    Mux *m = calloc(1, sizeof(*m));
    if (!m) return AVERROR(ENOMEM);
    int ret = avformat_alloc_output_context2(&m->format, NULL, "mp4", NULL);
    if (ret < 0) goto fail;
    ret = AVERROR(ENOMEM);
    AVStream *s = avformat_new_stream(m->format, NULL);
    if (!s) goto fail;
    s->time_base = clock_base;
    s->avg_frame_rate = (AVRational){60,1};
    s->sample_aspect_ratio = (AVRational){1,1};
    s->disposition = AV_DISPOSITION_DEFAULT;
    AVCodecParameters *p = s->codecpar;
    p->codec_type = AVMEDIA_TYPE_VIDEO;
    p->codec_id = AV_CODEC_ID_H264;
    p->format = AV_PIX_FMT_YUV420P;
    p->width = 1920;
    p->height = 1080;
    p->sample_aspect_ratio = s->sample_aspect_ratio;
    p->color_range = AVCOL_RANGE_MPEG;
    p->color_primaries = AVCOL_PRI_BT709;
    p->color_trc = AVCOL_TRC_BT709;
    p->color_space = AVCOL_SPC_BT709;
    p->field_order = AV_FIELD_PROGRESSIVE;
    p->extradata = av_mallocz((size_t)size + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!p->extradata) goto fail;
    memcpy(p->extradata, avcc, (size_t)size);
    p->extradata_size = size; // owned by codecpar until avformat_free_context
    m->io = open_io(file, 1);
    m->packet = av_packet_alloc();
    if (!m->io || !m->packet) goto fail;
    m->format->pb = m->io;
    m->format->flags |= AVFMT_FLAG_CUSTOM_IO;
    ret = avformat_write_header(m->format, NULL);
    if (ret >= 0) ret = m->io->error;
    if (ret < 0) goto fail;
    *out = m;
    return 0;
fail:
    kw_free(m);
    return ret;
}

int kw_write(Mux *m, const uint8_t *bytes, int size, int64_t pts, int64_t duration, int idr) {
    if (size <= 0 || size > MAX_PACKET || pts < 0 || pts >= TARGET || duration <= 0
        || duration > TARGET - pts + TOLERANCE) return AVERROR(EINVAL);
    AVPacket *p = m->packet;
    int ret = av_new_packet(p, size);
    if (ret < 0) return ret;
    // One bounded copy. av_write_frame borrows this padded reference-counted
    // packet. Single stream means no interleaving queue is necessary.
    memcpy(p->data, bytes, (size_t)size);
    p->pts = p->dts = pts;
    p->duration = duration;
    p->flags = idr ? AV_PKT_FLAG_KEY : 0;
    p->stream_index = 0;
    av_packet_rescale_ts(p, clock_base, m->format->streams[0]->time_base);
    ret = p->duration > 0 ? av_write_frame(m->format, p) : AVERROR_INVALIDDATA;
    av_packet_unref(p);
    return ret < 0 ? ret : m->io->error;
}

int kw_finish(Mux *m) {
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
            if (vcl >= 0 && vcl != idr) return AVERROR_INVALIDDATA;
            vcl = idr;
        } else if (type < 6 || type > 12) {
            return AVERROR_INVALIDDATA;
        }
        at += n;
    }
    if (vcl != !!(p->flags & AV_PKT_FLAG_KEY)) return AVERROR_INVALIDDATA;
    return vcl;
}

// Open a fresh decoder for each seek. Decode from the preceding IDR until
// reaching the target. For the full pass also drain the decoder and check EOF.
static int decode(AVFormatContext *fmt, uint32_t count, int64_t target) {
    AVStream *s = fmt->streams[0];
    AVRational tb = s->time_base;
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
    ctx->max_pixels = 1920 * 1088; // coded 1080p can contain macroblock padding
    ctx->err_recognition = AV_EF_EXPLODE | AV_EF_BITSTREAM | AV_EF_BUFFER;
    ret = avcodec_open2(ctx, codec, NULL);
    if (ret < 0) goto done;
    if (target) {
        ret = av_seek_frame(fmt, 0, av_rescale_q(target, clock_base, tb), AVSEEK_FLAG_BACKWARD);
        if (ret < 0) goto done;
    }

    uint32_t packets = 0, frames = 0;
    int64_t end = 0, last_idr = 0, last_frame = -1;
    for (;;) {
        ret = av_read_frame(fmt, p);
        int eof = ret == AVERROR_EOF;
        if (ret < 0 && !eof) goto done;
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
            if (idr) last_idr = now;
            end = p->pts + p->duration;
        }
        ret = avcodec_send_packet(ctx, eof ? NULL : p);
        av_packet_unref(p);
        if (ret < 0) goto done;
        for (;;) {
            ret = avcodec_receive_frame(ctx, frame);
            if (ret == AVERROR(EAGAIN) && !eof) break;
            if (ret == AVERROR_EOF && eof) {
                if (target || packets != count || frames != count || end != s->duration
                    || av_rescale_q(end, tb, clock_base) - last_idr > MAX_GAP)
                    goto invalid;
                ret = 0;
                goto done;
            }
            if (ret < 0) goto done;
            if ((frame->flags & (AV_FRAME_FLAG_CORRUPT | AV_FRAME_FLAG_INTERLACED))
                || frame->decode_error_flags || frame->format != AV_PIX_FMT_YUV420P
                || frame->width != 1920 || frame->height != 1080
                || (frame->color_range != AVCOL_RANGE_UNSPECIFIED && frame->color_range != AVCOL_RANGE_MPEG)
                || (frame->colorspace != AVCOL_SPC_UNSPECIFIED && frame->colorspace != AVCOL_SPC_BT709)
                || (frame->color_trc != AVCOL_TRC_UNSPECIFIED && frame->color_trc != AVCOL_TRC_BT709)
                || (frame->color_primaries != AVCOL_PRI_UNSPECIFIED && frame->color_primaries != AVCOL_PRI_BT709)
                || frame->pict_type == AV_PICTURE_TYPE_B || ctx->has_b_frames
                || frame->pts <= last_frame || ++frames > packets
                || (frames == 1 && !(frame->flags & AV_FRAME_FLAG_KEY))) goto invalid;
            last_frame = frame->pts;
            if (target && av_rescale_q(last_frame, tb, clock_base) >= target) {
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

int kw_verify(HANDLE file, uint32_t count, uint32_t *stage) {
    *stage = 0;
    if (!sdk_matches()) return AVERROR(ENOSYS);
    if (!count || count > 65536) return AVERROR_INVALIDDATA;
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
    fmt->max_streams = 1;
    fmt->flags |= AVFMT_FLAG_CUSTOM_IO;
    int ret = avformat_open_input(&fmt, NULL, mov, NULL);
    if (ret < 0) goto done; // frees and nulls fmt on failure
    ret = AVERROR_INVALIDDATA;
    if (fmt->nb_streams != 1) goto done;
    AVStream *s = fmt->streams[0];
    AVCodecParameters *p = s->codecpar;
    if (s->time_base.num <= 0 || s->time_base.den <= 0 || s->duration <= 0
        || !(s->disposition & AV_DISPOSITION_DEFAULT) || s->nb_frames != count
        || p->codec_type != AVMEDIA_TYPE_VIDEO || p->codec_id != AV_CODEC_ID_H264
        || p->width != 1920 || p->height != 1080 || p->color_range != AVCOL_RANGE_MPEG
        || p->color_space != AVCOL_SPC_BT709 || p->color_primaries != AVCOL_PRI_BT709
        || p->color_trc != AVCOL_TRC_BT709 || !p->extradata || p->extradata_size < 7
        || p->extradata[0] != 1 || (p->extradata[4] & 3) != 3) goto done;
    int64_t duration = av_rescale_q(s->duration, s->time_base, clock_base);
    if (duration < TARGET - TOLERANCE || duration > TARGET + TOLERANCE) goto done;
    const int64_t targets[] = {0, 15*TICKS, 29*TICKS};
    for (unsigned i = 0; i < 3; i++) {
        *stage = i + 1;
        ret = decode(fmt, count, targets[i]);
        if (ret < 0) break;
    }
done:
    avformat_close_input(&fmt);
    if (ret >= 0 && io->error < 0 && io->error != AVERROR_EOF) ret = io->error;
    close_io(&io);
    return ret;
}
