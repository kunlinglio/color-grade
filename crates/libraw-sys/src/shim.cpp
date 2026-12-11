#include <libraw/libraw.h>

extern "C" {

int libraw_sys_process(libraw_data_t *lr) {
    try {
        return libraw_dcraw_process(lr);
    } catch (...) {
        return LIBRAW_UNSPECIFIED_ERROR;
    }
}

} // extern "C"
