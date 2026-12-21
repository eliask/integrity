/* The Windows clipboard helper for the reach test. It lives in the test directory and reads its files there.
 *   clip.exe set FILE      put FILE's UTF-8 bytes on the clipboard as text, kept out of clipboard history and
 *                          cloud sync; record their SHA-256 in clip-expected.txt
 *   clip.exe clear         empty the clipboard
 *   clip.exe submit OP UI LABEL EP IX
 *                          snapshot the clipboard and refuse unless it is the synthetic value last set; submit the
 *                          operation over loopback TCP to the WSL session service named in service.txt; append
 *                          every status line the service returns to res-OP.txt. One retry with the same ID if the
 *                          connection drops before a final status; UNKNOWN when nothing final arrives in 5 s.
 * Only lengths and digests of clipboard snapshots are logged (helper.log); payloads travel as data, never as
 * command-line text. */
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <bcrypt.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static char dir[MAX_PATH], op[96];

static FILE *open_in_dir(const char *name, const char *mode) {
    char p[MAX_PATH * 2];
    snprintf(p, sizeof p, "%s\\%s", dir, name);
    return fopen(p, mode);
}

static void sha256hex(const unsigned char *data, DWORD n, char out[65]) {
    BCRYPT_ALG_HANDLE alg; BCRYPT_HASH_HANDLE h; unsigned char d[32];
    BCryptOpenAlgorithmProvider(&alg, BCRYPT_SHA256_ALGORITHM, NULL, 0);
    BCryptCreateHash(alg, &h, NULL, 0, NULL, 0, 0);
    BCryptHashData(h, (PUCHAR)data, n, 0);
    BCryptFinishHash(h, d, 32, 0);
    BCryptDestroyHash(h); BCryptCloseAlgorithmProvider(alg, 0);
    for (int i = 0; i < 32; i++) sprintf(out + 2 * i, "%02x", d[i]);
}

static void logline(const char *what) {   /* measurement points 2 and 3 */
    FILE *f = open_in_dir("helper.log", "ab");
    if (f) { fprintf(f, "%lu\t%s\t%s\n", (unsigned long)GetTickCount(), op, what); fclose(f); }
}

static void status(const char *line) {   /* the sender's status file: one line per status, appended */
    char name[128];
    snprintf(name, sizeof name, "res-%s.txt", op);
    FILE *f = open_in_dir(name, "ab");
    if (f) { fputs(line, f); fputc('\n', f); fclose(f); }
}

static int open_clipboard(HWND w) {
    for (int i = 0; i < 100; i++) { if (OpenClipboard(w)) return 1; Sleep(20); }
    return 0;
}

static unsigned char *snapshot(DWORD *n) {  /* clipboard text as UTF-8, or NULL */
    unsigned char *out = NULL;
    *n = 0;
    if (!open_clipboard(NULL)) return NULL;
    HANDLE h = GetClipboardData(CF_UNICODETEXT);
    const wchar_t *w = h ? GlobalLock(h) : NULL;
    if (w) {
        int k = WideCharToMultiByte(CP_UTF8, 0, w, -1, NULL, 0, NULL, NULL);
        out = malloc(k > 0 ? k : 1);
        if (k > 0) WideCharToMultiByte(CP_UTF8, 0, w, -1, (char *)out, k, NULL, NULL);
        *n = k > 0 ? k - 1 : 0;
        GlobalUnlock(h);
    }
    CloseClipboard();
    return out;
}

static int set_clipboard(const unsigned char *data, DWORD n) {
    HWND w = CreateWindowExA(0, "STATIC", "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    int k = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)data, n, NULL, 0);
    if (!w || (n && k <= 0) || !open_clipboard(w)) return 0;
    EmptyClipboard();
    if (data) {
        HGLOBAL g = GlobalAlloc(GMEM_MOVEABLE, (k + 1) * sizeof(wchar_t));
        wchar_t *p = GlobalLock(g);
        MultiByteToWideChar(CP_UTF8, 0, (const char *)data, n, p, k);
        p[k] = 0;
        GlobalUnlock(g);
        SetClipboardData(CF_UNICODETEXT, g);
        HGLOBAL z = GlobalAlloc(GMEM_MOVEABLE, sizeof(DWORD));
        *(DWORD *)GlobalLock(z) = 0;
        GlobalUnlock(z);
        SetClipboardData(RegisterClipboardFormatA("ExcludeClipboardContentFromMonitorProcessing"), z);
    }
    CloseClipboard();
    DestroyWindow(w);
    return 1;
}

static SOCKET dial(void) {
    char line[256] = {0};
    int port = 0;
    FILE *f = open_in_dir("service.txt", "rb");
    if (!f || !fgets(line, sizeof line, f) || sscanf(line, "%d", &port) != 1) { if (f) fclose(f); return INVALID_SOCKET; }
    fclose(f);
    struct sockaddr_in a = {0};
    a.sin_family = AF_INET;
    a.sin_port = htons((u_short)port);
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    SOCKET s = socket(AF_INET, SOCK_STREAM, 0);
    DWORD ms = 500;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (const char *)&ms, sizeof ms);
    if (connect(s, (struct sockaddr *)&a, sizeof a) != 0) { closesocket(s); return INVALID_SOCKET; }
    return s;
}

