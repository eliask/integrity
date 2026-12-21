/* A console program that writes the bytes of FILE to its console output, whole or in CHUNK-byte writes, then
 * lingers so the console host can flush.  emit.exe FILE CHUNK   (CHUNK 0 = one write) */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
int main(int argc, char **argv) {
    if (argc < 3) return 2;
    HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE);
    DWORD mode; if (GetConsoleMode(out, &mode)) SetConsoleMode(out, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
    FILE *f = fopen(argv[1], "rb"); if (!f) return 3;
    static char buf[1 << 20]; size_t n = fread(buf, 1, sizeof buf, f); fclose(f);
    size_t chunk = (size_t)atoi(argv[2]); if (!chunk) chunk = n;
    Sleep(1500);
    for (size_t off = 0; off < n; ) { size_t k = n - off < chunk ? n - off : chunk; DWORD w; if (!WriteFile(out, buf + off, (DWORD)k, &w, NULL)) return 4; off += w; }
    Sleep(2500);
    return 0;
}
