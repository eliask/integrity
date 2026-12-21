/* ConPTY input-string repro. Build: x86_64-w64-mingw32-gcc -O2 -o repro.exe repro.c
 *   repro.exe [PATH\TO\conpty.dll]     host = that conpty.dll (with its OpenConsole.exe beside it); default: the inbox console host
 * Writes ESC _ / ESC P / ESC ] : frames of filler letters, terminated by ESC \, into the pseudoconsole's INPUT
 * pipe, with a console program (this exe, "--record") reading console input in VT mode, and prints how many of the
 * frame's bytes the program received and whether the first byte (ESC) was among them. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef HRESULT (WINAPI *Create)(COORD, HANDLE, HANDLE, DWORD, void **);
typedef void (WINAPI *Close)(void *);
static HANDLE out_read;

static DWORD WINAPI drain(LPVOID x) { char b[4096]; DWORD n; (void)x; while (ReadFile(out_read, b, sizeof b, &n, NULL) && n); return 0; }

static int record(const char *log) {            /* child: the console program that reads the input */
    HANDLE in = GetStdHandle(STD_INPUT_HANDLE);
    if (!SetConsoleMode(in, ENABLE_VIRTUAL_TERMINAL_INPUT)) return 3;
    FILE *f = fopen(log, "wb"); if (!f) return 4;
    static char buf[65536]; DWORD n;
    while (ReadFile(in, buf, sizeof buf, &n, NULL)) { fwrite(buf, 1, n, f); fflush(f); }
    return 0;
}

static long filesize(const char *p) { FILE *f = fopen(p, "rb"); long n = -1; if (f) { fseek(f, 0, SEEK_END); n = ftell(f); fclose(f); } return n; }

int main(int argc, char **argv) {
    if (argc >= 3 && !strcmp(argv[1], "--record")) return record(argv[2]);
    const char *dllname = argc > 1 ? argv[1] : NULL;
    HMODULE dll = dllname ? LoadLibraryA(dllname) : GetModuleHandleA("kernel32.dll");
    Create create = dll ? (Create)(void *)GetProcAddress(dll, "CreatePseudoConsole") : NULL;
    Close close = dll ? (Close)(void *)GetProcAddress(dll, "ClosePseudoConsole") : NULL;
    if (!create) { fprintf(stderr, "no CreatePseudoConsole\n"); return 2; }
    char self[MAX_PATH], tmp[MAX_PATH], log[MAX_PATH], cmd[2 * MAX_PATH + 32];
    GetModuleFileNameA(NULL, self, sizeof self); GetTempPathA(sizeof tmp, tmp);
    snprintf(log, sizeof log, "%sconpty-repro-%lu.bin", tmp, (unsigned long)GetCurrentProcessId());
    snprintf(cmd, sizeof cmd, "\"%s\" --record \"%s\"", self, log);
    HANDLE in_r, in_w, out_w; CreatePipe(&in_r, &in_w, NULL, 0); CreatePipe(&out_read, &out_w, NULL, 0);
    void *con; COORD sz = {100, 30};
    if (create(sz, in_r, out_w, 0, &con) != S_OK) return 3;
    CreateThread(NULL, 0, drain, NULL, 0, NULL);
    STARTUPINFOEXW si = {0}; si.StartupInfo.cb = sizeof si; si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = si.StartupInfo.hStdOutput = si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    SIZE_T n = 0; InitializeProcThreadAttributeList(NULL, 1, 0, &n); si.lpAttributeList = malloc(n);
    InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &n);
    UpdateProcThreadAttribute(si.lpAttributeList, 0, 0x00020016, con, sizeof con, NULL, NULL);
    wchar_t wcmd[2 * MAX_PATH + 32]; MultiByteToWideChar(CP_ACP, 0, cmd, -1, wcmd, 2 * MAX_PATH + 32);
    PROCESS_INFORMATION pi;
    if (!CreateProcessW(NULL, wcmd, NULL, NULL, FALSE, EXTENDED_STARTUPINFO_PRESENT, NULL, NULL, &si.StartupInfo, &pi)) return 4;
    for (int i = 0; filesize(log) < 0; i++) { if (i > 100) { fprintf(stderr, "recorder did not start\n"); return 6; } Sleep(50); }
    Sleep(500);
    static const char *kinds[] = {"APC", "DCS", "OSC"};
    static const char *heads[] = {"\x1b_", "\x1bP", "\x1b]:"};
    static const int sizes[] = {200, 255, 256, 257, 300, 1000, 4095, 4096, 4097, 5000, 70000};
    printf("host: %s\nkind   sent  received  first-byte-arrived  tail-is-ESC-backslash\n", dllname ? dllname : "inbox conhost");
    for (int k = 0; k < 3; k++) for (unsigned s = 0; s < sizeof sizes / sizeof *sizes; s++) {
        int total = sizes[s], hl = (int)strlen(heads[k]);
        char *fr = malloc(total + 8); memcpy(fr, heads[k], hl); memset(fr + hl, 'a', total - hl - 2);
        fr[total - 2] = 0x1b; fr[total - 1] = '\\';
        long before = filesize(log); DWORD w;
        for (int off = 0; off < total; off += w) if (!WriteFile(in_w, fr + off, total - off, &w, NULL)) return 5;
        Sleep(700);
        long got = filesize(log) - before;
        char *back = malloc(got + 1); FILE *f = fopen(log, "rb"); fseek(f, before, SEEK_SET); fread(back, 1, got, f); fclose(f);
        printf("%-4s %6d %9ld  %-18s  %s\n", kinds[k], total, got, got > 0 && back[0] == 0x1b ? "yes" : "no",
               got >= 2 && back[got - 2] == 0x1b && back[got - 1] == '\\' ? "yes" : "no");
        free(back); free(fr);
    }
    CloseHandle(in_w); close(con); TerminateProcess(pi.hProcess, 0); DeleteFileA(log);
    return 0;
}
