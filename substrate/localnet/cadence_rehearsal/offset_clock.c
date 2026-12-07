// Disposable Linux timing fixture. Only CLOCK_REALTIME in the selected node process is offset.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdatomic.h>
#include <stdio.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

#ifndef CLOCK_OFFSET_MS
#error "Specify a millisecond magnitude for this rehearsal."
#endif
_Static_assert(CLOCK_OFFSET_MS > 0 && CLOCK_OFFSET_MS <= 1000, "offset out of range");

typedef int (*clock_read)(clockid_t, struct timespec *);
static clock_read system_clock;
static const volatile unsigned char *direction;
static atomic_flag recorded_positive = ATOMIC_FLAG_INIT;
static atomic_flag recorded_negative = ATOMIC_FLAG_INIT;

__attribute__((constructor)) static void init_clock(void) {
    system_clock = (clock_read)dlsym(RTLD_NEXT, "clock_gettime");
    int fd = open("/tmp/silt-slot-clock-direction", O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return;
    void *shared = mmap(NULL, 1, PROT_READ, MAP_SHARED, fd, 0);
    if (shared != MAP_FAILED)
        direction = shared;
    close(fd);
}

int clock_gettime(clockid_t clock, struct timespec *value) {
    int status = system_clock ? system_clock(clock, value) : syscall(SYS_clock_gettime, clock, value);
    if (status != 0 || clock != CLOCK_REALTIME || !direction)
        return status;
    unsigned char sign = *direction;
    if (sign != '+' && sign != '-')
        return status;
    long offset_ns = (sign == '+' ? CLOCK_OFFSET_MS : -CLOCK_OFFSET_MS) * 1000000L;
    struct timespec original = *value;
    value->tv_nsec += offset_ns;
    if (value->tv_nsec >= 1000000000L) {
        value->tv_nsec -= 1000000000L;
        value->tv_sec++;
    } else if (value->tv_nsec < 0) {
        value->tv_nsec += 1000000000L;
        value->tv_sec--;
    }
    atomic_flag *recorded = sign == '+' ? &recorded_positive : &recorded_negative;
    if (!atomic_flag_test_and_set(recorded)) {
        const char *path = sign == '+' ? "/tmp/silt-slot-clock-fast-sample" : "/tmp/silt-slot-clock-slow-sample";
        int fd = open(path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
        if (fd >= 0) {
            dprintf(fd, "%ld %lld %ld %lld %ld\n", (long)getpid(), (long long)original.tv_sec,
                    original.tv_nsec, (long long)value->tv_sec, value->tv_nsec);
            close(fd);
        }
    }
    return status;
}
