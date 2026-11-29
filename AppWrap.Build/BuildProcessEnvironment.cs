namespace AppWrap.Build;

/// <summary>Declared compiler search paths and owned scratch; no caller-supplied tool/config discovery.</summary>
public static class BuildProcessEnvironment
{
    public static IReadOnlyDictionary<string, string?> ForNsis(string nsisDirectory, string ownedStage)
    {
        Core.InputRules.SafePath(nsisDirectory); Core.InputRules.SafePath(ownedStage);
        var temporary = Path.Combine(ownedStage, "compiler-temp"); Directory.CreateDirectory(temporary);
        return new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase)
        {
            ["NSISDIR"] = Path.GetFullPath(nsisDirectory), ["NSISCONFDIR"] = Path.GetFullPath(nsisDirectory),
            ["PATH"] = Environment.SystemDirectory, ["TEMP"] = temporary, ["TMP"] = temporary
        };
    }
    public static IReadOnlyDictionary<string, string?> ForInno(string ownedStage)
    {
        Core.InputRules.SafePath(ownedStage); var temporary = Path.Combine(ownedStage, "compiler-temp"); Directory.CreateDirectory(temporary);
        return new Dictionary<string, string?> { ["PATH"] = Environment.SystemDirectory, ["TEMP"] = temporary, ["TMP"] = temporary };
    }
}
