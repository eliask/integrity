/* The Windows pseudoconsole instrument for the reach test (arm C).
 *   conpty.exe DLL OUTLOG INLOG PIDFILE COLS ROWS COMMAND-LINE
 * Creates a pseudoconsole the way WezTerm 20240203 does (pty/src/win/psuedocon.rs: flags RESIZE_QUIRK |
 * WIN32_INPUT_MODE, stdio handles set invalid, EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT),
 * from DLL (a conpty.dll path, or "kernel32" for the inbox console host), and runs COMMAND-LINE in it.
 * Records on stdin, [u32 little-endian length][bytes], are written to the pseudoconsole's input pipe and appended
 * to INLOG; everything read from its output pipe is appended to OUTLOG. A zero length closes the pseudoconsole.
 * The command line is the test's own recorder under wsl.exe; no payload is ever on a command line. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef HRESULT (WINAPI *Create)(COORD, HANDLE, HANDLE, DWORD, void **);
typedef void (WINAPI *Close)(void *);
static HANDLE out_read;
static FILE *outlog;

static DWORD WINAPI drain(LPVOID unused) {
    (void)unused;
    static char buf[65536];
    DWORD n;
    while (ReadFile(out_read, buf, sizeof buf, &n, NULL) && n) { fwrite(buf, 1, n, outlog); fflush(outlog); }
    return 0;
}

static int readall(HANDLE h, void *p, DWORD n) {
    char *c = p; DWORD k;
    while (n) { if (!ReadFile(h, c, n, &k, NULL) || !k) return 0; c += k; n -= k; }
    return 1;
}

int main(int argc, char **argv) {
    if (argc < 8) return 2;
    HMODULE dll = strcmp(argv[1], "kernel32") ? LoadLibraryA(argv[1]) : GetModuleHandleA("kernel32.dll");
    Create create = dll ? (Create)(void *)GetProcAddress(dll, "CreatePseudoConsole") : NULL;
    Close close = dll ? (Close)(void *)GetProcAddress(dll, "ClosePseudoConsole") : NULL;
    if (!create || !close) { fprintf(stderr, "no CreatePseudoConsole in %s\n", argv[1]); return 3; }
    outlog = fopen(argv[2], "wb");
    FILE *inlog = fopen(argv[3], "wb"), *pidf = fopen(argv[4], "wb");
    HANDLE in_read, in_write, out_write;
    CreatePipe(&in_read, &in_write, NULL, 0);
    CreatePipe(&out_read, &out_write, NULL, 0);
    COORD size = {(SHORT)atoi(argv[5]), (SHORT)atoi(argv[6])};
    void *con = NULL;
    HRESULT hr = create(size, in_read, out_write, 0x2 | 0x4, &con);   /* RESIZE_QUIRK | WIN32_INPUT_MODE */
    if (hr != S_OK) { fprintf(stderr, "CreatePseudoConsole: 0x%lx\n", (unsigned long)hr); return 4; }
    CloseHandle(in_read);
    CloseHandle(out_write);
    HANDLE reader = CreateThread(NULL, 0, drain, NULL, 0, NULL);

    STARTUPINFOEXW si = {0};
    si.StartupInfo.cb = sizeof si;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = si.StartupInfo.hStdOutput = si.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    SIZE_T n = 0;
    InitializeProcThreadAttributeList(NULL, 1, 0, &n);
    si.lpAttributeList = malloc(n);
    InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &n);
    UpdateProcThreadAttribute(si.lpAttributeList, 0, 0x00020016 /* PSEUDOCONSOLE */, con, sizeof con, NULL, NULL);
    int wl = MultiByteToWideChar(CP_UTF8, 0, argv[7], -1, NULL, 0);
    wchar_t *cmd = malloc(wl * sizeof(wchar_t));
    MultiByteToWideChar(CP_UTF8, 0, argv[7], -1, cmd, wl);
    PROCESS_INFORMATION pi = {0};
    if (!CreateProcessW(NULL, cmd, NULL, NULL, FALSE, EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                        NULL, NULL, &si.StartupInfo, &pi)) {
        fprintf(stderr, "CreateProcessW: %lu\n", GetLastError());
        return 5;
    }
    fprintf(pidf, "%lu %lu\n", GetCurrentProcessId(), pi.dwProcessId);
    fclose(pidf);

    HANDLE in = GetStdHandle(STD_INPUT_HANDLE);
    static char buf[1 << 20];
    unsigned int len;
    while (readall(in, &len, 4) && len && len <= sizeof buf && readall(in, buf, len)) {
        DWORD k;
        fwrite(buf, 1, len, inlog);
        fflush(inlog);
        if (!WriteFile(in_write, buf, len, &k, NULL)) break;
    }
    close(con);   /* the reader keeps draining while the console host shuts down */
    CloseHandle(in_write);
    if (WaitForSingleObject(pi.hProcess, 3000) != WAIT_OBJECT_0) TerminateProcess(pi.hProcess, 1);
    WaitForSingleObject(reader, 3000);
    fclose(outlog);
    fclose(inlog);
    return 0;
}
