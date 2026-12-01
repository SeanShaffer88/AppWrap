// Original bounded AppWrap lifecycle fixture. Source preparation only until approved execution.
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <shellapi.h>
#include <bcrypt.h>
#include <algorithm>
#include <cwchar>
#include <cwctype>
#include <array>
#include <filesystem>
#include <map>
#include <stdexcept>
#include <string>
#include <vector>
#include "Config.h"
#pragma comment(lib,"user32.lib")
#pragma comment(lib,"shell32.lib")
#pragma comment(lib,"bcrypt.lib")
namespace fs=std::filesystem;
struct Handle {
 HANDLE value=INVALID_HANDLE_VALUE;
 explicit Handle(HANDLE h):value(h){if(h==INVALID_HANDLE_VALUE||h==nullptr)throw std::runtime_error("Windows handle failure");}
 ~Handle(){if(value!=INVALID_HANDLE_VALUE)CloseHandle(value);}
 Handle(const Handle&)=delete;Handle& operator=(const Handle&)=delete;
 Handle(Handle&& other)noexcept:value(other.value){other.value=INVALID_HANDLE_VALUE;}
};
std::wstring modulePath,currentDirectory,settingsPath;
std::vector<std::wstring> arguments;
std::map<std::wstring,std::array<DWORD,3>> directoryIdentities;
std::string settingsHash,rootResourceHash,siblingResourceHash;
ULONGLONG startedTick=0;
FILETIME creationTime{};
DWORD requestedExit=0,holdSeconds=300;
bool refuseClose=false,portable=false,obsoletePresent=false;
unsigned reportSequence=0,interimReports=0;
std::wstring Canonical(const std::wstring& path){
 if(path.size()<3||path.size()>4096||path[1]!=L':'||path[2]!=L'\\'||!iswalpha(path[0]))throw std::runtime_error("Only bounded DOS drive paths are supported");
 if(path.find(L':',2)!=std::wstring::npos||path.find_first_of(L"/\"<>|*?")!=std::wstring::npos)throw std::runtime_error("Invalid path shape");
 for(wchar_t c:path)if(c<32)throw std::runtime_error("Path contains control characters");
 for(const auto& part:fs::path(path).relative_path()){
  auto name=part.wstring();if(name==L"."||name==L".."||(!name.empty()&&(name.back()==L'.'||name.back()==L' ')))throw std::runtime_error("Ambiguous path component");
 }
 std::array<wchar_t,4097> buffer{};DWORD n=GetFullPathNameW(path.c_str(),static_cast<DWORD>(buffer.size()),buffer.data(),nullptr);
 if(n==0||n>=buffer.size())throw std::runtime_error("Cannot resolve path");
 std::wstring result(buffer.data(),n);while(result.size()>3&&result.back()==L'\\')result.pop_back();return result;
}
bool Under(const std::wstring& path,const std::wstring& root,bool equal=false){
 return (equal&&_wcsicmp(path.c_str(),root.c_str())==0)||(path.size()>root.size()&&path[root.size()]==L'\\'&&_wcsnicmp(path.c_str(),root.c_str(),root.size())==0);
}
bool Allowed(const std::wstring& path,bool equal=false){return Under(path,kRunRoot,equal)||Under(path,kStandardRoot,equal);}
std::array<DWORD,3> VerifyHandle(HANDLE handle,const std::wstring& expected,bool directory){
 BY_HANDLE_FILE_INFORMATION info{};
 if(!GetFileInformationByHandle(handle,&info)||(info.dwFileAttributes&FILE_ATTRIBUTE_REPARSE_POINT)!=0||((info.dwFileAttributes&FILE_ATTRIBUTE_DIRECTORY)!=0)!=directory)throw std::runtime_error("Linked/changed file type");
 std::array<wchar_t,4101> finalPath{};DWORD n=GetFinalPathNameByHandleW(handle,finalPath.data(),static_cast<DWORD>(finalPath.size()),FILE_NAME_NORMALIZED);
 if(n==0||n>=finalPath.size())throw std::runtime_error("Final path unavailable");
 std::wstring actual(finalPath.data(),n);if(actual.rfind(L"\\\\?\\",0)==0)actual.erase(0,4);
 if(_wcsicmp(Canonical(actual).c_str(),expected.c_str())!=0)throw std::runtime_error("Opened path identity changed");
 return {info.dwVolumeSerialNumber,info.nFileIndexHigh,info.nFileIndexLow};
}
std::vector<Handle> LockParents(const std::wstring& file,bool create){
 const auto parent=fs::path(file).parent_path();std::vector<Handle> locks;fs::path cursor=parent.root_path();
 std::vector<fs::path> directories{cursor};for(const auto& component:parent.relative_path()){cursor/=component;directories.push_back(cursor);}
 for(const auto& directory:directories){
  auto path=Canonical(directory.wstring());
  DWORD attr=GetFileAttributesW(path.c_str());
  if(attr==INVALID_FILE_ATTRIBUTES){
   const DWORD error=GetLastError();
   if(!create||(error!=ERROR_PATH_NOT_FOUND&&error!=ERROR_FILE_NOT_FOUND)||!Allowed(path,true))throw std::runtime_error("Missing parent outside writable ownership");
   if(!CreateDirectoryW(path.c_str(),nullptr)&&GetLastError()!=ERROR_ALREADY_EXISTS)throw std::runtime_error("Cannot create owned directory");
  }
  Handle handle(CreateFileW(path.c_str(),FILE_READ_ATTRIBUTES,FILE_SHARE_READ,nullptr,OPEN_EXISTING,FILE_FLAG_BACKUP_SEMANTICS|FILE_FLAG_OPEN_REPARSE_POINT,nullptr));
  auto identity=VerifyHandle(handle.value,path,true);auto prior=directoryIdentities.find(path);
  if(prior!=directoryIdentities.end()&&prior->second!=identity)throw std::runtime_error("Ancestor identity changed between operations");
  directoryIdentities[path]=identity;locks.push_back(std::move(handle));
 }
 return locks;
}
std::vector<unsigned char> ReadOwned(const std::wstring& path){
 const auto full=Canonical(path);if(!Allowed(full))throw std::runtime_error("Read outside compiled allowlist");auto locks=LockParents(full,false);
 Handle handle(CreateFileW(full.c_str(),GENERIC_READ,FILE_SHARE_READ,nullptr,OPEN_EXISTING,FILE_FLAG_OPEN_REPARSE_POINT,nullptr));VerifyHandle(handle.value,full,false);
 LARGE_INTEGER size{};if(!GetFileSizeEx(handle.value,&size)||size.QuadPart<0||size.QuadPart>65536)throw std::runtime_error("Read exceeds fixture byte budget");
 std::vector<unsigned char> bytes(static_cast<size_t>(size.QuadPart));DWORD read=0;
 if(!bytes.empty()&&(!ReadFile(handle.value,bytes.data(),static_cast<DWORD>(bytes.size()),&read,nullptr)||read!=bytes.size()))throw std::runtime_error("Read incomplete");return bytes;
}
bool WriteNew(const std::wstring& path,const std::string& text,bool allowExisting=false){
 auto full=Canonical(path);if(!Allowed(full)||text.size()>65536)throw std::runtime_error("Write outside compiled ownership/budget");auto locks=LockParents(full,true);
 HANDLE raw=CreateFileW(full.c_str(),GENERIC_WRITE,0,nullptr,CREATE_NEW,FILE_FLAG_OPEN_REPARSE_POINT,nullptr);
 if(raw==INVALID_HANDLE_VALUE&&allowExisting&&(GetLastError()==ERROR_FILE_EXISTS||GetLastError()==ERROR_ALREADY_EXISTS))return false;
 Handle handle(raw);VerifyHandle(handle.value,full,false);DWORD written=0;
 if(!WriteFile(handle.value,text.data(),static_cast<DWORD>(text.size()),&written,nullptr)||written!=text.size()||!FlushFileBuffers(handle.value))throw std::runtime_error("Durable fixture write failed");return true;
}
std::string Utf8(const std::wstring& text){
 if(text.size()>8192)throw std::runtime_error("Text exceeds fixture budget");if(text.empty())return {};
 int n=WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,text.data(),static_cast<int>(text.size()),nullptr,0,nullptr,nullptr);if(n<=0)throw std::runtime_error("Invalid Unicode");
 std::string result(static_cast<size_t>(n),'\0');if(WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,text.data(),static_cast<int>(text.size()),result.data(),n,nullptr,nullptr)!=n)throw std::runtime_error("Unicode conversion failed");return result;
}
std::string Json(const std::wstring& text){
 auto bytes=Utf8(text);std::string output="\"";const char hex[]="0123456789abcdef";
 for(unsigned char c:bytes){switch(c){case '"':output+="\\\"";break;case '\\':output+="\\\\";break;case '\n':output+="\\n";break;case '\r':output+="\\r";break;case '\t':output+="\\t";break;default:if(c<32){output+="\\u00";output+=hex[c>>4];output+=hex[c&15];}else output+=static_cast<char>(c);}}
 return output+'"';
}
std::string Sha(const std::vector<unsigned char>& bytes){
 BCRYPT_ALG_HANDLE algorithm=nullptr;BCRYPT_HASH_HANDLE hash=nullptr;std::array<unsigned char,32> digest{};
 if(BCryptOpenAlgorithmProvider(&algorithm,BCRYPT_SHA256_ALGORITHM,nullptr,0)<0)throw std::runtime_error("SHA256 provider failed");
 NTSTATUS status=BCryptCreateHash(algorithm,&hash,nullptr,0,nullptr,0,0);
 if(status>=0&&!bytes.empty())status=BCryptHashData(hash,const_cast<PUCHAR>(bytes.data()),static_cast<ULONG>(bytes.size()),0);
 if(status>=0)status=BCryptFinishHash(hash,digest.data(),static_cast<ULONG>(digest.size()),0);
 if(hash)BCryptDestroyHash(hash);BCryptCloseAlgorithmProvider(algorithm,0);if(status<0)throw std::runtime_error("SHA256 failed");
 const char hex[]="0123456789abcdef";std::string result;for(unsigned char c:digest){result+=hex[c>>4];result+=hex[c&15];}return result;
}
std::wstring Timestamp(){SYSTEMTIME now{};GetSystemTime(&now);std::array<wchar_t,40> text{};swprintf_s(text.data(),text.size(),L"%04u-%02u-%02uT%02u:%02u:%02u.%03uZ",now.wYear,now.wMonth,now.wDay,now.wHour,now.wMinute,now.wSecond,now.wMilliseconds);return text.data();}
void Report(const std::wstring& reason,bool final=false){
 if(!final){if(interimReports>=60)return;++interimReports;}if(++reportSequence>64)return;
 ULARGE_INTEGER identity{};identity.LowPart=creationTime.dwLowDateTime;identity.HighPart=creationTime.dwHighDateTime;
 std::string json="{\"schemaVersion\":1,\"runId\":"+Json(kRunId)+",\"version\":"+Json(kFixtureVersion)+",\"pid\":"+std::to_string(GetCurrentProcessId())+",\"creationFileTime\":\""+std::to_string(identity.QuadPart)+"\",\"utc\":"+Json(Timestamp())+",\"reason\":"+Json(reason)+",\"module\":"+Json(modulePath)+",\"cwd\":"+Json(currentDirectory)+",\"portable\":"+(portable?"true":"false")+",\"refuseClose\":"+(refuseClose?"true":"false")+",\"obsoleteV1Present\":"+(obsoletePresent?"true":"false")+",\"requestedExit\":"+std::to_string(requestedExit)+",\"settingsPath\":"+Json(settingsPath)+",\"settingsSha256\":\""+settingsHash+"\",\"rootResourceSha256\":\""+rootResourceHash+"\",\"siblingResourceSha256\":\""+siblingResourceHash+"\",\"argv\":[";
 for(size_t i=0;i<arguments.size();++i){if(i)json+=',';json+=Json(arguments[i]);}json+="]}\n";
 const auto file=fs::path(kRunRoot)/L"evidence"/(L"fixture-"+std::to_wstring(GetCurrentProcessId())+L"-"+std::to_wstring(identity.QuadPart)+L"-"+std::to_wstring(reportSequence)+L".json");auto temporary=file;temporary+=L".pending";WriteNew(temporary.wstring(),json);
 auto locks=LockParents(Canonical(file.wstring()),false);
 if(!MoveFileExW(temporary.c_str(),file.c_str(),MOVEFILE_WRITE_THROUGH))throw std::runtime_error("Fixture report publication failed; owned pending record retained");
}
LRESULT CALLBACK WindowProcedure(HWND window,UINT message,WPARAM wparam,LPARAM lparam)noexcept{
 try{
  if(message==WM_CLOSE){Report(refuseClose?L"refused-wm-close":L"wm-close",!refuseClose);if(!refuseClose)DestroyWindow(window);return 0;}
  if(message==WM_QUERYENDSESSION){Report(refuseClose?L"refused-query-end-session":L"query-end-session");return refuseClose?FALSE:TRUE;}
  if(message==WM_ENDSESSION&&wparam){Report(L"end-session",true);DestroyWindow(window);return 0;}
  if(message==WM_TIMER&&GetTickCount64()-startedTick>=static_cast<ULONGLONG>(holdSeconds)*1000){Report(L"natural-deadline",true);DestroyWindow(window);return 0;}
  if(message==WM_DESTROY){KillTimer(window,1);PostQuitMessage(static_cast<int>(requestedExit));return 0;}
  return DefWindowProcW(window,message,wparam,lparam);
 }catch(...){try{Report(L"callback-error",true);}catch(...){}requestedExit=73;DestroyWindow(window);return 0;}
}
DWORD Number(const std::wstring& value,DWORD maximum){size_t end=0;unsigned long number=std::stoul(value,&end);if(end!=value.size()||number>maximum)throw std::runtime_error("Numeric argument outside limits");return static_cast<DWORD>(number);}
int WINAPI wWinMain(HINSTANCE instance,HINSTANCE,LPWSTR,int){
 try{
  std::array<wchar_t,4097> text{};DWORD n=GetModuleFileNameW(nullptr,text.data(),static_cast<DWORD>(text.size()));if(n==0||n>=text.size())throw std::runtime_error("Module path unavailable");modulePath=Canonical(std::wstring(text.data(),n));if(!Allowed(modulePath))throw std::runtime_error("Executable outside compiled roots");
  n=GetCurrentDirectoryW(static_cast<DWORD>(text.size()),text.data());if(n==0||n>=text.size())throw std::runtime_error("CWD unavailable");currentDirectory.assign(text.data(),n);
  FILETIME exit{},kernel{},user{};if(!GetProcessTimes(GetCurrentProcess(),&creationTime,&exit,&kernel,&user))throw std::runtime_error("Creation identity unavailable");
  int argc=0;LPWSTR* argv=CommandLineToArgvW(GetCommandLineW(),&argc);if(!argv)throw std::runtime_error("Arguments unavailable");
  try{size_t total=0;if(argc>33)throw std::runtime_error("Too many arguments");for(int i=1;i<argc;++i){std::wstring arg(argv[i]);total+=arg.size();if(arg.size()>1024||total>8192)throw std::runtime_error("Arguments exceed budget");arguments.push_back(arg);}}catch(...){LocalFree(argv);throw;}LocalFree(argv);
  bool hold=false;const auto moduleDirectory=fs::path(modulePath).parent_path();const auto appRoot=moduleDirectory.parent_path();
  portable=_wcsicmp(appRoot.filename().c_str(),L"Payload")==0&&_wcsicmp(appRoot.parent_path().filename().c_str(),L"App")==0;
  for(const auto& arg:arguments){if(arg==L"--hold")hold=true;else if(arg==L"--refuse-close")refuseClose=true;else if(arg==L"--portable")portable=true;else if(arg==L"--standard")portable=false;else if(arg.rfind(L"--exit=",0)==0)requestedExit=Number(arg.substr(7),125);else if(arg.rfind(L"--hold-seconds=",0)==0){holdSeconds=Number(arg.substr(15),300);if(!holdSeconds)throw std::runtime_error("Hold deadline must be positive");}}
  const auto settings=portable?appRoot.parent_path().parent_path()/L"Data"/L"fixture-user-settings.txt":fs::path(kRunRoot)/L"standard-user-data"/L"fixture-user-settings.txt";settingsPath=Canonical(settings.wstring());
  WriteNew(settingsPath,"User settings created once; run="+Utf8(kRunId)+"\n",true);settingsHash=Sha(ReadOwned(settingsPath));
  auto rootBytes=ReadOwned((appRoot/L"resource-root.txt").wstring());auto siblingBytes=ReadOwned((moduleDirectory/L"resource-sibling.txt").wstring());rootResourceHash=Sha(rootBytes);siblingResourceHash=Sha(siblingBytes);
  if(std::string(rootBytes.begin(),rootBytes.end())!=Utf8(kFixtureVersion)+"-root\n"||std::string(siblingBytes.begin(),siblingBytes.end())!=Utf8(kFixtureVersion)+"-sibling\n")throw std::runtime_error("Fixture version/resource mismatch");
  auto obsolete=Canonical((appRoot/L"obsolete-v1.txt").wstring());auto obsoleteLocks=LockParents(obsolete,false);
  obsoletePresent=GetFileAttributesW(obsolete.c_str())!=INVALID_FILE_ATTRIBUTES;
  if(obsoletePresent)(void)ReadOwned(obsolete);
  else if(GetLastError()!=ERROR_FILE_NOT_FOUND&&GetLastError()!=ERROR_PATH_NOT_FOUND)throw std::runtime_error("Obsolete-file observation failed");
  obsoleteLocks.clear();
  Report(L"started");if(!hold){Report(L"requested-exit",true);return static_cast<int>(requestedExit);}
  WNDCLASSW klass{};klass.lpfnWndProc=WindowProcedure;klass.hInstance=instance;klass.lpszClassName=kWindowClass;if(!RegisterClassW(&klass))throw std::runtime_error("Window class registration failed");
  HWND window=CreateWindowExW(0,kWindowClass,kWindowTitle,WS_OVERLAPPEDWINDOW,CW_USEDEFAULT,CW_USEDEFAULT,560,180,nullptr,nullptr,instance,nullptr);if(!window)throw std::runtime_error("Owned window creation failed");
  startedTick=GetTickCount64();if(!SetTimer(window,1,200,nullptr)){Report(L"timer-creation-failed",true);DestroyWindow(window);return 74;}ShowWindow(window,SW_SHOW);
  MSG message{};BOOL status=0;while((status=GetMessageW(&message,nullptr,0,0))>0){TranslateMessage(&message);DispatchMessageW(&message);}if(status<0)throw std::runtime_error("Message dispatch failed");return static_cast<int>(message.wParam);
 }catch(...){try{Report(L"startup-or-main-error",true);}catch(...){}return 72;}
}
