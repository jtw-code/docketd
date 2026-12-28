// macOS main-process counters. Compile with cc tests/idle.c -o /tmp/docket-idle
#include <libproc.h>
#include <mach/mach_time.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc != 2) return 1;
    int pid = atoi(argv[1]);
    struct rusage_info_v0 a, b;
    mach_timebase_info_data_t scale;
    mach_timebase_info(&scale);
    if (proc_pid_rusage(pid, RUSAGE_INFO_V0, (rusage_info_t *)&a)) return 2;
    sleep(10);
    if (proc_pid_rusage(pid, RUSAGE_INFO_V0, (rusage_info_t *)&b)) return 2;
    double ticks = (b.ri_user_time - a.ri_user_time) + (b.ri_system_time - a.ri_system_time);
    printf("10 s: %.3f%% CPU, %llu interrupt wakeups, %llu package idle wakeups\n",
           ticks * scale.numer / scale.denom / 1e8,
           b.ri_interrupt_wkups - a.ri_interrupt_wkups, b.ri_pkg_idle_wkups - a.ri_pkg_idle_wkups);
}
