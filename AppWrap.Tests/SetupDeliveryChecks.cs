using AppWrap.Core.Pipeline;
using System.Xml.Linq;

/// <summary>Pure detection and static authored-setup checks. Never runs a vendor, downloader, registry or installer.</summary>
internal static class SetupDeliveryChecks
{
    public static void Run(string repository, Action<string, bool> check)
    {
        var script = File.ReadAllText(Path.Combine(repository, "tools", "AppWrap-Setup.nsi"));
        var pin = SandboxieLock.Pinned;
        var x64 = pin.AssetFor("x64")!;
        check("optional setup publishes only the supported x64 URL and hash",
            script.Contains($"!define SBIE_VERSION \"{pin.Version}\"", StringComparison.Ordinal)
            && script.Contains($"!define SBIE_URL_X64 \"{x64.DownloadUrl}\"", StringComparison.Ordinal)
            && script.Contains($"!define SBIE_SHA256_X64 \"{x64.Sha256}\"", StringComparison.Ordinal)
            && !script.Contains("SBIE_URL_ARM64", StringComparison.Ordinal)
            && !script.Contains("Sandboxie-Plus-ARM64", StringComparison.Ordinal));
        var architectureStart = script.IndexOf("Function AppWrapCheckArchitecture", StringComparison.Ordinal);
        var architectureEnd = architectureStart < 0 ? -1 : script.IndexOf("FunctionEnd", architectureStart, StringComparison.Ordinal);
        var architectureBody = architectureEnd > architectureStart ? script[architectureStart..architectureEnd] : "";
        check("AppWrap setup refuses non-AMD64 hosts before installation",
            architectureBody.Contains("PROCESSOR_ARCHITECTURE", StringComparison.Ordinal)
            && architectureBody.Contains("${If} $0 != \"AMD64\"", StringComparison.Ordinal)
            && architectureBody.Contains("Abort", StringComparison.Ordinal)
            && script.Contains("Call AppWrapCheckArchitecture", StringComparison.Ordinal));
        check("optional setup stays unchecked and is labelled missing-only with network driver effects",
            script.Contains("Section /o \"Optional Sandboxie-Plus (missing only; download/driver/admin)\"", StringComparison.Ordinal)
            && script.Contains("${GetOptions} $R0 \"/INSTALLSANDBOXIE\" $R1", StringComparison.Ordinal));
        check("downloader has only the explicit optional section entry point",
            script.Split("Call BootstrapSandboxie", StringSplitOptions.None).Length == 2
            && script.IndexOf("Call BootstrapSandboxie", StringComparison.Ordinal)
                > script.IndexOf("Section /o \"Optional Sandboxie-Plus", StringComparison.Ordinal)
            && script.Replace("\r\n", "\n", StringComparison.Ordinal)
                .Contains("IfErrors +2\n    SectionSetFlags ${SecSandboxie} 1", StringComparison.Ordinal));
        var start = script.IndexOf("Function BootstrapSandboxie", StringComparison.Ordinal);
        var end = script.IndexOf("FunctionEnd", start, StringComparison.Ordinal);
        var bootstrap = script[start..end];
        var download = bootstrap.IndexOf("Invoke-WebRequest", StringComparison.Ordinal);
        var preserve = bootstrap.IndexOf("An existing Sandboxie installation is unsupported", StringComparison.Ordinal);
        var preservedReturn = bootstrap.IndexOf("    Return", preserve, StringComparison.Ordinal);
        check("existing state is preserved before optional downloader script creation",
            preserve >= 0 && preservedReturn > preserve && download > preservedReturn
            && bootstrap.Contains("${OrIf} $5 != \"absent\"", StringComparison.Ordinal)
            && bootstrap.Contains("GetFileAttributesW(w r1) i .r8 ?e", StringComparison.Ordinal));
        check("both registry views and uncertain key access are checked before selected downloads",
            bootstrap.Contains("i 0x20119, *p .r8", StringComparison.Ordinal)
            && bootstrap.Contains("i 0x20219, *p .r8", StringComparison.Ordinal)
            && bootstrap.Contains("${ElseIf} $9 != 2", StringComparison.Ordinal)
            && bootstrap.Contains("${AndIf} $9 != 3", StringComparison.Ordinal)
            && bootstrap.Contains("${AndIf} $6 != \"unknown\"", StringComparison.Ordinal)
            && bootstrap.Contains("${OrIf} $6 != \"absent\"", StringComparison.Ordinal)
            && bootstrap.Contains("RegCloseKey(p r8)", StringComparison.Ordinal));
        check("path absence requires exact missing errors with immediate native error capture",
            bootstrap.Contains("GetFileAttributesW(w r1) i .r8 ?e", StringComparison.Ordinal)
            && bootstrap.Contains("GetFileAttributesW(w \"$1\\Start.exe\") i .r8 ?e", StringComparison.Ordinal)
            && bootstrap.Contains("${If} $7 == 2", StringComparison.Ordinal)
            && bootstrap.Contains("${OrIf} $7 == 3", StringComparison.Ordinal)
            && bootstrap.Contains("IntOp $7 $8 & 0x410", StringComparison.Ordinal)
            && bootstrap.Contains("${OrIf} $4 != \"absent\"", StringComparison.Ordinal)
            && !bootstrap.Contains("${FileExists}", StringComparison.Ordinal));
        check("driver-only and uncertain driver registry state cannot be treated as absent",
            bootstrap.Contains("Services\\SbieDrv\", i 0, i 0x20019", StringComparison.Ordinal)
            && bootstrap.Contains("${AndIf} $R4 == \"present\"", StringComparison.Ordinal)
            && bootstrap.Contains("${OrIf} $6 != \"absent\"", StringComparison.Ordinal));
        check("unknown unreadable and non-AMD64 architectures refuse before downloader creation",
            bootstrap.Contains("StrCpy $3 \"unknown\"", StringComparison.Ordinal)
            && bootstrap.Contains("IfErrors aw_sbie_architecture_unsupported", StringComparison.Ordinal)
            && bootstrap.Contains("StrCmp $3 \"AMD64\" aw_sbie_architecture_supported", StringComparison.Ordinal)
            && bootstrap.IndexOf("aw_sbie_architecture_unsupported:", StringComparison.Ordinal) < download
            && bootstrap.IndexOf("  Return", bootstrap.IndexOf("aw_sbie_architecture_unsupported:", StringComparison.Ordinal), StringComparison.Ordinal) < download);
        check("setup no longer treats newer unknown or unreadable versions as compatible",
            bootstrap.Contains("${AndIf} $0 == \"${SBIE_VERSION}\"", StringComparison.Ordinal)
            && !bootstrap.Contains("${VersionCompare}", StringComparison.Ordinal)
            && !bootstrap.Contains("profiling is available", StringComparison.Ordinal));
        check("selected download remains exact-hash checked and interpreter failure cannot report success",
            bootstrap.Contains("if($$h -ne '${SBIE_SHA256_X64}'){ exit 11 }", StringComparison.Ordinal)
            && bootstrap.Contains("StrCpy $R1 -1", StringComparison.Ordinal)
            && bootstrap.Contains("IfErrors aw_sbie_interpreter_failed", StringComparison.Ordinal)
            && bootstrap.Contains("$SYSDIR\\WindowsPowerShell\\v1.0\\powershell.exe", StringComparison.Ordinal));
        check("planner construction and calls perform no dependency action",
            SandboxieBootstrapPlanner.Decide(SandboxieDetection.Absent).Action == SandboxieBootstrapAction.Install
            && SandboxieBootstrapPlanner.Decide(new(true, false, false, null, null)).Action == SandboxieBootstrapAction.RequiresManualUpdate);
        var publisher = File.ReadAllText(Path.Combine(repository, "tools", "Publish-AppWrap.ps1"));
        check("canonical distribution inventories root source-access notice with original notices",
            publisher.Contains("@('README.md','LICENSE','THIRD-PARTY-NOTICES.md','SOURCE-AVAILABILITY.md')", StringComparison.Ordinal));
        var version = XDocument.Load(Path.Combine(repository, "Directory.Build.props")).Descendants("Version").Single().Value;
        var sourceUrl = $"https://github.com/SeanShaffer88/AppWrap/releases/download/v{version}/AppWrap-source.zip";
        var checksumUrl = $"https://github.com/SeanShaffer88/AppWrap/releases/download/v{version}/SHA256SUMS-v{version}.txt";
        foreach (var relative in new[] { "SOURCE-AVAILABILITY.md", "third_party/sources/README.md", "third_party/sources/manifest.json" })
            check("source-access notice targets the published source asset: " + relative,
                File.ReadAllText(Path.Combine(repository, relative)).Contains(sourceUrl, StringComparison.Ordinal));
        check("source-access notice targets the published checksums",
            File.ReadAllText(Path.Combine(repository, "SOURCE-AVAILABILITY.md")).Contains(checksumUrl, StringComparison.Ordinal));
    }
}
