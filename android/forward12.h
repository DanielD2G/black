#pragma once

// A local D3D12 frame can export its sync file on the driver's thread. The
// interval and flags arrive later, at Present. Keep these two operations in the
// same ring as the submissions: no one waits here for the GPU to finish.
typedef struct {
    int acquire;   // Only the driver touches this until it stops.
    int queued;    // The recording thread expects the driver to own the file.
    uint64_t sent; // End of the last send, before reading feedback or sending again.
} Forward12;

typedef struct {
    Forward12 *frame;
    PFN_vkGetSemaphoreFdKHR get;
    VkDevice device;
    VkSemaphore semaphore;
} Export12;

static void discard_export12(Forward12 *frame) {
    if (frame->acquire >= 0)
        close(frame->acquire);
    frame->acquire = -1;
}

static void play_Export12(Driver12 *d, VkCommandBuffer cmd, const void *data) {
    (void)cmd;
    const Export12 *op = data;
    // A list may draw on a finished back buffer again, withdrawing the frame.
    discard_export12(op->frame);
    VkSemaphoreGetFdInfoKHR info = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_GET_FD_INFO_KHR,
                                    .handleType = VK_EXTERNAL_SEMAPHORE_HANDLE_TYPE_SYNC_FD_BIT,
                                    .semaphore = op->semaphore};
    int fd;
    VkResult rc = op->get(op->device, &info, &fd);
    if (rc == VK_SUCCESS)
        op->frame->acquire = fd;
    else
        failed12(d, "vkGetSemaphoreFdKHR", rc);
}

static void forward_export12(Driver12 *d, Forward12 *frame, PFN_vkGetSemaphoreFdKHR get,
                             VkDevice device, VkSemaphore semaphore, VkFence ready) {
    Export12 *op = dictate12(d, VK_NULL_HANDLE, play_Export12, sizeof(*op));
    *op = (Export12){frame, get, device, semaphore};
    // Retirement may recycle the semaphore only once its payload has left it.
    post12(d, ready);
    show12(d);
    frame->queued = 1;
}

typedef struct {
    Forward12 *frame;
    BlackPresenter *presenter;
    LatencySample *sample;
    unsigned slot, interval, flags;
} Send12;

static void play_Send12(Driver12 *d, VkCommandBuffer cmd, const void *data) {
    (void)cmd;
    const Send12 *op = data;
    int fd = op->frame->acquire;
    if (op->sample) {
        op->sample->submitted = driver_clock12(CLOCK_MONOTONIC);
        op->sample->fd = fd; // The sample now owns it. The presenter borrows it.
        op->frame->acquire = -1;
    }
    int rc = black_present_submit_policy(op->presenter, op->slot, fd, op->interval, op->flags);
    discard_export12(op->frame);
    if (rc)
        failed12(d, "present", (VkResult)rc);
}

static int forward_send12(Driver12 *d, Forward12 *frame, BlackPresenter *presenter,
                          unsigned slot, unsigned interval, unsigned flags, LatencySample *sample) {
    Send12 *op = dictate12(d, VK_NULL_HANDLE, play_Send12, sizeof(*op));
    *op = (Send12){frame, presenter, sample, slot, interval, flags};
    frame->sent = d->write;
    frame->queued = 0;
    show12(d);
    return driver_error12(d);
}

// Sends and exports share one FIFO. Feedback needs its own send, even
// when the driver has not yet exported the next frame.
static int finish_through12(Driver12 *d, Forward12 *frame, uint64_t sent) {
    if (!sent || !frame->sent)
        return VK_SUCCESS;
    await_driver12(d, sent, UINT64_MAX, DRAIN_SEND12);
    if (sent == frame->sent)
        frame->sent = 0;
    return driver_error12(d);
}

static int finish_send12(Driver12 *d, Forward12 *frame) {
    return finish_through12(d, frame, frame->sent);
}
