// Original MIT qualification fixture. Never writes until positively inside an AW_ sandbox.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <string>
#include <vector>
#include <cwctype>
#include <cstring>
#include "FixtureIdentity.h"

static std::wstring Env(const wchar_t* key) {
    wchar_t data[32768]{}; DWORD n = GetEnvironmentVariableW(key, data, 32768);
    return n && n < 32768 ? std::wstring(data, n) : L"";
}
static std::string Utf8(const std::wstring& value) {
    int size = WideCharToMultiByte(CP_UTF8, 0, value.data(), static_cast<int>(value.size()), nullptr, 0, nullptr, nullptr);
    std::string text(static_cast<size_t>(size), '\0');
    if (size) WideCharToMultiByte(CP_UTF8, 0, value.data(), static_cast<int>(value.size()), text.data(), size, nullptr, nullptr);
    return text;
}
static bool Boxed() {
    // Existing injected module only: never load Sandboxie on an unboxed host.
    HMODULE module = GetModuleHandleW(L"SbieDll.dll");
    if (!module) return false;
    using Query = LONG(__cdecl*)(HANDLE, ULONG, wchar_t*, wchar_t*, wchar_t*, ULONG*, ULONGLONG*);
    auto address = GetProcAddress(module, "SbieApi_QueryProcessEx2");
    Query query{}; static_assert(sizeof query == sizeof address); std::memcpy(&query, &address, sizeof query);
    wchar_t box[40]{}, image[1024]{}, sid[192]{}; ULONG session = 0; ULONGLONG created = 0;
    if (!query || query(reinterpret_cast<HANDLE>(static_cast<ULONG_PTR>(GetCurrentProcessId())), 1024, box, image, sid, &session, &created) != 0) return false;
    std::wstring name(box);
    if (name.size() != 32 || name.substr(0, 3) != L"AW_" || created == 0) return false;
    for (size_t i = 3; i < name.size(); ++i) if (!iswxdigit(name[i])) return false;
    FILETIME creation{}, exit{}, kernel{}, user{};
    if (!GetProcessTimes(GetCurrentProcess(), &creation, &exit, &kernel, &user)) return false;
    ULARGE_INTEGER expected{}; expected.LowPart = creation.dwLowDateTime; expected.HighPart = creation.dwHighDateTime;
    return expected.QuadPart == created;
}
static bool LocalPlain(const std::wstring& path) {
    if (path.size() < 4 || path[1] != L':' || path[2] != L'\\' || path.find(L':', 2) != std::wstring::npos || path.find(L"..") != std::wstring::npos) return false;
    wchar_t full[32768]{}; DWORD n = GetFullPathNameW(path.c_str(), 32768, full, nullptr);
    if (!n || n >= 32768 || _wcsicmp(full, path.c_str())) return false;
    for (size_t end = 3; end <= path.size(); ++end) if (end == path.size() || path[end] == L'\\') {
        auto part = path.substr(0, end); DWORD attributes = GetFileAttributesW(part.c_str());
        if (attributes == INVALID_FILE_ATTRIBUTES) { DWORD error = GetLastError(); if (error != ERROR_FILE_NOT_FOUND && error != ERROR_PATH_NOT_FOUND) return false; }
        else if (attributes & FILE_ATTRIBUTE_REPARSE_POINT) return false;
    }
    return true;
}
static bool Directory(const std::wstring& path) {
    if (!LocalPlain(path)) return false;
    if (CreateDirectoryW(path.c_str(), nullptr)) return true;
    return GetLastError() == ERROR_ALREADY_EXISTS && (GetFileAttributesW(path.c_str()) & FILE_ATTRIBUTE_DIRECTORY);
}
static bool Write(const std::wstring& path, const std::string& text, bool preserve = false) {
    if (!LocalPlain(path)) return false;
    HANDLE file = CreateFileW(path.c_str(), GENERIC_WRITE, FILE_SHARE_READ, nullptr, preserve ? CREATE_NEW : CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    if (file == INVALID_HANDLE_VALUE) return preserve && GetLastError() == ERROR_FILE_EXISTS;
    DWORD written = 0; bool ok = WriteFile(file, text.data(), static_cast<DWORD>(text.size()), &written, nullptr) && written == text.size();
    FlushFileBuffers(file); CloseHandle(file); return ok;
}
static bool Registry(const std::wstring& path, const wchar_t* value, DWORD number) {
    HKEY key{}; if (RegCreateKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, nullptr, 0, KEY_READ | KEY_WRITE, nullptr, &key, nullptr)) return false;
    LSTATUS status = RegSetValueExW(key, value, 0, REG_DWORD, reinterpret_cast<const BYTE*>(&number), sizeof number); RegCloseKey(key); return status == ERROR_SUCCESS;
}
static bool OwnedValueMode(const std::wstring& bin, const std::wstring& roaming) {
    // Optional original qualification mode; no caller-supplied key or filesystem target.
    auto file = bin + L"\\owned-value-mode.ini";
    if (!LocalPlain(file)) return false;
    DWORD attributes = GetFileAttributesW(file.c_str());
    if (attributes == INVALID_FILE_ATTRIBUTES) return GetLastError() == ERROR_FILE_NOT_FOUND || GetLastError() == ERROR_PATH_NOT_FOUND;
    if (attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) return false;
    auto read = [&file](const wchar_t* name) {
        wchar_t text[128]{}; DWORD size = GetPrivateProfileStringW(L"OwnedValue", name, L"", text, 128, file.c_str());
        return size < 127 ? std::wstring(text, size) : std::wstring();
    };
    if (read(L"Run") != FIXTURE_RUN_ID) return false;
    auto kind = read(L"Kind"), value = read(L"Value"), parents = read(L"Parents");
    if (kind != L"REG_SZ" && kind != L"REG_DWORD" && kind != L"None") return false;
    if (parents != L"true" && parents != L"false") return false;
    if (kind == L"REG_SZ") {
        if (value != L"portable-one" && value != L"portable-two") return false;
        HKEY key{}; std::wstring path = L"Software\\" FIXTURE_APP_NAME L"\\Shared";
        if (RegCreateKeyExW(HKEY_CURRENT_USER, path.c_str(), 0, nullptr, 0, KEY_SET_VALUE, nullptr, &key, nullptr)) return false;
        auto status = RegSetValueExW(key, L"SharedSetting", 0, REG_SZ, reinterpret_cast<const BYTE*>(value.c_str()), static_cast<DWORD>((value.size() + 1) * sizeof(wchar_t)));
        RegCloseKey(key); if (status != ERROR_SUCCESS) return false;
    }
    else if (kind == L"REG_DWORD") {
        if (value != L"23" && value != L"42") return false;
        if (!Registry(L"Software\\" FIXTURE_APP_NAME L"\\Shared", L"SharedSetting", value == L"23" ? 23U : 42U)) return false;
    }
    if (parents == L"true") {
        auto parent = roaming + L"\\" FIXTURE_APP_NAME L"Parents";
        auto leaf = parent + L"\\Leaf";
        if (!Directory(parent) || !Directory(leaf) || !Write(leaf + L"\\settings.ini", "[General]\r\nTheme=dark\r\nShowTips=true\r\n")
            || !Registry(L"Software\\" FIXTURE_APP_NAME L"Parents\\Leaf", L"Counter", 1)) return false;
    }
    return true;
}
static LRESULT CALLBACK WindowProc(HWND window, UINT message, WPARAM w, LPARAM l) {
    if (message == WM_CLOSE) { DestroyWindow(window); return 0; }
    if (message == WM_DESTROY) { PostQuitMessage(0); return 0; }
    return DefWindowProcW(window, message, w, l);
}
int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, PWSTR, int) {
    int argc = 0; wchar_t** argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    bool guard = argc == 3 && std::wstring(argv[1]) == L"--installer-guard";
    bool exercise = argc == 3 && std::wstring(argv[1]) == L"--fixture-run";
    bool child = argc == 3 && std::wstring(argv[1]) == L"--fixture-native-child";
    bool identity = argc == 3 && std::wstring(argv[2]) == FIXTURE_RUN_ID;
    LocalFree(argv);
    if (!identity || (!guard && !exercise && !child) || !Boxed()) return 4;
    if (guard) return 0;
    // These are logical paths virtualized by the positively verified owned box. Never KnownFolder APIs.
    auto roaming = Env(L"APPDATA"), local = Env(L"LOCALAPPDATA"), profile = Env(L"USERPROFILE"), temp = Env(L"TEMP");
    if (!LocalPlain(roaming) || !LocalPlain(local) || !LocalPlain(profile) || !LocalPlain(temp)) return 5;
    auto app = roaming + L"\\" FIXTURE_APP_NAME;
    auto cache = local + L"\\" FIXTURE_APP_NAME;
    auto documents = profile + L"\\Documents";
    wchar_t executable[32768]{}, cwd[32768]{};
    if (!GetModuleFileNameW(nullptr, executable, 32768) || !GetCurrentDirectoryW(32768, cwd)) return 5;
    std::wstring bin(executable); bin = bin.substr(0, bin.find_last_of(L'\\'));
    auto nativeConfig = Env(L"APPWRAP_AUTONOMY_CONFIG");
    bool native = !nativeConfig.empty();
    const std::wstring suffix = L"\\Data\\settings\\settings.ini";
    if (native && (!LocalPlain(nativeConfig) || nativeConfig.size() > 124 || nativeConfig.size() < suffix.size()
        || _wcsicmp(nativeConfig.c_str() + nativeConfig.size() - suffix.size(), suffix.c_str()))) return 5;
    if (child) {
        if (!native) return 5;
        std::string receipt = "run=" + Utf8(FIXTURE_RUN_ID) + "\nconfig=" + Utf8(nativeConfig) + "\ninherited=true\n";
        return Write(temp + L"\\" FIXTURE_APP_NAME L".child.receipt.txt", receipt) ? 0 : 13;
    }
    auto marker = bin + L"\\negative-writes.enabled";
    if (!LocalPlain(marker)) return 5;
    DWORD markerAttributes = GetFileAttributesW(marker.c_str());
    bool negative = markerAttributes != INVALID_FILE_ATTRIBUTES;
    if (negative && (markerAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT))) return 5;
    if (!negative && GetLastError() != ERROR_FILE_NOT_FOUND && GetLastError() != ERROR_PATH_NOT_FOUND) return 5;
    std::wstring settings;
    if (native) {
        settings = nativeConfig;
        auto settingsFolder = settings.substr(0, settings.find_last_of(L'\\'));
        auto dataFolder = settingsFolder.substr(0, settingsFolder.find_last_of(L'\\'));
        if (!Directory(dataFolder) || !Directory(settingsFolder)) return 6;
    }
    else { if (!Directory(app)) return 6; settings = app + L"\\settings.ini"; }
    if (!Write(settings, "[General]\r\nTheme=dark\r\nShowTips=true\r\n", true)) return 7;
    // Real app-state persistence proof: read the mapped file and modify only its counter.
    // Theme, ShowTips and every other existing entry must survive each launch unchanged.
    wchar_t counterText[32]{};
    DWORD counterLength = GetPrivateProfileStringW(L"General", L"LaunchCount", L"0", counterText, 32, settings.c_str());
    if (!counterLength || counterLength >= 31) return 7;
    DWORD fileCount = 0;
    for (DWORD i = 0; i < counterLength; ++i) {
        if (counterText[i] < L'0' || counterText[i] > L'9' || fileCount > 100000) return 7;
        fileCount = fileCount * 10 + static_cast<DWORD>(counterText[i] - L'0');
    }
    if (fileCount >= 1000000) return 7;
    auto nextFileCount = std::to_wstring(fileCount + 1);
    if (!WritePrivateProfileStringW(L"General", L"LaunchCount", nextFileCount.c_str(), settings.c_str())) return 7;
    WritePrivateProfileStringW(nullptr, nullptr, nullptr, settings.c_str()); // Flush only this owned boxed INI cache.
    DWORD count = fileCount;
    std::wstring key = L"Software\\" FIXTURE_APP_NAME;
    if (!native) {
        DWORD bytes = sizeof count; count = 0;
        RegGetValueW(HKEY_CURRENT_USER, key.c_str(), L"LaunchCount", RRF_RT_REG_DWORD, nullptr, &count, &bytes);
        if (!Registry(key, L"LaunchCount", count + 1)) return 8;
    }
    if (native) {
        // Same exact original EXE, direct child, inherited environment; never a shell.
        std::wstring command = L"\"" + std::wstring(executable) + L"\" --fixture-native-child " FIXTURE_RUN_ID;
        STARTUPINFOW startup{}; startup.cb = static_cast<DWORD>(sizeof startup); PROCESS_INFORMATION process{};
        if (!CreateProcessW(executable, command.data(), nullptr, nullptr, FALSE, CREATE_NO_WINDOW, nullptr, bin.c_str(), &startup, &process)) return 17;
        DWORD wait = WaitForSingleObject(process.hProcess, 5000), code = 17;
        if (wait == WAIT_OBJECT_0) GetExitCodeProcess(process.hProcess, &code);
        else { TerminateProcess(process.hProcess, 17); WaitForSingleObject(process.hProcess, 2000); }
        CloseHandle(process.hThread); CloseHandle(process.hProcess);
        if (code != 0) return 17;
    }
    if (!OwnedValueMode(bin, roaming)) return 18;
    // Only the separately labelled marker-enabled ZIP emits excluded persistent writes.
    // The marker stays adjacent to the payload EXE through actual PAL relaunch/relocation.
    if (negative) {
        if (!Directory(cache) || !Directory(documents)) return 6;
        if (!Registry(L"Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\" FIXTURE_APP_NAME, L"FixtureOnly", 1)
            || !Registry(L"Software\\Microsoft\\Windows\\CurrentVersion\\Run", FIXTURE_APP_NAME, 1)
            || !Registry(L"Software\\Classes\\" FIXTURE_APP_NAME, L"FixtureOnly", 1)) return 9;
        if (!Write(cache + L"\\cache.tmp", "synthetic cache\n") || !Write(documents + L"\\" FIXTURE_APP_NAME L".txt", "synthetic user document\n")
            || !Write(temp + L"\\" FIXTURE_APP_NAME L".tmp", "synthetic temp\n")) return 10;
    }
    std::wstring resource = bin + L"\\resource.txt";
    HANDLE input = CreateFileW(resource.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    if (input == INVALID_HANDLE_VALUE) return 11;
    char resourceBytes[128]{}; DWORD read = 0; bool resourceOk = ReadFile(input, resourceBytes, 127, &read, nullptr) && read > 0; CloseHandle(input);
    if (!resourceOk) return 12;
    // Private diagnostics go only to the provider's owned temporary root, not seeded preferences.
    std::string receipt = "version=1.0.0\nlaunch=" + std::to_string(count + 1) + "\nnegative=" + (negative ? "true" : "false") + "\nnative=" + (native ? "true" : "false")
        + "\nconfig=" + Utf8(settings) + "\nchildInherited=" + (native ? "true" : "false") + "\nargv=--fixture-run " + Utf8(FIXTURE_RUN_ID) + "\nresource=" + std::string(resourceBytes, read) + "\ncwd=" + Utf8(cwd) + "\nexe=" + Utf8(executable) + "\n";
    if (!Write(temp + L"\\" FIXTURE_APP_NAME L".receipt.txt", receipt)) return 13;
    // Private exact-value/parent fixtures are unattended original test scenarios, not vendor automation.
    // Remain observable for a bounded500ms, then exit normally instead of waiting for a window close.
    if (GetFileAttributesW((bin + L"\\owned-value-mode.ini").c_str()) != INVALID_FILE_ATTRIBUTES) { Sleep(500); return 0; }
    WNDCLASSW cls{}; cls.lpfnWndProc = WindowProc; cls.hInstance = instance; cls.lpszClassName = FIXTURE_APP_NAME;
    if (!RegisterClassW(&cls)) return 14;
    HWND window = CreateWindowW(FIXTURE_APP_NAME, FIXTURE_APP_NAME, WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, 500, 250, nullptr, nullptr, instance, nullptr);
    if (!window) return 15;
    ShowWindow(window, SW_SHOW);
    ULONGLONG deadline = GetTickCount64() + 120000; MSG message{};
    while (GetTickCount64() < deadline) {
        while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) { if (message.message == WM_QUIT) return 0; TranslateMessage(&message); DispatchMessageW(&message); }
        MsgWaitForMultipleObjects(0, nullptr, FALSE, 100, QS_ALLINPUT);
    }
    DestroyWindow(window); return 16;
}
