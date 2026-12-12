#include <cstdio>
#include <cstdlib>
#include <cassert>

#include <libraw/libraw.h>

namespace {
[[noreturn]] void sys_assert_fail(const char *cond, const char *file, int line) {
    std::fprintf(stderr, "libraw-sys: assertion `%s' failed at %s:%d\n", cond, file, line);
    std::fflush(stderr);
    std::abort();
}
} // namespace

#define LIBRAW_SYS_ASSERT(cond)                                                                    \
    ((cond) ? static_cast<void>(0) : sys_assert_fail(#cond, __FILE__, __LINE__))

extern "C" {

int libraw_sys_process(libraw_data_t *lr) {
    try {
        return libraw_dcraw_process(lr);
    } catch (...) {
        return LIBRAW_UNSPECIFIED_ERROR;
    }
}

size_t libraw_sys_get_make(libraw_data_t *lr, char *out, size_t len) {
    LIBRAW_SYS_ASSERT(len != 0);
    auto iparams = libraw_get_iparams(lr);
    if (iparams == NULL)
        return 0;
    auto make = iparams->normalized_make[0] ? iparams->normalized_make : iparams->make;
    int n = snprintf(out, len, "%s", make);
    if (n < 0)
        return 0;
    return (static_cast<size_t>(n) >= len) ? len - 1 : static_cast<size_t>(n);
}

size_t libraw_sys_get_model(libraw_data_t *lr, char *out, size_t len) {
    LIBRAW_SYS_ASSERT(len != 0);
    auto iparams = libraw_get_iparams(lr);
    if (iparams == NULL)
        return 0;
    auto model = iparams->normalized_model[0] ? iparams->normalized_model : iparams->model;
    int n = snprintf(out, len, "%s", model);
    if (n < 0)
        return 0;
    return (static_cast<size_t>(n) >= len) ? len - 1 : static_cast<size_t>(n);
}

void libraw_sys_set_use_camera_wb(libraw_data_t *lr, int value) {
    lr->params.use_camera_wb = value;
}

void libraw_sys_set_half_size(libraw_data_t *lr, int value) {
    lr->params.half_size = value;
}

void libraw_sys_set_threshold(libraw_data_t *lr, float value) {
    lr->params.threshold = value;
}

void libraw_sys_set_med_passes(libraw_data_t *lr, int value) {
    lr->params.med_passes = value;
}

void libraw_sys_set_camera_wb_fallback_to_daylight(libraw_data_t *lr) {
    lr->rawparams.options |= LIBRAW_RAWOPTIONS_CAMERAWB_FALLBACK_TO_DAYLIGHT;
}

} // extern "C"
