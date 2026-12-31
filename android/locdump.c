// Runs the asset helper (tools/locdump) on Android: starts the Mono runtime packed beside it in the app's library folder and runs
// locdump.dll. An app may only run programs from that folder, and Android only unpacks lib*.so there: this program is liblocdump.so and
// each .NET assembly lib<name>.dll.so (android/build.sh).
#include <dlfcn.h>
#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

typedef void *(*preload_fn)(void *name, char **path, void *data);

static char dir[PATH_MAX];
static void *(*assembly_open)(const char *file, int *status, int refonly);
static const char *(*assembly_name)(void *name);

static void *open_packed(const char *name) {
    char file[PATH_MAX];
    int status;
    if ((unsigned)snprintf(file, sizeof file, "%s/lib%s.dll.so", dir, name) >= sizeof file || access(file, R_OK)) return NULL;
    return assembly_open(file, &status, 0);
}

static void *preload(void *name, char **path, void *data) { return open_packed(assembly_name(name)); }

int main(int argc, char **argv) {
    ssize_t n = readlink("/proc/self/exe", dir, sizeof dir - 1);
    char file[PATH_MAX + 32];
    if (n <= 0 || !strrchr(dir, '/')) return 100;
    *strrchr(dir, '/') = 0;
    snprintf(file, sizeof file, "%s/libmonosgen-2.0.so", dir);
    void *mono = dlopen(file, RTLD_NOW | RTLD_GLOBAL);
    if (!mono) return fprintf(stderr, "locdump: %s\n", dlerror()), 101;
    int (*init)(int, const char **, const char **) = dlsym(mono, "monovm_initialize");
    void (*hook)(preload_fn, void *) = dlsym(mono, "mono_install_assembly_preload_hook");
    void *(*start)(const char *) = dlsym(mono, "mono_jit_init");
    int (*run)(void *, void *, int, char **) = dlsym(mono, "mono_jit_exec");
    assembly_open = dlsym(mono, "mono_assembly_open_full");
    assembly_name = dlsym(mono, "mono_assembly_name_get_name");
    if (!init || !hook || !start || !run || !assembly_open || !assembly_name) return fprintf(stderr, "locdump: %s\n", dlerror()), 102;
    const char *keys[] = {"NATIVE_DLL_SEARCH_DIRECTORIES", "System.Globalization.Invariant"}, *values[] = {dir, "true"};
    init(2, keys, values);
    hook(preload, NULL);
    void *domain = start("locdump"), *assembly = open_packed("locdump");
    if (!domain || !assembly) return fprintf(stderr, "locdump: the .NET runtime didn't start\n"), 103;
    int code = run(domain, assembly, argc, argv);
    fflush(NULL);
    _exit(code);
}
