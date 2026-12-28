// Disposable, opt-in M2 fault fixture. Compile separately from Kerwham.
// Only the parent test sends a terminal command through the inherited pipe.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <werapi.h>
#include <cwchar>

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, PWSTR arg, int) {
    const HANDLE control = GetStdHandle(STD_INPUT_HANDLE);
    if (wcscmp(arg, L"--owned-m2-fixture") != 0 || GetFileType(control) != FILE_TYPE_PIPE)
        return 2;
    wchar_t title[64]{};
    if (swprintf_s(title, L"Kerwham M2 fault fixture %lu", GetCurrentProcessId()) < 0)
        return 3;
    const HWND hwnd = CreateWindowExW(WS_EX_NOACTIVATE, L"STATIC", title,
        WS_POPUP | SS_CENTER | SS_CENTERIMAGE, 20, 20, 480, 270,
        nullptr, nullptr, instance, nullptr);
    if (!hwnd) return 4;
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    UpdateWindow(hwnd);
    const auto start = GetTickCount64();
    // The shared replay test fills an 18-second history, then saves both
    // containers before releasing the pipe. Keep a bounded orphan timeout.
    while (GetTickCount64() - start < 35'000 && IsWindow(hwnd)) {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
        DWORD bytes = 0;
        if (!PeekNamedPipe(control, nullptr, 0, nullptr, &bytes, nullptr)) break;
        if (bytes == 0) {
            Sleep(5);
            continue;
        }
        char action{};
        if (!ReadFile(control, &action, 1, &bytes, nullptr) || bytes != 1) break;
        // A mere exit status equal to the test exception must not qualify.
        constexpr DWORD fault = 0xe04b5732;
        if (action == 'A') ExitProcess(fault);
        if (action == 'C') break;
        if (action != 'F') return 5;
        // Restrict error reporting to this process. Queue locally without
        // QUEUE_UPLOAD, UI, heap or process snapshot requests.
        constexpr DWORD flags = WER_FAULT_REPORTING_FLAG_QUEUE |
            WER_FAULT_REPORTING_FLAG_NOHEAP | WER_FAULT_REPORTING_FLAG_NO_HEAP_ON_QUEUE |
            WER_FAULT_REPORTING_NO_UI | WER_FAULT_REPORTING_DISABLE_SNAPSHOT_CRASH;
        if (FAILED(WerSetFlags(flags))) return 6;
        // Command shells may suppress WER by inheritance. Permit the local
        // event in this disposable process only, keeping WER UI disabled.
        SetErrorMode(GetErrorMode() & ~SEM_NOGPFAULTERRORBOX);
        // Genuinely unhandled private application exception. No memory fault,
        // external process termination or synthetic event-log entry.
        RaiseException(fault, EXCEPTION_NONCONTINUABLE, 0, nullptr);
        return 7;
    }
    if (IsWindow(hwnd)) DestroyWindow(hwnd);
    return 0;
}
