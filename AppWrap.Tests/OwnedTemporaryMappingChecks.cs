using System.Reflection;
using AppWrap.Build.Pipeline;
using AppWrap.Core;

/// <summary>Exact issued-root path mapping fixtures; no vendor API, application or sandbox is started.</summary>
internal static class OwnedTemporaryMappingChecks
{
    internal static void Run(string evidence, Action<string, bool> check)
    {
        var method = typeof(SandboxieProvider).GetMethod("LogicalCapturedFile", BindingFlags.Static | BindingFlags.NonPublic)!;
        string? Map(string relative, string? root) => (string?)method.Invoke(null, [relative, root]);
        var owned = Path.Combine(evidence, "owned-temp-map-" + Guid.NewGuid().ToString("N"));
        var temporary = Path.Combine(owned, "Temp"); Directory.CreateDirectory(temporary);
        var physical = Path.Combine(temporary, "receipt.txt"); File.WriteAllText(physical, "original inert temporary bytes");
        check("direct owned temporary file maps to the same exact issued absolute temporary path", Map("Temp/receipt.txt", owned) == physical
            && Map(@"tEmP\receipt.txt", owned) == physical && File.ReadAllText(physical) == "original inert temporary bytes");
        check("owned temporary mapping requires explicit issued context and leaves default mapping unavailable", Map("Temp/receipt.txt", null) == null);
        foreach (var invalid in new[] { "Temp2/receipt.txt", "Other/receipt.txt", "Temp", "Temp/", "Temp//receipt.txt", "Temp/../receipt.txt",
            "Temp/./receipt.txt", "Temp/C:/receipt.txt", @"C:\foreign\Temp\receipt.txt", @"\\foreign\Temp\receipt.txt", "Temp/a|b.txt" })
            check("temporary mapping refuses siblings unknown roots empty traversal absolute and invalid relative paths", Map(invalid, owned) == null);
        check("existing drive mapping retains priority and exact legacy behavior", Map(@"drive\C\Temp\receipt.txt", owned) == @"C:\Temp\receipt.txt"
            && Map(@"drive\C\Temp\receipt.txt", null) == @"C:\Temp\receipt.txt");
        check("existing user mapping retains priority with or without owned context", Map(@"user\current\Temp\receipt.txt", owned)
            == Map(@"user\current\Temp\receipt.txt", null));
        bool Refuses(string root)
        {
            try { return Map("Temp/receipt.txt", root) == null; }
            catch (TargetInvocationException error) when (error.InnerException is UserInputException) { return true; }
        }
        check("temporary mapping never adopts a relative or network root context", Refuses("relative") && Refuses(@"\\foreign\box"));
        check("foreign absolute input cannot replace the current issued root", Map(@"C:\foreign\Temp\receipt.txt", owned) == null
            && Map("Temp/receipt.txt", owned)!.StartsWith(temporary + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase));
    }
}
