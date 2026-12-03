using System.Reflection;
using AppWrap.Build.Audit;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

/// <summary>Immutable captured-path fixtures; no extractor, installer, application or sandbox is started.</summary>
internal static class MsiPayloadRootChecks
{
    internal static void Run(Action<string, bool> check)
    {
        const string requested = @"C:\AppWrapCapture\fixture";
        const string nested = requested + @"\SourceDir\Programs\AWFixture";
        var method = typeof(PortabilizationService).GetMethod("DiscoverPayloadRoot", BindingFlags.Static | BindingFlags.NonPublic)!;
        SandboxCapturedFile File(string path, string state = "Present") => new("inert physical path", path, path, "inert", 1, state);
        string Root(SandboxCapturedFile[] files, string? anchor = "bin/AWFixture.exe")
        {
            var snapshot = new SandboxCaptureCheckpoint(Guid.NewGuid(), "AW_inert", new("inert", "inert", "inert"),
                PortabilizationStage.CapturingInstall, DateTimeOffset.UnixEpoch, files, [], [], true);
            return (string)method.Invoke(null, [snapshot, requested, new PortabilizationMetadata("AWFixture", "1.0"), anchor])!;
        }
        var exe = File(nested + @"\bin\AWFixture.exe");
        var resource = File(nested + @"\bin\resource.txt");
        check("MSI exact nested launch anchor adopts SourceDir Programs application root with all companion data",
            Root([exe, resource]) == nested);
        check("MSI direct exact launch anchor retains the requested root even with other payload siblings",
            Root([File(requested + @"\bin\AWFixture.exe"), exe, resource]) == requested);
        check("MSI anchor comparison accepts case differences and either slash without changing the relative selection",
            Root([exe, resource], @"BIN\awfixture.EXE") == nested
            && Root([exe with { LogicalPath = exe.LogicalPath!.Replace('\\', '/') }, resource], "bin/AWFixture.exe") == nested);
        check("MSI missing exact executable retains the complete requested tree", Root([resource]) == requested);
        check("MSI duplicate exact suffix in separate roots refuses to select either", Root([exe, resource,
            File(requested + @"\SourceDir\Programs\Other\bin\AWFixture.exe")]) == requested);
        check("MSI sibling companion data prevents narrowing and data loss", Root([exe, resource,
            File(requested + @"\SourceDir\Programs\shared.dat")]) == requested);
        check("MSI launch anchor matches entire path segments rather than filename or directory suffixes",
            Root([File(nested + @"\notbin\AWFixture.exe"), resource]) == requested
            && Root([File(nested + @"\bin\OtherAWFixture.exe"), resource]) == requested
            && Root([File(nested + @"\bin\AWFixture.exe.config"), resource]) == requested);
        check("MSI deleted and outside exact anchors cannot select a root", Root([exe with { DeletionState = "Deleted" }, resource,
            File(@"C:\outside\bin\AWFixture.exe"), File(requested + @"-other\bin\AWFixture.exe")]) == requested);
        check("MSI deleted or outside companions do not change the present payload root", Root([exe, resource,
            File(requested + @"\old.dat", "Deleted"), File(@"C:\outside\state.ini")]) == nested);
        check("no explicit selection keeps legacy requested-root behavior for MSI and non-MSI callers",
            Root([exe, resource], null) == requested);
        check("empty MSI capture cannot invent an anchored root", Root([]) == requested);
    }
}
