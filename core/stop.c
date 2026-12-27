// The descriptor is borrowed unchanged until the synchronous call returns.
// Only the Rust AtomicBool it names can change. Poll one byte with the
// same atomic width and ordering as AtomicBool::load(Ordering::Relaxed).
#include <stdint.h>

struct ad_core_StopToken {
    const uint8_t *flag;
};

uint8_t poll_stop(const struct ad_core_StopToken *stop) {
    if (!stop || !stop->flag) return 1;
    return __atomic_load_n(stop->flag, __ATOMIC_RELAXED);
}
