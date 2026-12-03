namespace AppWrap.Core.Pipeline;

/// <summary>
/// What a Sandboxie detection pass found on this machine. Detection is
/// platform work (registry + files, in AppWrap.Build); the decision over
/// it is pure and lives here so the installer bootstrap and the profiler
/// agree on what "ready" means.
/// </summary>
public sealed record SandboxieDetection(
    bool UninstallKeyPresent,
    bool ServicePresent,
    bool StartExePresent,
    string? InstalledVersion,
    string? InstallPath)
{
    /// <summary>Nothing that looks like Sandboxie-Plus was found.</summary>
    public static SandboxieDetection Absent { get; } = new(false, false, false, null, null);

    /// <summary>The service and launcher are present; this is detection, not trust or readiness proof.</summary>
    public bool LooksInstalled => ServicePresent && StartExePresent;
}

public enum SandboxieBootstrapAction
{
    /// <summary>The exact supported version is detected; runtime readiness still needs validation.</summary>
    Ready,
    /// <summary>No working install: download and silently install the pinned release.</summary>
    Install,
    /// <summary>Legacy action value retained for compatibility; current planning never silently upgrades existing state.</summary>
    Upgrade,
    /// <summary>Existing unsupported, partial or unreadable state is preserved for manual compatible setup.</summary>
    RequiresManualUpdate,
}

/// <summary>The bootstrap decision and the plain-language reason, fit for an install log.</summary>
public sealed record SandboxieBootstrapDecision(SandboxieBootstrapAction Action, string Reason);

/// <summary>
/// The optional setup decision. Only a completely absent dependency is eligible
/// for an explicitly selected installation. Existing state is retained unless
/// it is the exact supported version; even that detection is not runtime proof.
/// </summary>
public static class SandboxieBootstrapPlanner
{
    public static SandboxieBootstrapDecision Decide(SandboxieDetection detection, SandboxieLock? pin = null)
    {
        ArgumentNullException.ThrowIfNull(detection);
        pin ??= SandboxieLock.Pinned;
        var anyExistingState = detection.UninstallKeyPresent || detection.ServicePresent
            || detection.StartExePresent || !string.IsNullOrEmpty(detection.InstalledVersion)
            || !string.IsNullOrEmpty(detection.InstallPath);
        if (!anyExistingState)
            return new(SandboxieBootstrapAction.Install,
                $"Sandboxie-Plus is absent; an explicitly selected setup component may install pinned {pin.Version}.");
        if (detection.LooksInstalled && string.Equals(detection.InstalledVersion, pin.Version, StringComparison.Ordinal))
            return new(SandboxieBootstrapAction.Ready,
                $"Sandboxie-Plus {pin.Version} is present and left unchanged; exact core identity, services and effective isolation policy still require runtime validation.");
        return new(SandboxieBootstrapAction.RequiresManualUpdate,
            $"Existing Sandboxie state is unsupported, partial or unreadable and was left unchanged. Automatic analysis requires exactly Sandboxie-Plus {pin.Version}; review compatible setup manually. Offline authoring and builds remain available.");
    }

    /// <summary>Numeric dotted-version comparison ("1.18.8" &lt; "1.19"); non-numeric suffixes are ignored.</summary>
    public static int CompareVersions(string left, string right)
    {
        var a = Parts(left);
        var b = Parts(right);
        for (var i = 0; i < Math.Max(a.Length, b.Length); i++)
        {
            var x = i < a.Length ? a[i] : 0;
            var y = i < b.Length ? b[i] : 0;
            if (x != y) return x.CompareTo(y);
        }
        return 0;
    }

    private static int[] Parts(string version) =>
        version.Split('.', '-', '+').Select(part =>
        {
            var digits = new string(part.TakeWhile(char.IsAsciiDigit).ToArray());
            return digits.Length > 0 && int.TryParse(digits, out var value) ? value : 0;
        }).ToArray();
}
