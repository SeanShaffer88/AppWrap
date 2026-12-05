using System.IO;
using AppWrap.Core;
using AppWrap.Build;
using AppWrap.Generators;

internal static class LongStageChecks
{
    internal static async Task Run(string root, string evidence, AppWrapInput input, Action<string, bool> check)
    {
        var appName = "AppWrapLifecycle-20261121-9f6a82c1";
        var id = PortableAppsGenerator.PackageId(input with { AppName = appName });
        var ownedName = "long-stage-regression-" + Guid.NewGuid().ToString("N")[..8];
        var legacyTail = Path.Combine(ownedName, "appwrap-state", "Builds", new string('a', 32), id, "Other", "Source") + "\\..\\..\\..\\" + id + "_1.0.0_English.paf.exe";
        var tempRoot = Path.GetTempPath().TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
        var prefixName = "AppWrap-long-stage";
        var padding = Math.Max(0, 261 - (tempRoot.Length + 1 + prefixName.Length + 1 + legacyTail.Length));
        var work = Path.Combine(tempRoot, prefixName + new string('p', padding));
        var owned = Path.Combine(work, ownedName);
        if (Directory.Exists(owned)) throw new IOException("Long-stage regression requires a new directory.");
        var output = Path.Combine(owned, "pairs"); Directory.CreateDirectory(output);
        var standard = input with { AppName = appName, AppVersion = "1.0.0", OutputPath = Path.Combine(output, "long-name-Setup.exe"), Mode = OutputMode.Standard };
        var portable = standard with { OutputPath = Path.Combine(output, "long-name-Portable.paf.exe"), Mode = OutputMode.PortableApps };
        var oldRawOutput = Path.Combine(owned, "appwrap-state", "Builds", new string('a', 32), id, "Other", "Source") + "\\..\\..\\..\\" + id + "_1.0.0_English.paf.exe";
        check("long-stage regression exercises legacy relative path beyond 260", oldRawOutput.Length > 260);
        var result = await new BuildService(root, Path.Combine(owned, "appwrap-state")).BuildBothAsync(standard, portable, CancellationToken.None);
        check("short private portable stage handles long application identifier", result.Standard.Bytes > 10000 && result.Portable.Bytes > 10000 && File.Exists(result.Standard.OutputPath) && File.Exists(result.Portable.OutputPath));
        check("long-stage public application ID remains unchanged", PortableAppsGenerator.PackageId(portable) == id);
        File.WriteAllText(Path.Combine(owned, "result.json"), System.Text.Json.JsonSerializer.Serialize(new { legacyRawPathLength = oldRawOutput.Length, result }, new System.Text.Json.JsonSerializerOptions { WriteIndented = true }));
    }
}
