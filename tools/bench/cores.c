// Sample the process as a whole, including worker threads that have exited.
#include <libproc.h>
#include <mach/mach_time.h>
#include <stdint.h>
#include <sys/resource.h>

int core_times(int pid, uint64_t *times) {
    struct rusage_info_v6 info;
    if (proc_pid_rusage(pid, RUSAGE_INFO_V6, (rusage_info_t *)&info)) return -1;
    if (info.ri_user_time < info.ri_user_ptime) return -1;
    mach_timebase_info_data_t tick;
    if (mach_timebase_info(&tick) != 0) return -1;
    times[0] = info.ri_user_ptime * tick.numer / tick.denom;
    times[1] = (info.ri_user_time - info.ri_user_ptime) * tick.numer / tick.denom;
    return 0;
}
