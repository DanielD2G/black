#pragma once

#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

// The allocation stays alive until the check completes. No pointer to a
// job may be used after publishing its result under the mutex.
typedef struct TwinCheck12 {
    struct TwinCheck12 *next;
    void *candidate;
    size_t size;
    int found, done;
} TwinCheck12;

typedef struct TwinChecks12 {
    pthread_t thread;
    pthread_mutex_t mutex;
    pthread_cond_t work, ready;
    TwinCheck12 *head;
    int stop, drain;
} TwinChecks12;

// Match only a whole GPU mapping. Ignore addresses belonging to a different
// allocation, prefixes of names and partial lines in a long pathname.
static void read_twins12(FILE *f, TwinCheck12 *list) {
    char line[1024];
    int fragment = 0;
    while (fgets(line, sizeof(line), f)) {
        int skip = fragment;
        fragment = strchr(line, '\n') == NULL;
        if (skip || fragment)
            continue;
        const char *path = strchr(line, '/');
        if (!path || strncmp(path, "/dev/kgsl", 9) || !strchr("-0123456789\n ", path[9]))
            continue;
        char *e;
        unsigned long long start = strtoull(line, &e, 16);
        if (e == line || *e != '-')
            continue;
        unsigned long long end = strtoull(e + 1, &e, 16);
        if (*e != ' ' || end <= start)
            continue;
        for (TwinCheck12 *j = list; j; j = j->next) {
            if (start == (uintptr_t)j->candidate && end - start == j->size)
                j->found = 1;
        }
    }
    for (TwinCheck12 *j = list; j; j = j->next) {
        if (ferror(f))
            j->found = 0;
        for (TwinCheck12 *k = j->next; k; k = k->next)
            if (j->candidate == k->candidate)
                j->found = k->found = 0;
    }
}

static void scan_twins12(TwinCheck12 *jobs) {
    FILE *f = fopen("/proc/self/maps", "re");
    if (f) {
        read_twins12(f, jobs);
        fclose(f);
    }
}

static void *check_twins12(void *arg) {
    TwinChecks12 *q = arg;
    pthread_mutex_lock(&q->mutex);
    for (;;) {
        while (!q->head && !q->stop)
            pthread_cond_wait(&q->work, &q->mutex);
        if (!q->head && q->stop)
            break;
        // Give nearby allocations a chance to join. An imminent release
        // drains the list immediately and never waits for the timeout.
        struct timespec until;
        clock_gettime(CLOCK_REALTIME, &until);
        until.tv_nsec += 4000000;
        if (until.tv_nsec >= 1000000000) {
            until.tv_sec++;
            until.tv_nsec -= 1000000000;
        }
        while (!q->stop && !q->drain && !pthread_cond_timedwait(&q->work, &q->mutex, &until)) {}
        TwinCheck12 *jobs = q->head;
        q->head = NULL;
        q->drain = 0;
        pthread_mutex_unlock(&q->mutex);
        scan_twins12(jobs);
        pthread_mutex_lock(&q->mutex);
        while (jobs) {
            jobs->done = 1;
            jobs = jobs->next;
        }
        pthread_cond_broadcast(&q->ready);
    }
    pthread_mutex_unlock(&q->mutex);
    return NULL;
}

static TwinChecks12 *start_twins12(void) {
    TwinChecks12 *q = calloc(1, sizeof(*q));
    if (!q)
        return NULL;
    if (pthread_mutex_init(&q->mutex, NULL))
        goto discard;
    if (pthread_cond_init(&q->work, NULL))
        goto mutex;
    if (pthread_cond_init(&q->ready, NULL))
        goto work;
    if (!pthread_create(&q->thread, NULL, check_twins12, q))
        return q;
    pthread_cond_destroy(&q->ready);
work:
    pthread_cond_destroy(&q->work);
mutex:
    pthread_mutex_destroy(&q->mutex);
discard:
    free(q);
    return NULL;
}

static void stop_twins12(TwinChecks12 *q) {
    if (!q)
        return;
    pthread_mutex_lock(&q->mutex);
    q->stop = 1;
    pthread_cond_signal(&q->work);
    pthread_mutex_unlock(&q->mutex);
    pthread_join(q->thread, NULL);
    pthread_cond_destroy(&q->ready);
    pthread_cond_destroy(&q->work);
    pthread_mutex_destroy(&q->mutex);
    free(q);
}

static void submit_twin12(TwinChecks12 *q, TwinCheck12 *job) {
    if (!q) {
        scan_twins12(job);
        job->done = 1;
        return;
    }
    pthread_mutex_lock(&q->mutex);
    job->next = q->head;
    q->head = job;
    if (!job->next)
        pthread_cond_signal(&q->work);
    pthread_mutex_unlock(&q->mutex);
}

static void *confirmed_twin12(TwinChecks12 *q, TwinCheck12 *job) {
    if (q) {
        pthread_mutex_lock(&q->mutex);
        if (!job->done) {
            q->drain = 1;
            pthread_cond_signal(&q->work);
            while (!job->done)
                pthread_cond_wait(&q->ready, &q->mutex);
        }
        pthread_mutex_unlock(&q->mutex);
    }
    return job->done && job->found ? job->candidate : NULL;
}
