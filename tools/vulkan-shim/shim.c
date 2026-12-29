// A libvulkan.so that sends every call to the driver that BLACK_VULKAN_DRIVER
// names, to measure the same program on two drivers. It is not part of Black:
// it only exists where LD_LIBRARY_PATH finds it before the library of the
// system. It never falls back to that one: without the driver, or if the driver
// gives no device, the process ends with the code 86. See build and push.
//
// The driver is a file with one of the entries below, in this order.
//   HMI                        an Android driver, opened as the system does
//   vk_icdGetInstanceProcAddr  a driver of the Khronos loader
//   vkGetInstanceProcAddr      a loader, as /system/lib64/libvulkan.so
//
// `build --static` makes the archive that BLACK_VULKAN_SHIM links into a Black
// for measurements inside an app. There the driver may be a file that nobody may
// run, so it goes through memory, and BLACK_VULKAN_OPTIONS=A=1,B=2 sets the
// variables that a launcher does not pass on.
//
// Each exported command is three instructions that jump through its slot, see
// build. A slot starts in vkshim_missing, gets the function of the instance,
// and then the one of the device, that goes straight to the driver.
//
// At the end it says how many shader modules it saw and a sum of their code,
// whatever their order, to know that two drivers compiled the same SPIR-V.
#define _GNU_SOURCE
#include <android/dlext.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/sendfile.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>
#include <vulkan/vulkan.h>

struct Hal;

// The interface of an Android driver, hardware/hwvulkan.h of the platform.
typedef struct Module {
    uint32_t tag;
    uint16_t module_version, hal_version;
    const char *id, *name, *author;
    struct {
        int (*open)(const struct Module *module, const char *id, struct Hal **out);
    } *methods;
    void *library;
    uint64_t reserved[25];
} Module;

typedef struct Hal {
    uint32_t tag, version;
    Module *module;
    uint64_t reserved[12];
    int (*close)(struct Hal *hal);
    PFN_vkEnumerateInstanceExtensionProperties EnumerateInstanceExtensionProperties;
    PFN_vkCreateInstance CreateInstance;
    PFN_vkGetInstanceProcAddr GetInstanceProcAddr;
} Hal;

#define LOG(...) fprintf(stderr, "vulkan driver: " __VA_ARGS__)

extern const char *const vkshim_names[];
extern const unsigned vkshim_count;
extern _Atomic(void *) vkshim_slots[];

static struct {
    const char *path, *entry;
    Hal *hal;
    PFN_vkGetInstanceProcAddr get;
    PFN_vkGetDeviceProcAddr device_get;
    VkInstance instance;
} driver;
static pthread_once_t opened = PTHREAD_ONCE_INIT;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;

static _Noreturn void stop(void) {
    fflush(NULL);
    _exit(86); // Nothing else ends a run with this code.
}

__attribute__((used, visibility("hidden"))) _Noreturn void vkshim_missing(unsigned index) {
    LOG("%s is not in %s\n", vkshim_names[index], driver.path ? driver.path : "a driver that is not open yet");
    stop();
}

// A copy in memory of a file that lies where nothing may be executed.
static void *open_copy(const char *path) {
    struct stat info;
    int from = open(path, O_RDONLY | O_CLOEXEC), to = (int)syscall(SYS_memfd_create, "driver", MFD_CLOEXEC);
    int ok = from >= 0 && to >= 0 && !fstat(from, &info);
    for (off_t at = 0; ok && at < info.st_size;)
        ok = sendfile(to, from, &at, (size_t)(info.st_size - at)) > 0;
    const android_dlextinfo ext = {.flags = ANDROID_DLEXT_USE_LIBRARY_FD, .library_fd = to};
    void *library = ok ? android_dlopen_ext(path, RTLD_NOW | RTLD_LOCAL, &ext) : NULL;
    if (from >= 0)
        close(from);
    if (to >= 0)
        close(to);
    return library;
}

static void set_options(void) {
    const char *list = getenv("BLACK_VULKAN_OPTIONS");
    char *copy = list ? strdup(list) : NULL, *rest = NULL;
    for (char *item = copy ? strtok_r(copy, ",", &rest) : NULL; item; item = strtok_r(NULL, ",", &rest)) {
        char *value = strchr(item, '=');
        if (!value)
            continue;
        *value = 0;
        setenv(item, value + 1, 1);
        LOG("option %s=%s\n", item, value + 1);
    }
    free(copy);
}

// Vendor libraries live in a namespace of their own.
static void *open_library(const char *path) {
    void *library = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (library)
        return library;
    const char *error = dlerror();
    char first[512];
    snprintf(first, sizeof(first), "%s", error ? error : "?");
    if ((library = open_copy(path)))
        return library;
    void *support = dlopen("libvndksupport.so", RTLD_NOW);
    void *(*load)(const char *, int) = support ? (void *(*)(const char *, int))dlsym(support, "android_load_sphal_library") : NULL;
    if (load && (library = load(path, RTLD_NOW | RTLD_LOCAL)))
        return library;
    error = load ? dlerror() : NULL;
    LOG("cannot load %s: %s%s%s\n", path, first, error ? " | " : "", error ? error : "");
    stop();
}

