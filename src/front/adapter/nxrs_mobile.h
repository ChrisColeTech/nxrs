/* The entry of a game folder's engine library (code/engine.dylib): docs/48-IOS-LAUNCHER-PLAN.md §4.3 and
   docs/LAUNCHER_CONTRACT.md, "iOS game folders". This file is the original; a host keeps a copy.

   A host (the mobile launcher, or the reference host `nxrs-build ios-host` writes) links nothing of nxrs: it
   brings the folder's code/ into its own storage, loads engine.dylib, looks the three functions up by name, and
   calls them on the main thread. */
#ifndef NXRS_MOBILE_H
#define NXRS_MOBILE_H

#include <stdint.h>

#define NXRS_MOBILE_INTERFACE 1

typedef struct nxrs_mobile_host {
    uint32_t size;                 /* sizeof(nxrs_mobile_host) as the caller compiled it */
    uint32_t interface;            /* NXRS_MOBILE_INTERFACE as the caller compiled it */
    void *view;                    /* UIView *: in a window, full screen, landscape; kept until the process ends */
    const char *data_dir;          /* the folder's data/ (on the drive, or in the container): readable for the whole run */
    const char *code_dir;          /* native: staged code/; portable: read-only program/ containing a32.tsv */
    const char *home_dir;          /* the per-user root: the save is <home_dir>/games/<program id>/save */
    const char *settings_file;     /* the game's .ini (created complete by the engine if missing) */
    const char *log_file;          /* the run's log; the engine keeps the previous one as <name>.prev.log */
    const char *cache_dir;         /* rebuildable files of this title (pipeline keys, shader recipes, the ASTC pack) */
    const char *files_dir;         /* what a desktop build writes beside the game: captures/, threads.txt, traces */
    const char *const *env;        /* "KEY=VALUE" switches for this run (what Documents/env.txt is to a game app) */
    uint32_t env_count;
    void (*ended)(void *context, int32_t code, const char *reason);
    void *context;
} nxrs_mobile_host;

/* Standalone player (docs/48A): linked directly, no engine or module dylibs.
   The folder is format 2; the host structure still uses interface 1. */
#define NXFRONT_PORTABLE_A32 33
int32_t nxfront_hosted_start(const nxrs_mobile_host *h, int32_t kind);

/* The three names an engine library exports. */
uint32_t nxrs_mobile_interface(void);                   /* the interface this library speaks */
int32_t  nxrs_mobile_start(const nxrs_mobile_host *h);  /* 0: started; else refused, the reason in log_file */
void     nxrs_mobile_stop(void);                        /* ask the game to end, as its menu's Quit does */

/* Their types, for a host that finds them with dlsym. */
typedef uint32_t (*nxrs_mobile_interface_fn)(void);
typedef int32_t (*nxrs_mobile_start_fn)(const nxrs_mobile_host *);
typedef void (*nxrs_mobile_stop_fn)(void);

#endif
