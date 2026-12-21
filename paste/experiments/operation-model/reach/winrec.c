/* A Windows console recorder for isolating arm C's losses (driver.py --isolate).
 *   winrec.exe LOG SECONDS
 * Reads console input as virtual-terminal bytes (no line input, echo or processing) and appends them to LOG
 * until SECONDS pass. Hosted by conpty.exe in place of wsl.exe, it shows what the pseudoconsole itself hands a
 * Windows program, without wsl.exe in the path. It only records; nothing it reads is interpreted. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>

static DWORD WINAPI timer(LPVOID seconds) {
    Sleep((DWORD)(UINT_PTR)seconds * 1000);
    ExitProcess(0);
}

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    HANDLE in = GetStdHandle(STD_INPUT_HANDLE);
    SetConsoleCP(CP_UTF8);
    if (!SetConsoleMode(in, ENABLE_VIRTUAL_TERMINAL_INPUT)) return 3;
    FILE *log = fopen(argv[1], "wb");
    if (!log) return 4;
    CreateThread(NULL, 0, timer, (LPVOID)(UINT_PTR)atoi(argv[2]), 0, NULL);
    static char buf[65536];
    DWORD n;
    while (ReadFile(in, buf, sizeof buf, &n, NULL)) {
        fwrite(buf, 1, n, log);
        fflush(log);
    }
    return 0;
}