static _Atomic uint64_t modules, module_bytes, module_sum;

static void report_modules(void) {
    LOG("%llu shader modules, %llu bytes, sum=%016llx\n", (unsigned long long)modules,
        (unsigned long long)module_bytes, (unsigned long long)module_sum);
}

static void open_driver(void) {
    atexit(report_modules); // The destructors of a library do not run at the exit here.
    driver.path = getenv("BLACK_VULKAN_DRIVER");
    if (!driver.path || driver.path[0] != '/') {
        LOG("BLACK_VULKAN_DRIVER has to name a file, from the root\n");
        stop();
    }
    set_options();
    void *library = open_library(driver.path);
    Module *module = dlsym(library, "HMI");
    if (module) {
        driver.entry = "HMI";
        if (strcmp(module->id, "vulkan") || module->methods->open(module, "vk0", &driver.hal) || !driver.hal) {
            LOG("%s does not open\n", driver.path);
            stop();
        }
        driver.get = driver.hal->GetInstanceProcAddr;
    } else if ((driver.get = (PFN_vkGetInstanceProcAddr)dlsym(library, "vk_icdGetInstanceProcAddr"))) {
        driver.entry = "vk_icdGetInstanceProcAddr";
    } else if ((driver.get = (PFN_vkGetInstanceProcAddr)dlsym(library, "vkGetInstanceProcAddr"))) {
        driver.entry = "vkGetInstanceProcAddr";
    } else {
        LOG("%s is not a Vulkan driver\n", driver.path);
        stop();
    }
    Dl_info self, other;
    if (dladdr((void *)driver.get, &other) && dladdr((void *)open_driver, &self) && self.dli_fbase == other.dli_fbase) {
        LOG("%s is this same file\n", driver.path);
        stop();
    }
    LOG("%s opened through %s\n", driver.path, driver.entry);
}

static void *global(const char *name) {
    pthread_once(&opened, open_driver);
    return (void *)driver.get(NULL, name);
}

VkResult shim_vkEnumerateInstanceLayerProperties(uint32_t *count, VkLayerProperties *out) {
    (void)out;
    *count = 0;
    return VK_SUCCESS;
}

VkResult shim_vkEnumerateDeviceLayerProperties(VkPhysicalDevice physical, uint32_t *count,
                                                       VkLayerProperties *out) {
    (void)physical, (void)out;
    *count = 0;
    return VK_SUCCESS;
}

VkResult shim_vkEnumerateInstanceVersion(uint32_t *version) {
    PFN_vkEnumerateInstanceVersion call = (PFN_vkEnumerateInstanceVersion)global("vkEnumerateInstanceVersion");
    *version = VK_API_VERSION_1_0;
    return call ? call(version) : VK_SUCCESS;
}

VkResult shim_vkEnumerateInstanceExtensionProperties(const char *layer, uint32_t *count, VkExtensionProperties *out) {
    pthread_once(&opened, open_driver);
    PFN_vkEnumerateInstanceExtensionProperties call = driver.hal ? driver.hal->EnumerateInstanceExtensionProperties :
        (PFN_vkEnumerateInstanceExtensionProperties)driver.get(NULL, "vkEnumerateInstanceExtensionProperties");
    return call(layer, count, out);
}

static int hooked(const char *name, void **out);

static void fill(VkDevice device) {
    static void **last;
    if (!last && !(last = calloc(vkshim_count, sizeof(*last))))
        stop();
    for (unsigned i = 0; i < vkshim_count; ++i) {
        void *found;
        if (hooked(vkshim_names[i], &found))
            continue;
        void *general = (void *)driver.get(driver.instance, vkshim_names[i]);
        void *direct = device ? (void *)driver.device_get(device, vkshim_names[i]) : NULL;
        void *now = atomic_load_explicit(&vkshim_slots[i], memory_order_relaxed);
        // A second device may have other functions. The general one takes both.
        if (!direct || (last[i] && last[i] != direct))
            found = general ? general : direct;
        else
            found = last[i] = direct;
        if (found && found != now)
            atomic_store_explicit(&vkshim_slots[i], found, memory_order_release);
    }
}

VkResult shim_vkCreateInstance(const VkInstanceCreateInfo *info, const VkAllocationCallbacks *alloc, VkInstance *out) {
    pthread_once(&opened, open_driver);
    PFN_vkCreateInstance call = driver.hal ? driver.hal->CreateInstance :
        (PFN_vkCreateInstance)driver.get(NULL, "vkCreateInstance");
    VkResult rc = call(info, alloc, out);
    if (rc) {
        LOG("%s creates no instance, VkResult %d\n", driver.path, rc);
        stop();
    }
    pthread_mutex_lock(&lock);
    driver.instance = *out;
    driver.device_get = (PFN_vkGetDeviceProcAddr)driver.get(*out, "vkGetDeviceProcAddr");
    fill(VK_NULL_HANDLE);
    pthread_mutex_unlock(&lock);
    return rc;
}

