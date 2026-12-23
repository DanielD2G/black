// A private Mach endpoint established by the display process. Each ready image
// carries a send-once right to release its slot after the consumer is done.
#include <IOSurface/IOSurface.h>
#include <mach/mach.h>
#include <servers/bootstrap.h>

typedef struct {
    mach_msg_header_t header;
    mach_msg_body_t body;
    mach_msg_port_descriptor_t surface;
} BlackSurfaceMessage;

enum { BLACK_IMAGE = 0x424c4b, BLACK_RELEASE };

#ifdef VK_USE_PLATFORM_METAL_EXT
typedef struct {
    mach_port_t port, release;
    int busy;
} MetalSlot;

static mach_port_t display_port(const char *name) {
    mach_port_t display;
    if (strlen(name) >= BOOTSTRAP_MAX_NAME_LEN ||
        bootstrap_look_up(bootstrap_port, name, &display) != KERN_SUCCESS)
        return MACH_PORT_NULL;
    return display;
}

static VkResult export_surface(VkDevice device, VkImage image, MetalSlot *slot) {
    VkExportMetalIOSurfaceInfoEXT surface = {
        .sType = VK_STRUCTURE_TYPE_EXPORT_METAL_IO_SURFACE_INFO_EXT, .image = image};
    VkExportMetalObjectsInfoEXT objects = {
        .sType = VK_STRUCTURE_TYPE_EXPORT_METAL_OBJECTS_INFO_EXT, .pNext = &surface};
    vkExportMetalObjectsEXT(device, &objects);
    if (!surface.ioSurface)
        return VK_ERROR_INITIALIZATION_FAILED;
    slot->port = IOSurfaceCreateMachPort(surface.ioSurface);
    if (!MACH_PORT_VALID(slot->port) ||
        mach_port_allocate(mach_task_self(), MACH_PORT_RIGHT_RECEIVE, &slot->release) != KERN_SUCCESS)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    return VK_SUCCESS;
}

static void free_surface(MetalSlot *slot) {
    if (slot->port)
        mach_port_deallocate(mach_task_self(), slot->port);
    if (slot->release)
        mach_port_mod_refs(mach_task_self(), slot->release, MACH_PORT_RIGHT_RECEIVE, -1);
}

static VkResult send_surface(mach_port_t display, MetalSlot *slot) {
    BlackSurfaceMessage msg = {
        .header = {.msgh_bits = MACH_MSGH_BITS_COMPLEX |
                                MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, MACH_MSG_TYPE_MAKE_SEND_ONCE),
                   .msgh_remote_port = display, .msgh_local_port = slot->release, .msgh_id = BLACK_IMAGE},
        .body.msgh_descriptor_count = 1,
        .surface = {.name = slot->port, .disposition = MACH_MSG_TYPE_COPY_SEND,
                    .type = MACH_MSG_PORT_DESCRIPTOR}};
    if (slot->busy || mach_msg(&msg.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT, sizeof(msg),
                               0, MACH_PORT_NULL, 0, MACH_PORT_NULL) != MACH_MSG_SUCCESS)
        return VK_ERROR_SURFACE_LOST_KHR;
    slot->busy = 1;
    return VK_SUCCESS;
}

static VkResult acquire_surface(MetalSlot *slot) {
    if (!slot->busy)
        return VK_SUCCESS;
    struct { mach_msg_header_t header; mach_msg_trailer_t trailer; } msg;
    if (mach_msg(&msg.header, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0, sizeof(msg), slot->release,
                 5000, MACH_PORT_NULL) != MACH_MSG_SUCCESS || msg.header.msgh_id != BLACK_RELEASE)
        return VK_ERROR_SURFACE_LOST_KHR;
    slot->busy = 0;
    return VK_SUCCESS;
}
#endif
