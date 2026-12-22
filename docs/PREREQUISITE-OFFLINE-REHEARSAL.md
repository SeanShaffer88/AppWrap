# Offline .NET prerequisite rehearsal

Scope: Microsoft's [Windows x64 .NET Desktop Runtime 10.0.16 setup](https://dotnet.microsoft.com/en-us/download/dotnet/thank-you/runtime-desktop-10.0.16-windows-x64-installer). This is one lab fixture, not an AppWrap bundled dependency, executable allowlist, or recommendation to install that exact version in production.

## Establish the exact artifact

- Microsoft identifies the Desktop Runtime, version 10.0.16, and Windows x64 on its download page. The [official release metadata](https://builds.dotnet.microsoft.com/dotnet/release-metadata/10.0/releases.json) lists that same installer under the release's Windows Desktop files with RID `win-x64`.
- The downloaded file matched the SHA-512 in that release record. Its measured SHA-256 for the lab recipe is `cb64d47d25e65b95d9a33acacabc8742bf432db2cc687e0642765566fc3a3fd3`. Windows also accepted the embedded, timestamped signature on the qualification host and identified the signer organization as Microsoft Corporation.
- Microsoft's [Windows licensing map](https://github.com/dotnet/core/blob/main/license-information-windows.md) identifies multiple terms for the distribution. The [Microsoft .NET Library license](https://dotnet.microsoft.com/en-us/dotnet_library_license.htm) permits development and testing; distribution is conditional and is not authorized as a standalone mirror. A future packaging review must also preserve applicable [licenses and notices](https://github.com/dotnet/runtime/blob/main/docs/project/licensing-assets.md). This test does not redistribute the bundle or determine that any particular release's distribution terms have been met.

## Lab boundaries

On disposable Windows 11 x64, check the exact registration and framework directory before installing. Match the copied file to Microsoft's SHA-512 and the test recipe's SHA-256. Run AppWrap's explicit read-only bundle report before invoking Microsoft's setup independently. Use the vendor's [documented install switches](https://learn.microsoft.com/en-us/dotnet/core/install/windows#command-line-options) for a quiet run with no automatic restart. Use an x64 WPF probe that binds both managed frameworks to 10.0.16 with roll-forward disabled. Record the vendor exit, AppWrap's after-install registration, the WPF assembly location, and network isolation at both boundaries.

### Observed result

The offline Windows 11 x64 guest (build 26200) initially had neither a
qualifying 10.0.16 registration nor that runtime directory. AppWrap reported
matching bytes and cached Windows trust for the Microsoft signature. The
vendor installer, invoked separately, returned 0 without network access
or a restart. AppWrap's registration check then reported a match; the
x64 probe loaded the 10.0.16 WPF framework and queried its render tier.

This proves offline installation and framework loading for the pinned x64
artifact on this guest. It does not qualify a cold trust cache, other
architectures or versions, reboot-required results, failed-install
recovery, or any automated AppWrap prerequisite execution.
