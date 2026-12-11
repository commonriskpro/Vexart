// native/vexart-rs/src/qos.rs
// Quality-of-service class of the frontend's background threads.

/// Mark the calling thread as latency-tolerant background work (macOS QoS class `UTILITY`),
/// so the scheduler may run it on efficiency cores and does not let it compete with the
/// frame thread for performance cores. No-op on other platforms.
///
/// Call it first thing on a thread the frame path does not wait for. If the call fails the
/// thread keeps the default class, which is only a missed saving, so the result is not
/// reported.
pub(crate) fn set_current_thread_utility() {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: `pthread_set_qos_class_self_np` only reads its two integer arguments and
        // changes the scheduling class of the calling thread; a relative priority of 0 is
        // the documented neutral value.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
        }
    }
}