static char token[80];

static int sendall(SOCKET s, const char *p, int n) {
    while (n > 0) { int k = send(s, p, n, 0); if (k <= 0) return 0; p += k; n -= k; }
    return 1;
}

/* Read status lines until a final one; 1 final, 0 connection lost, -1 deadline. */
static int follow(SOCKET s, DWORD deadline) {
    char buf[4096]; int used = 0;
    while (GetTickCount() < deadline) {
        int k = recv(s, buf + used, (int)sizeof buf - used - 1, 0);
        if (k == 0 || (k < 0 && WSAGetLastError() != WSAETIMEDOUT)) return 0;
        if (k < 0) continue;
        used += k; buf[used] = 0;
        char *nl;
        while ((nl = strchr(buf, '\n'))) {
            *nl = 0;
            status(buf);
            int final = !strncmp(buf, "RESULT", 6) || !strncmp(buf, "REFUSED", 7) || !strncmp(buf, "UNKNOWN", 7);
            used -= (int)(nl + 1 - buf);
            memmove(buf, nl + 1, used + 1);
            if (final) return 1;
        }
    }
    return -1;
}

static int submit(int argc, char **argv) {
    if (argc < 7) return 2;
    snprintf(op, sizeof op, "%s", argv[2]);
    FILE *t = open_in_dir("service.txt", "rb");
    char line[256] = {0};
    if (!t || !fgets(line, sizeof line, t) || sscanf(line, "%*d %79s", token) != 1) { status("UNKNOWN no-service"); return 1; }
    fclose(t);
    DWORD n; char digest[65], expected[65] = {0};
    unsigned char *c = snapshot(&n);
    sha256hex(c ? c : (const unsigned char *)"", n, digest);
    char what[160];
    snprintf(what, sizeof what, "snapshot\t%lu\t%s", (unsigned long)n, digest);
    logline(what);
    FILE *e = open_in_dir("clip-expected.txt", "rb");
    if (e) { if (!fgets(expected, sizeof expected, e)) expected[0] = 0; fclose(e); }
    if (!c || strcmp(expected, digest)) { status("REFUSED clipboard-not-synthetic"); return 1; }
    DWORD deadline = GetTickCount() + 5000;
    WSADATA wsa; WSAStartup(MAKEWORD(2, 2), &wsa);
    for (int attempt = 0; attempt < 2; attempt++) {
        SOCKET s = dial();
        if (s == INVALID_SOCKET) { Sleep(100); continue; }
        char head[512];
        int k = attempt == 0
            ? snprintf(head, sizeof head, "SUBMIT %s %s %s %s %s %s %lu\n", token, op, argv[3], argv[4], argv[5], argv[6], (unsigned long)n)
            : snprintf(head, sizeof head, "RETRY %s %s %s\n", token, op, argv[5]);
        logline(attempt == 0 ? "submit" : "retry-same-id");
        int ok = sendall(s, head, k) && (attempt || sendall(s, (const char *)c, (int)n));
        int r = ok ? follow(s, deadline) : 0;
        closesocket(s);
        if (r == 1) return 0;
        if (r == -1) break;
    }
    status("UNKNOWN no-final-status");
    return 1;
}

int main(int argc, char **argv) {
    GetModuleFileNameA(NULL, dir, MAX_PATH);
    char *slash = strrchr(dir, '\\');
    if (slash) *slash = 0;
    if (argc >= 3 && !strcmp(argv[1], "set")) {
        FILE *f = fopen(argv[2], "rb");
        if (!f) return 2;
        static unsigned char data[1 << 20];
        DWORD n = (DWORD)fread(data, 1, sizeof data, f);
        fclose(f);
        char digest[65];
        sha256hex(data, n, digest);
        if (!set_clipboard(data, n)) return 1;
        FILE *e = open_in_dir("clip-expected.txt", "wb");
        if (e) { fputs(digest, e); fclose(e); }
        return 0;
    }
    if (argc >= 2 && !strcmp(argv[1], "clear")) return set_clipboard(NULL, 0) ? 0 : 1;
    if (argc >= 2 && !strcmp(argv[1], "submit")) return submit(argc, argv);
    return 2;
}
