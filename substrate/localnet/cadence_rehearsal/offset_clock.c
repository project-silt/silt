// Disposable Linux timing fixture. Compile the bounded offset into the test library.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#ifndef CLOCK_OFFSET_MS
#error "Specify a fixed millisecond offset for this rehearsal."
#endif
_Static_assert(CLOCK_OFFSET_MS >= -1000 && CLOCK_OFFSET_MS <= 1000, "offset out of range");

typedef int (*clock_read)(clockid_t, struct timespec *);
static clock_read system_clock;
static atomic_flag recorded = ATOMIC_FLAG_INIT;

__attribute__((constructor)) static void init_clock(void) {
    system_clock = (clock_read)dlsym(RTLD_NEXT, "clock_gettime");
}

int clock_gettime(clockid_t clock, struct timespec *value) {
    int status = system_clock ? system_clock(clock, value) : syscall(SYS_clock_gettime, clock, value);
    if (status != 0 || clock != CLOCK_REALTIME)
        return status;

    struct timespec original = *value;
    value->tv_nsec += CLOCK_OFFSET_MS * 1000000L;
    if (value->tv_nsec >= 1000000000L) {
        value->tv_nsec -= 1000000000L;
        value->tv_sec++;
    } else if (value->tv_nsec < 0) {
        value->tv_nsec += 1000000000L;
        value->tv_sec--;
    }
    if (!atomic_flag_test_and_set(&recorded)) {
        int fd = open("/tmp/silt-slot-clock-sample", O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
        if (fd >= 0) {
            dprintf(fd, "%ld %lld %ld %lld %ld\n", (long)getpid(), (long long)original.tv_sec,
                    original.tv_nsec, (long long)value->tv_sec, value->tv_nsec);
            close(fd);
        }
    }
    return status;
}
