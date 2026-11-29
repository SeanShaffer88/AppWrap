using System.Reflection;
using AppWrap.Build.Pipeline;
using AppWrap.Build.Audit;
using AppWrap.Core.Audit;

/// <summary>Original pure predicate/resource fixtures; no vendor, hive access, native capture or sharing-error waiver.</summary>
internal static class OwnedHiveArtifactChecks
{
    public static void Run(string evidence, Action<string, bool> check)
    {
        const BindingFlags flags = BindingFlags.Static | BindingFlags.NonPublic;
        var classify = typeof(SandboxieProvider).GetMethod("ClassifyOwnedHiveArtifact", flags) ?? throw new MissingMethodException("Owned hive classifier");
        var account = typeof(SandboxieProvider).GetMethod("AccountCaptureFile", flags) ?? throw new MissingMethodException("Capture accounting");
        string Kind(string relative) => classify.Invoke(null, new object[] { relative })?.ToString() ?? throw new InvalidDataException("Missing artifact classification.");
        (string Kind, int Count, long Bytes) Account(string path, FileAttributes attributes, long size, PortabilizationLimits limits, int count = 0, long bytes = 0)
        {
            object[] arguments = [path, attributes, size, limits, count, bytes];
            var result = account.Invoke(null, arguments)?.ToString() ?? throw new InvalidDataException("Missing accounting classification.");
            return (result, (int)arguments[4], (long)arguments[5]);
        }
        bool Refuses(string path, FileAttributes attributes, long size, PortabilizationLimits limits, int count = 0, long bytes = 0)
        {
            try { Account(path, attributes, size, limits, count, bytes); return false; }
            catch (TargetInvocationException error) when (error.InnerException is IOException) { return true; }
        }
        const string guid = "{c2f28723-ebcc-11f1-be95-dc567b56df04}";
        var prefix = "RegHive" + guid;
        var firstContainer = prefix + ".TMContainer00000000000000000001.regtrans-ms";
        var secondContainer = prefix + ".TMContainer00000000000000000002.regtrans-ms";
        var observed = new (string Name, string Kind, long Bytes)[]
        {
            ("RegHive", "EngineHive", 32768), ("RegHive.LOG1", "EngineLog", 8192), ("RegHive.LOG2", "EngineLog", 20480),
            (prefix + ".TM.blf", "EngineTransaction", 65536),
            (firstContainer, "EngineTransaction", 524288), (secondContainer, "EngineTransaction", 524288)
        };
        foreach (var item in observed)
        {
            check("exact observed owned hive family is classified: " + item.Name, Kind(item.Name) == item.Kind);
            check("owned hive family comparison is ordinal case insensitive: " + item.Name,
                Kind(item.Name.ToLowerInvariant()) == item.Kind && Kind(item.Name.ToUpperInvariant()) == item.Kind);
            foreach (var nested in new[] { "drive\\c\\App\\" + item.Name, "user/fixture/" + item.Name, ".\\" + item.Name, "other-box\\" + item.Name })
                check("engine spelling under app/user/another box is ordinary capture: " + nested, Kind(nested) == "None");
        }
        var rejected = new[]
        {
            "", ".RegHive", " RegHive", "RegHive ", "RegHive.", "RegHive.LOG", "RegHive.LOG0", "RegHive.LOG3", "RegHive.LOG01",
            "RegHive.txt", "RegHive.payload", "RegHive.backup", "RegHive.sav", "RegHive.alt", "RegHive.LOG1.extra", "RegHive::$DATA",
            "RegHive" + guid.Trim('{', '}') + ".TM.blf", "RegHive{" + guid + "}.TM.blf", "RegHive{bad}.TM.blf",
            "RegHive{c2f28723-ebcc-11f1-be95-dc567b56df0g}.TM.blf", "RegHive{c2f2872-ebcc-11f1-be95-dc567b56df04}.TM.blf",
            "RegHive{c2f28723ebcc-11f1-be95-dc567b56df04}.TM.blf", "RegHive{c2f28723-ebcc-11f1-be95-dc567b56df04-0000}.TM.blf",
            prefix + ".TM.blf.extra", prefix + ".TM.blf ", prefix + ".TMContainer0000000000000000001.regtrans-ms",
            prefix + ".TMContainer000000000000000000001.regtrans-ms", prefix + ".TMContainer+0000000000000000001.regtrans-ms",
            prefix + ".TMContainer-0000000000000000001.regtrans-ms", prefix + ".TMContainer0000000000000000000a.regtrans-ms",
            prefix + ".TMContainer0000000000000000000\u0661.regtrans-ms", prefix + ".TMContainer0000000000000000000\uFF11.regtrans-ms",
            firstContainer + ".extra", prefix + ".TMContainer00000000000000000001.regtrans-ms:stream",
            "drive\\c\\RegHive.payload", "drive/c/RegHive.LOG1", "../RegHive", prefix + "/.TM.blf"
        };
        foreach (var name in rejected) check("unknown malformed or nested hive spelling is not excluded: " + name, Kind(name) == "None");

        // An actual owned file-sharing failure remains a failure for the ordinary path.
        // This is file-reader/predicate proof, not a fake native hive-capture success.
        var fileRoot = Path.Combine(evidence, "owned-hive-ordinary-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(fileRoot);
        var ordinaryPath = Path.Combine(fileRoot, "RegHive.payload");
        const string original = "owned ordinary file bytes retained";
        File.WriteAllText(ordinaryPath, original);
        bool sharingRefused = false;
        using (var locked = new FileStream(ordinaryPath, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
        {
            try { using var reader = PortabilizationFiles.Open(ordinaryPath); }
            catch (IOException error) when ((error.HResult & 0xffff) is 32 or 33) { sharingRefused = true; }
            check("locked unknown RegHive-dot ordinary file is not an infrastructure skip or swallowed IO success",
                Kind("RegHive.payload") == "None" && sharingRefused);
        }
        using (var ordinaryReader = PortabilizationFiles.Open(ordinaryPath))
            check("ordinary unknown-suffix data remains available after its sharing conflict clears",
                ordinaryReader.Length == original.Length && File.ReadAllText(ordinaryPath) == original);
        check("unknown suffix and nested engine spelling stay eligible for ordinary file and prior-absence tracking",
            Kind("RegHive.payload") == "None" && Kind("RegHive.LOG3") == "None"
            && Kind("drive\\c\\App\\RegHive.payload") == "None" && Kind("drive\\c\\App\\" + firstContainer) == "None");

        var generous = new PortabilizationLimits(MaxFiles: 20, MaxCaptureBytes: 2_000_000);
        int totalCount = 0; long totalBytes = 0;
        foreach (var item in observed)
        {
            var result = Account(item.Name, FileAttributes.Archive | FileAttributes.Hidden | FileAttributes.System, item.Bytes, generous, totalCount, totalBytes);
            totalCount = result.Count; totalBytes = result.Bytes;
            check("excluded engine storage still consumes count and bytes: " + item.Name,
                result.Kind == item.Kind && totalCount > 0 && totalBytes >= item.Bytes);
        }
        check("all six observed engine files count against the same checkpoint resource budget", totalCount == 6 && totalBytes == observed.Sum(item => item.Bytes));
        var ordinary = Account("RegHive.payload", FileAttributes.Archive, 17, generous, totalCount, totalBytes);
        check("unknown RegHive-dot file stays ordinary captured data and consumes resources",
            ordinary.Kind == "None" && ordinary.Count == 7 && ordinary.Bytes == totalBytes + 17);
        var nestedOrdinary = Account("drive\\c\\App\\RegHive.LOG1", FileAttributes.Hidden | FileAttributes.System, 9, generous, ordinary.Count, ordinary.Bytes);
        check("nested same spelling and hidden/system flags never reserve an application file",
            nestedOrdinary.Kind == "None" && nestedOrdinary.Count == 8 && nestedOrdinary.Bytes == totalBytes + 26);
        foreach (var attributes in new[] { FileAttributes.ReparsePoint, FileAttributes.Directory, FileAttributes.ReparsePoint | FileAttributes.Directory })
            check("engine names cannot bypass directory or reparse validation: " + attributes, Refuses(firstContainer, attributes, 1, generous));
        check("unreadable negative metadata length is failure rather than zero-byte infrastructure", Refuses("RegHive", FileAttributes.Normal, -1, generous));
        check("unknown ordinary app file retains metadata errors", Refuses("drive\\c\\App\\settings.ini", FileAttributes.Normal, -1, generous));
        check("huge excluded engine container cannot bypass byte budget", Refuses(firstContainer, FileAttributes.Normal, long.MaxValue, generous));
        check("count limit includes engine infrastructure", Refuses("RegHive.LOG1", FileAttributes.Normal, 0, new(MaxFiles: 6, MaxCaptureBytes: 2_000_000), 6, totalBytes));
        check("aggregate byte limit includes prior engine infrastructure", Refuses("settings.ini", FileAttributes.Normal, 1, new(MaxFiles: 20, MaxCaptureBytes: totalBytes), 6, totalBytes));
        var exact = Account("RegHive", FileAttributes.Normal, 10, new(MaxFiles: 1, MaxCaptureBytes: 10));
        check("an exact budget boundary is accounted without a fabricated content hash", exact == ("EngineHive", 1, 10L));
        check("negative count byte counters and already-exceeded budgets are refused",
            Refuses("RegHive", FileAttributes.Normal, 1, generous, -1, 0)
            && Refuses("RegHive", FileAttributes.Normal, 1, generous, 0, -1)
            && Refuses("RegHive", FileAttributes.Normal, 0, generous, 0, generous.MaxCaptureBytes + 1));
        var last = Account("RegHive", FileAttributes.Normal, 0, new(MaxFiles: int.MaxValue, MaxCaptureBytes: long.MaxValue), int.MaxValue - 1, long.MaxValue);
        check("resource accounting prevents counter overflow at maximum values", last.Count == int.MaxValue && last.Bytes == long.MaxValue
            && Refuses("RegHive", FileAttributes.Normal, 0, new(MaxFiles: int.MaxValue, MaxCaptureBytes: long.MaxValue), last.Count, last.Bytes)
            && Refuses("RegHive", FileAttributes.Normal, 1, new(MaxFiles: int.MaxValue, MaxCaptureBytes: long.MaxValue), 0, long.MaxValue));
    }
}