VkResult shim_vkEnumeratePhysicalDevices(VkInstance instance, uint32_t *count, VkPhysicalDevice *out) {
    VkResult rc = ((PFN_vkEnumeratePhysicalDevices)driver.get(instance, "vkEnumeratePhysicalDevices"))(instance, count, out);
    if (rc < 0 || !*count) {
        LOG("%s has no device here, VkResult %d\n", driver.path, rc);
        stop();
    }
    return rc;
}

// What the driver says of itself, so that a measurement has the right name.
static void report(VkPhysicalDevice physical) {
    VkPhysicalDeviceDriverProperties name = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES};
    VkPhysicalDeviceProperties2 props = {.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &name};
    PFN_vkGetPhysicalDeviceProperties2 get = (PFN_vkGetPhysicalDeviceProperties2)
        driver.get(driver.instance, "vkGetPhysicalDeviceProperties2");
    if (!get)
        get = (PFN_vkGetPhysicalDeviceProperties2)driver.get(driver.instance, "vkGetPhysicalDeviceProperties2KHR");
    if (get)
        get(physical, &props);
    else
        ((PFN_vkGetPhysicalDeviceProperties)driver.get(driver.instance, "vkGetPhysicalDeviceProperties"))(
            physical, &props.properties);
    LOG("in use \"%s\" \"%s\" id=%d on \"%s\" version=0x%x api=%u.%u.%u file=%s\n",
        name.driverName[0] ? name.driverName : "?", name.driverInfo, name.driverID, props.properties.deviceName,
        props.properties.driverVersion, VK_API_VERSION_MAJOR(props.properties.apiVersion),
        VK_API_VERSION_MINOR(props.properties.apiVersion), VK_API_VERSION_PATCH(props.properties.apiVersion), driver.path);
}

VkResult shim_vkCreateDevice(VkPhysicalDevice physical, const VkDeviceCreateInfo *info,
                             const VkAllocationCallbacks *alloc, VkDevice *out) {
    report(physical);
    VkResult rc = ((PFN_vkCreateDevice)driver.get(driver.instance, "vkCreateDevice"))(physical, info, alloc, out);
    if (rc) {
        LOG("%s creates no device, VkResult %d, %u extensions:", driver.path, rc, info->enabledExtensionCount);
        for (uint32_t i = 0; i < info->enabledExtensionCount; ++i)
            fprintf(stderr, " %s", info->ppEnabledExtensionNames[i]);
        fputc('\n', stderr);
        stop();
    }
    pthread_mutex_lock(&lock);
    fill(*out);
    pthread_mutex_unlock(&lock);
    return rc;
}

VkResult shim_vkCreateShaderModule(VkDevice device, const VkShaderModuleCreateInfo *info,
                                   const VkAllocationCallbacks *alloc, VkShaderModule *out) {
    uint64_t sum = info->codeSize;
    for (size_t i = 0; i < info->codeSize / 4; ++i) {
        sum = (sum ^ info->pCode[i]) * 0x9e3779b97f4a7c15;
        sum ^= sum >> 29;
    }
    atomic_fetch_add_explicit(&modules, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&module_bytes, info->codeSize, memory_order_relaxed);
    atomic_fetch_add_explicit(&module_sum, sum, memory_order_relaxed);
    static _Atomic(PFN_vkCreateShaderModule) call;
    PFN_vkCreateShaderModule found = atomic_load_explicit(&call, memory_order_relaxed);
    if (!found) {
        found = (PFN_vkCreateShaderModule)driver.get(driver.instance, "vkCreateShaderModule");
        atomic_store_explicit(&call, found, memory_order_relaxed);
    }
    return found(device, info, alloc, out);
}

PFN_vkVoidFunction shim_vkGetDeviceProcAddr(VkDevice device, const char *name) {
    if (!strcmp(name, "vkGetDeviceProcAddr"))
        return (PFN_vkVoidFunction)shim_vkGetDeviceProcAddr;
    if (!strcmp(name, "vkCreateShaderModule"))
        return (PFN_vkVoidFunction)shim_vkCreateShaderModule;
    return driver.device_get(device, name);
}

PFN_vkVoidFunction shim_vkGetInstanceProcAddr(VkInstance instance, const char *name) {
    void *found;
    if (hooked(name, &found))
        return (PFN_vkVoidFunction)found;
    pthread_once(&opened, open_driver);
    return driver.get(instance, name);
}

static int hooked(const char *name, void **out) {
#define HOOK(f) if (!strcmp(name, #f)) return *out = (void *)shim_##f, 1
    HOOK(vkGetInstanceProcAddr);
    HOOK(vkGetDeviceProcAddr);
    HOOK(vkCreateInstance);
    HOOK(vkCreateDevice);
    HOOK(vkCreateShaderModule);
    HOOK(vkEnumeratePhysicalDevices);
    HOOK(vkEnumerateInstanceVersion);
    HOOK(vkEnumerateInstanceExtensionProperties);
    HOOK(vkEnumerateInstanceLayerProperties);
    HOOK(vkEnumerateDeviceLayerProperties);
#undef HOOK
    return 0;
}
