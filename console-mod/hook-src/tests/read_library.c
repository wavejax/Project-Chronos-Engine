/* Open every menu and folder of a library with the code the console uses.
 *
 *   cc -O2 -Wall -I.. read_library.c -o read_library && ./read_library USB/library
 *
 * Fails with the same message the console would show. */
#define _GNU_SOURCE
#include <time.h>
#include "catalog_library.h"

static unsigned games, folders, most_entries, most_nodes, most_text;
static double slowest;

static int open_folder(const char *library, const char *lineup, const char *folder)
{
    struct timespec from, to;
    clock_gettime(CLOCK_MONOTONIC, &from);
    struct catalog_snapshot *s = catalog_read_folder(library, lineup, folder);
    clock_gettime(CLOCK_MONOTONIC, &to);
    double ms = (to.tv_sec - from.tv_sec) * 1e3 + (to.tv_nsec - from.tv_nsec) / 1e6;
    if (ms > slowest) slowest = ms;
    if (!s || s->error[0]) {
        fprintf(stderr, "%s/%s: %s\n", lineup, folder, s ? s->error : "out of memory");
        catalog_snapshot_free(s);
        return 1;
    }
    games += s->playable_count;
    if (s->count > most_entries) most_entries = s->count;
    if (s->json.node_count > most_nodes) most_nodes = s->json.node_count;
    if (s->json.string_size > most_text) most_text = s->json.string_size;
    int failed = 0;
    for (unsigned i = 0; i < s->count; ++i)
        if (s->entries[i].role == CATALOG_FOLDER) {
            ++folders;
            failed |= open_folder(library, lineup, catalog_json_string(&s->json, s->entries[i].name));
        }
    catalog_snapshot_free(s);
    return failed;
}

int main(int argc, char **argv)
{
    if (argc != 2) { fprintf(stderr, "usage: %s USB/library\n", argv[0]); return 2; }
    int failed = open_folder(argv[1], "jp", "_root") | open_folder(argv[1], "us", "_root");
    printf("%u games in %u folders; largest folder %u of %u entries, %u of %u values, %u of %u bytes of text; slowest read %.1f ms\n",
           games, folders, most_entries, CATALOG_MAX_ENTRIES, most_nodes, CATALOG_JSON_MAX_NODES,
           most_text, CATALOG_JSON_MAX_BYTES, slowest);
    return failed;
}
