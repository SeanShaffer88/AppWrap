// Original development-only adapter, MIT. Uses the canonical OwnedProcessLifetime job strategy.
// Difference: fixed raw NSIS /D-last syntax, not CRT-quoted arbitrary argument arrays.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Security.Cryptography;
using Microsoft.Win32.SafeHandles;
public static class SelfSetupOwnedJob {
 [StructLayout(LayoutKind.Sequential)] struct Startup { public uint Size; public IntPtr Reserved,Desktop,Title;public uint X,Y,XSize,YSize,XChars,YChars,Fill,Flags;public ushort Show,ReservedSize;public IntPtr ReservedPointer,Input,Output,Error; }
 [StructLayout(LayoutKind.Sequential)] struct Child {public IntPtr Process,Thread;public uint Pid,Tid;}
 [StructLayout(LayoutKind.Sequential)] struct Basic {public long ProcessTime,JobTime;public uint Flags;public UIntPtr Min,Max;public uint ActiveLimit;public UIntPtr Affinity;public uint Priority,Scheduling;}
 [StructLayout(LayoutKind.Sequential)] struct Io {public ulong A,B,C,D,E,F;}
 [StructLayout(LayoutKind.Sequential)] struct Limits {public Basic Basic;public Io Io;public UIntPtr ProcessMemory,JobMemory,PeakProcess,PeakJob;}
 [StructLayout(LayoutKind.Sequential)] struct Accounting {public long User,Kernel,PeriodUser,PeriodKernel;public uint Faults,Total,Active,Terminated;}
 [StructLayout(LayoutKind.Sequential)] struct Tag {public uint Attributes,Value;}
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern SafeFileHandle CreateFileW(string p,uint a,uint share,IntPtr security,uint disposition,uint flags,IntPtr template);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetFileInformationByHandleEx(SafeFileHandle h,int kind,out Tag tag,uint bytes);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern uint GetFinalPathNameByHandleW(SafeFileHandle h,StringBuilder path,uint count,uint flags);
 static SafeFileHandle OpenPinnedPath(string path,bool directory){
  var h=CreateFileW(path,directory?0x80u:0x80000000u,directory?3u:1u,IntPtr.Zero,3,0x02200000,IntPtr.Zero);
  if(h.IsInvalid){h.Dispose();throw new Win32Exception(Marshal.GetLastWin32Error());}
  try{Tag tag;if(!GetFileInformationByHandleEx(h,9,out tag,8)||(tag.Attributes&0x400)!=0||((tag.Attributes&16)!=0)!=directory)throw new IOException("Executable ancestor/file reparse/type uncertainty.");var b=new StringBuilder(32768);uint n=GetFinalPathNameByHandleW(h,b,(uint)b.Capacity,0);if(n==0||n>=b.Capacity)throw new IOException("Executable final identity unreadable.");string final=b.ToString();if(final.StartsWith(@"\\?\"))final=final.Substring(4);if(!string.Equals(final,path,StringComparison.OrdinalIgnoreCase))throw new IOException("Executable canonical identity differs.");return h;}catch{h.Dispose();throw;}
 }
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateJobObjectW(IntPtr a,string n);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool SetInformationJobObject(IntPtr j,int k,ref Limits v,uint n);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool QueryInformationJobObject(IntPtr j,int k,out Accounting v,uint n,IntPtr r);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool CreateProcessW(string a,StringBuilder c,IntPtr p,IntPtr t,bool i,uint f,IntPtr e,string d,ref Startup s,out Child x);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool AssignProcessToJobObject(IntPtr j,IntPtr p);
 [DllImport("kernel32.dll",SetLastError=true)] static extern uint ResumeThread(IntPtr t);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool TerminateJobObject(IntPtr j,uint c);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool TerminateProcess(IntPtr p,uint c);
 [DllImport("kernel32.dll",SetLastError=true)] static extern uint WaitForSingleObject(IntPtr p,uint n);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetExitCodeProcess(IntPtr p,out uint c);
 [DllImport("kernel32.dll",SetLastError=true)] static extern bool GetProcessTimes(IntPtr p,out long a,out long b,out long c,out long d);
 [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr p);
 public sealed class Outcome {public uint Pid,ExitCode,TotalProcesses;public long CreationFileTime,ElapsedMs;public bool LifetimeComplete,TimedOut,AssignedBeforeResume;public string CleanupStatus;public string[] CleanupWarnings;public string RawArguments,ExecutableSha256;}
 static Accounting Status(IntPtr job){Accounting a;if(!QueryInformationJobObject(job,1,out a,(uint)Marshal.SizeOf<Accounting>(),IntPtr.Zero))throw new Win32Exception(Marshal.GetLastWin32Error());return a;}
 public static Outcome Run(string executable,string phase,string customRoot,string ownedTemp,string expectedSha256,int timeoutSeconds){
  if(timeoutSeconds<1||timeoutSeconds>180)throw new ArgumentException("Finite1..180second operation required.");
  if(phase!="InstallCustom"&&phase!="Reinstall"&&phase!="Uninstall")throw new ArgumentException("Unknown fixed phase.");
  foreach(string path in new[]{executable,customRoot,ownedTemp})if(!Path.IsPathFullyQualified(path)||path.IndexOfAny(new[]{'\"','\r','\n','\0'})>=0)throw new ArgumentException("Exact regular paths required.");
  string arguments="/S"+(phase=="InstallCustom"?" /D="+customRoot:"");
  var command=new StringBuilder("\""+executable+"\" "+arguments);
  IntPtr job=IntPtr.Zero,environment=IntPtr.Zero;Child child=default;bool assigned=false,complete=false;var watch=Stopwatch.StartNew();
  var warnings=new List<string>();var executableLocks=new List<IDisposable>();
  try{
   job=CreateJobObjectW(IntPtr.Zero,null);if(job==IntPtr.Zero)throw new Win32Exception(Marshal.GetLastWin32Error());
   var limits=new Limits{Basic=new Basic{Flags=0x2000|0x8,ActiveLimit=32}};
   if(!SetInformationJobObject(job,9,ref limits,(uint)Marshal.SizeOf<Limits>()))throw new Win32Exception(Marshal.GetLastWin32Error());
   string windows=Environment.GetFolderPath(Environment.SpecialFolder.Windows),system=Environment.GetFolderPath(Environment.SpecialFolder.System);
   var variables=new SortedDictionary<string,string>(StringComparer.OrdinalIgnoreCase){["SystemRoot"]=windows,["WINDIR"]=windows,["PATH"]=system+";"+windows,["ComSpec"]=Path.Combine(system,"cmd.exe"),["TEMP"]=ownedTemp,["TMP"]=ownedTemp,["USERPROFILE"]=Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),["APPDATA"]=Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),["LOCALAPPDATA"]=Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),["ProgramFiles"]=Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),["ProgramFiles(x86)"]=Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86)};
   environment=Marshal.StringToHGlobalUni(string.Join("\0",System.Linq.Enumerable.Select(variables,p=>p.Key+"="+p.Value))+"\0\0");
   if(expectedSha256==null||!System.Text.RegularExpressions.Regex.IsMatch(expectedSha256,"\\A[A-Fa-f0-9]{64}\\z"))throw new ArgumentException("Exact executable pin required.");
   for(string part=Path.GetDirectoryName(executable);part!=null;part=Path.GetDirectoryName(part))executableLocks.Add(OpenPinnedPath(part,true));
   var executableStream=new FileStream(OpenPinnedPath(executable,false),FileAccess.Read);executableLocks.Add(executableStream);
   if(executableStream.Length>4L*1024*1024*1024||!string.Equals(Convert.ToHexString(SHA256.HashData(executableStream)),expectedSha256,StringComparison.OrdinalIgnoreCase))throw new IOException("Host-executed image pin differs.");
   var startup=new Startup{Size=(uint)Marshal.SizeOf<Startup>()};
   if(!CreateProcessW(executable,command,IntPtr.Zero,IntPtr.Zero,false,0x4|0x400|0x08000000,environment,Path.GetDirectoryName(executable),ref startup,out child))throw new Win32Exception(Marshal.GetLastWin32Error());
   if(!AssignProcessToJobObject(job,child.Process))throw new Win32Exception(Marshal.GetLastWin32Error());assigned=true;
   long creation,exit,kernel,user;if(!GetProcessTimes(child.Process,out creation,out exit,out kernel,out user))throw new Win32Exception(Marshal.GetLastWin32Error());
   foreach(var held in executableLocks)held.Dispose();executableLocks.Clear(); // process image captured while suspended; permit normal self-uninstaller disposal
   uint previous=ResumeThread(child.Thread);if(previous==uint.MaxValue)throw new Win32Exception(Marshal.GetLastWin32Error());if(previous!=1)throw new IOException("Unexpected suspended root state; incomplete lifetime.");
   bool timeout=false;Accounting state;
   while((state=Status(job)).Active!=0){if(watch.Elapsed.TotalSeconds>=timeoutSeconds){timeout=true;break;}Thread.Sleep(25);}
   if(timeout){if(!TerminateJobObject(job,124))throw new Win32Exception(Marshal.GetLastWin32Error());var cleanup=Stopwatch.StartNew();while(Status(job).Active!=0&&cleanup.Elapsed.TotalSeconds<5)Thread.Sleep(25);}
   state=Status(job);complete=state.Active==0&&WaitForSingleObject(child.Process,5000)==0;
   uint code;if(!GetExitCodeProcess(child.Process,out code))throw new Win32Exception(Marshal.GetLastWin32Error());
   if(!complete)warnings.Add("Owned job/root quiescence uncertain; no complete-lifetime claim.");
   return new Outcome{Pid=child.Pid,ExitCode=code,CreationFileTime=creation,AssignedBeforeResume=assigned,ElapsedMs=watch.ElapsedMilliseconds,LifetimeComplete=complete,TimedOut=timeout,TotalProcesses=state.Total,CleanupStatus=complete?"OwnedProcessesQuiescent":"Unknown",CleanupWarnings=warnings.ToArray(),RawArguments=arguments,ExecutableSha256=expectedSha256};
  }catch(Exception primary){
   try{if(assigned){if(!TerminateJobObject(job,125))throw new Win32Exception(Marshal.GetLastWin32Error());}else if(child.Process!=IntPtr.Zero){if(!TerminateProcess(child.Process,125))throw new Win32Exception(Marshal.GetLastWin32Error());}if(child.Process!=IntPtr.Zero&&WaitForSingleObject(child.Process,5000)!=0)warnings.Add("Owned root join uncertain.");if(assigned&&Status(job).Active!=0)warnings.Add("Owned descendants may remain until kill-on-close.");}catch(Exception cleanup){warnings.Add(cleanup.GetType().Name+": "+cleanup.Message);}
   primary.Data["OwnedCleanupWarnings"]=warnings.ToArray();throw;
  }finally{foreach(var held in executableLocks)held.Dispose();if(child.Thread!=IntPtr.Zero)CloseHandle(child.Thread);if(child.Process!=IntPtr.Zero)CloseHandle(child.Process);if(job!=IntPtr.Zero)CloseHandle(job);if(environment!=IntPtr.Zero)Marshal.FreeHGlobal(environment);}
 }
}
