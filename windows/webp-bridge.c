/* Optional x64 Windows libwebp bridge. Compile with the public headers from
 * the matching libwebp distribution; Rust never assumes C struct offsets. */
#include <stddef.h>
#include <stdint.h>
#include <webp/decode.h>

__declspec(dllexport) int wa2_decode_rgba_v1(const uint8_t *src, size_t size,
    int w, int h, uint8_t *dst, size_t len) {
    WebPDecoderConfig c;
    if (!src || !dst || w < 1 || h < 1 || w > 16383 || h > 16383 ||
        len != (size_t)w * h * 4 || !WebPInitDecoderConfig(&c)) return 0;
    if (WebPGetFeatures(src, size, &c.input) != VP8_STATUS_OK) return 0;
    c.output.colorspace = MODE_RGBA;
    c.output.is_external_memory = 1;
    c.output.u.RGBA.rgba = dst;
    c.output.u.RGBA.stride = w * 4;
    c.output.u.RGBA.size = len;
    c.options.use_threads = 1;
    c.options.use_scaling = (w != c.input.width || h != c.input.height);
    c.options.scaled_width = w; c.options.scaled_height = h;
    int ok = WebPDecode(src, size, &c) == VP8_STATUS_OK &&
        c.output.width == w && c.output.height == h;
    WebPFreeDecBuffer(&c.output);
    return ok;
}
