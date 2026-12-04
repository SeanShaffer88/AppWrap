using System.Collections.Immutable;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Runtime.InteropServices;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;
using Microsoft.Win32.SafeHandles;

namespace AppWrap.Build.Pipeline;

public sealed partial class SandboxieProvider
{
    private sealed class CaptureState(SandboxCaptureLease lease, SandboxieBoxSpec spec, PortabilizationLimits limits,
        PortabilizationSandboxNative native, ulong created, string? registryValidationSid = null)
    {
        internal readonly SandboxCaptureLease Lease = lease;
        internal readonly SandboxieBoxSpec Spec = spec;
        internal readonly PortabilizationLimits Limits = limits;
        internal readonly PortabilizationSandboxNative Native = native;
        internal readonly ulong Created = created;
        internal readonly string? RegistryValidationSid = registryValidationSid;
        internal SafeRegistryHandle? Hive;
        internal SandboxCaptureCheckpoint? Previous;
        internal readonly List<CoverageIssue> Issues = [];
        internal bool HiveAccessFailed;
        internal bool ValidationLaunchAttempted;
        internal bool RegistryJournalObserved;
        internal readonly string RegistryEngineIdentity = RegistryDeletionJournal.BootstrapEngineIdentity;
        internal SandboxRegistryEngineBootstrapBaseline? RegistryEngineBootstrapBaseline;
        internal IReadOnlyDictionary<string, ImmutableArray<string>> EffectivePolicy = ImmutableDictionary<string, ImmutableArray<string>>.Empty;
    }
    private readonly Dictionary<Guid, CaptureState> captures = [];
    public SandboxCaptureReadiness InspectCapture()
    {
        try
        {
            if (installPath == null) throw new IOException("Install Sandboxie-Plus 1.19.1/core 5.74.1 separately to use isolated capture.");
            PortabilizationSandboxNative.InspectInstallation(installPath);
            var plus = FileVersionInfo.GetVersionInfo(Path.Combine(installPath, "SandMan.exe"));
            if (plus.FileMajorPart != 1 || plus.FileMinorPart != 19 || plus.FileBuildPart != 1) throw new IOException("This adapter requires Sandboxie-Plus 1.19.1.");
            var tools = PortabilizationSandboxNative.ToolNames.Concat(new[] { "SandMan.exe" }).Select(name =>
            {
                var path = Path.Combine(installPath, name); InputRules.SafePath(path);
                return new PortabilizationToolIdentity("Sandboxie " + name, path, BrandingAssets.Hash(path), FileVersionInfo.GetVersionInfo(path).FileVersion ?? "");
            }).ToImmutableArray();
            return new(true, "Sandboxie 5.74.1 x64 identities are present; isolated execution revalidates offline trust, policy and API roots.", []) { Tools = tools };
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException or System.ComponentModel.Win32Exception)
        { return new(false, error.Message, [new("Sandbox prerequisite", "", error.Message)]); }
    }
    private CaptureState Require(SandboxCaptureLease lease)
    {
        lock (captures)
        {
            if (!captures.TryGetValue(lease.LeaseId, out var state) || !ReferenceEquals(state.Lease, lease)
                || !owned.TryGetValue(lease.BoxName, out var spec) || spec != state.Spec)
                throw new UserInputException("This sandbox lease was not issued by this provider or has already been closed.");
            return state;
        }
    }
    // Internal same-provider evidence binding. A publicly constructible descriptive DTO
    // or JSON import cannot mint this in-session reference or adopt an existing lease.
    internal bool OwnsRegistryEngineBootstrapBaseline(SandboxCaptureLease lease, SandboxRegistryEngineBootstrapBaseline baseline)
    {
        var state = Require(lease);
        return state.Spec.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2
            && ReferenceEquals(state.RegistryEngineBootstrapBaseline, baseline)
            && baseline.LeaseId == lease.LeaseId && baseline.BoxName == lease.BoxName && baseline.Roots == lease.Roots
            && baseline.EngineIdentity == state.RegistryEngineIdentity && baseline.SourceIdentity == RegistryDeletionJournal.BootstrapSourceIdentity
            && baseline.Records.SequenceEqual(RegistryDeletionJournal.BootstrapRecords);
    }
    private static Dictionary<string, string> StrictSettings(SandboxieBoxSpec spec)
    {
        ValidateRegistryMode(spec);
        return new(StringComparer.OrdinalIgnoreCase)
    {
        ["ConfigLevel"] = "10",
        ["Enabled"] = "y", ["FileRootPath"] = Path.GetFullPath(spec.FileRootPath),
        ["KeyRootPath"] = @"\Registry\User\AppWrap_" + spec.BoxName,
        ["IpcRootPath"] = @"\Sandbox\AppWrap\" + spec.BoxName,
        ["AutoDelete"] = "n", ["AutoRecover"] = "n", ["RecoverFolder"] = "",
        ["BlockNetworkFiles"] = "y", ["ClosedFilePath"] = "InternetAccessDevices",
        ["NetworkAccess"] = "*,Block", ["DropAdminRights"] = "y", ["AutoExec"] = "",
        ["UseFileDeleteV2"] = "n", ["UseRegDeleteV2"] = spec.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2 ? "y" : "n", ["UseVolumeSerialNumbers"] = "n",
        ["CopyLimitKb"] = "8388608", ["NotifyDirectAccessDenied"] = "n", ["AllowNetworkAccess"] = "n",
        ["NoSecurityIsolation"] = "n", ["NoSysCallHooks"] = "n", ["NoSysCallCheck"] = "n", ["AllowRawDiskAccess"] = "n",
        ["UseRuleSpecificity"] = "n", ["ClosedIpcPath"] = RequiredBlockedIpc[0], ["ClosedClsid"] = CacheClsid
        };
    }
    private static void ValidateRegistryMode(SandboxieBoxSpec spec)
    {
        if (!Enum.IsDefined(spec.RegistryDeletionMode)) throw new UserInputException("Choose a supported owned registry deletion mode.");
        if (spec.RegistryDeletionMode == RegistryDeletionMode.LegacyRetained)
        {
            if (!spec.RegistryValidationBranches.IsDefaultOrEmpty) throw new UserInputException("Legacy capture does not accept V2 validation restrictions.");
            return;
        }
        var canonical = SandboxieBoxSpec.PackagedValidation(spec.FileRootPath, spec.RegistryValidationBranches);
        if (!canonical.RegistryValidationBranches.SequenceEqual(spec.RegistryValidationBranches, StringComparer.Ordinal))
            throw new UserInputException("Owned V2 validation restrictions must be canonical and immutable.");
    }
    private static string[][] CaptureConfigurationCommands(SandboxieBoxSpec spec)
    {
        // A fresh section must be initialized before a manager can observe it.
        // The first command is explicit and independent of dictionary order.
        return [["set", spec.BoxName, "ConfigLevel", "10"], .. StrictSettings(spec)
            .Where(pair => !pair.Key.Equals("ConfigLevel", StringComparison.OrdinalIgnoreCase))
            .Select(pair => pair.Value.Length == 0 ? new[] { "set", spec.BoxName, pair.Key }
                : new[] { "set", spec.BoxName, pair.Key, pair.Value })];
    }
    private static readonly string[] RequiredBlockedFiles = ["InternetAccessDevices", @"\Device\NamedPipe\UIA_PIPE_*", @"\Device\NamedPipe\WBServer*"];
    private static readonly string[] RequiredBlockedIpc = [@"\RPC Control\webcache_*", @"*\BaseNamedObjects\windows_webcache_counters_*",
        @"\RPC Control\OSPPCTransportEndpoint-*", @"\RPC Control\SPPCTransportEndpoint-*",
        @"*\BaseNamedObjects*\UIA_CONNECT_EVENT_*", @"*\BaseNamedObjects*\UIA_PIPEREADY_EVENT_*",
        @"*\BaseNamedObjects*\WB_WAIT", @"\RPC Control\LiveIdSvc"];
    private const string CacheClsid = "{0358B920-0AC7-461F-98F4-58E32CD89148}";
    private static readonly string[] ForbiddenEffectiveSettings =
    ["OpenKeyPath", "OpenWinClass", "OpenConfPath",
     "OpenCredentials", "BreakoutProcess", "BreakoutFolder", "BreakoutDocument", "ForceProcess", "ForceFolder",
     "AutoExec", "StartProgram", "StartService", "RunCommand", "RunStartCommand", "RunRecoverCommand", "RunDeleteCommand",
     "RecoverFolder", "ReadFilePath", "ReadKeyPath", "NormalKeyPath", "InternetAccess",
     "RpcMgmtSetComTimeout", "UnrestrictedSCM", "OpenProtectedStorage"];
    private static void ValidateLimits(PortabilizationLimits limits)
    {
        if (limits.MaxFiles is < 1 or > 50000 || limits.MaxDepth is < 1 or > 64 || limits.MaxCaptureBytes is < 1 or > 8589934592L
            || limits.MaxRegistryKeys is < 1 or > 100000 || limits.MaxRegistryValues is < 1 or > 1000000 || limits.TotalTimeoutSeconds is < 1 or > 86400)
            throw new UserInputException("Choose finite supported capture budgets.");
    }
    private static void ValidateSpec(SandboxieBoxSpec spec)
    {
        ValidateRegistryMode(spec);
        if (!Path.IsPathFullyQualified(spec.FileRootPath) || spec.FileRootPath.StartsWith(@"\\", StringComparison.Ordinal)
            || new DriveInfo(Path.GetPathRoot(spec.FileRootPath)!).DriveType is not (DriveType.Fixed or DriveType.Ram or DriveType.Removable))
            throw new UserInputException("Scratch storage must use a writable local volume or existing local RAM drive.");
        _ = SandboxieBoxConfig.Generate(spec); InputRules.SafePath(spec.FileRootPath);
        if (!Path.IsPathFullyQualified(spec.FileRootPath) || spec.BoxName.Length != 32
            || !spec.BoxName.StartsWith("AW_", StringComparison.Ordinal) || spec.BoxName[3..].Any(c => !char.IsAsciiHexDigit(c))
            || Path.GetPathRoot(spec.FileRootPath) == Path.GetFullPath(spec.FileRootPath))
            throw new UserInputException("Capture requires a new AppWrap box and a private local scratch subfolder.");
        if (Directory.Exists(spec.FileRootPath) && Directory.EnumerateFileSystemEntries(spec.FileRootPath).Any())
            throw new UserInputException("The capture scratch subfolder must be new or empty.");
    }
    public async Task<SandboxCaptureLease> OpenCaptureAsync(SandboxieBoxSpec spec, PortabilizationLimits limits, CancellationToken token)
    {
        ArgumentNullException.ThrowIfNull(spec); ArgumentNullException.ThrowIfNull(limits);
        ValidateLimits(limits); ValidateSpec(spec); token.ThrowIfCancellationRequested();
        await operations.WaitAsync(token).ConfigureAwait(false);
        PortabilizationSandboxNative? native = null;
        bool claimedThisCall = false;
        try
        {
            var readiness = InspectCapture();
            if (!readiness.Available) throw new IOException(readiness.Summary);
            native = new(installPath!); // Execute only: inspection never loads the vendor DLL.
            if (Lines(await Command(ConfigExe, ["query", "*"], token).ConfigureAwait(false)).Contains(spec.BoxName, StringComparer.OrdinalIgnoreCase))
                throw new UserInputException("The requested sandbox already exists. No existing box was adopted.");
            if (!owned.TryAdd(spec.BoxName, spec)) throw new UserInputException("The requested sandbox is already owned by another operation.");
            claimedThisCall = true;
            var configurationCommands = CaptureConfigurationCommands(spec);
            await Command(ConfigExe, configurationCommands[0], token).ConfigureAwait(false);
            foreach (var command in configurationCommands.Skip(1))
                await Command(ConfigExe, command, token).ConfigureAwait(false);
            foreach (var path in RequiredBlockedFiles.Skip(1))
                await Command(ConfigExe, ["append", spec.BoxName, "ClosedFilePath", path], token).ConfigureAwait(false);
            foreach (var path in RequiredBlockedIpc.Skip(1))
                await Command(ConfigExe, ["append", spec.BoxName, "ClosedIpcPath", path], token).ConfigureAwait(false);
            await Command(StartExe, ["/reload"], token).ConfigureAwait(false);
            // Only a positively recognized current-user Edge rule can add this one
            // denial during setup. Later policy changes must refuse, never expand a live lease.
            var setupNormalPaths = native.Effective(spec.BoxName, "NormalFilePath");
            string? setupEdgeDenial;
            try { setupEdgeDenial = RequiredEdgeDenial(setupNormalPaths); }
            catch (IOException error)
            {
                throw new PolicyRefusalException(error.Message, PolicyRefusalSnapshot.Capture(Guid.NewGuid(), "NormalFilePath",
                    "KnownHostEdgeRule", setupNormalPaths, [], false, null));
            }
            if (setupEdgeDenial is { } edgeDenial)
            {
                await Command(ConfigExe, ["append", spec.BoxName, "ClosedFilePath", edgeDenial], token).ConfigureAwait(false);
                await Command(StartExe, ["/reload"], token).ConfigureAwait(false);
            }
            var policy = VerifyPolicy(native, spec);
            var roots = native.Roots(spec.BoxName);
            ValidateRoots(spec, roots);
            var lease = new SandboxCaptureLease(Guid.NewGuid(), spec.BoxName, roots);
            string? registryValidationSid = null;
            if (spec.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2)
            {
                using var identity = WindowsIdentity.GetCurrent();
                registryValidationSid = identity.User?.Value ?? throw new IOException("The issuing current-user registry identity is unavailable.");
            }
            var state = new CaptureState(lease, spec, limits, native, (ulong)DateTime.UtcNow.ToFileTimeUtc(), registryValidationSid);
            state.EffectivePolicy = policy;
            state.Issues.Add(new("Host interop restrictions", "",
                "Analysis intentionally blocks host UI Automation, Office licensing, Windows Live/LiveId, WindowBlinds/theme and the recognized host Edge preference access. Target behavior depending on these interactions is not fully covered."));
            if (native.Members(spec.BoxName, roots, state.Created).Count != 0) throw new IOException("A newly owned box unexpectedly contains processes.");
            Directory.CreateDirectory(spec.FileRootPath); InputRules.SafePath(spec.FileRootPath);
            lock (captures) captures.Add(lease.LeaseId, state);
            native = null;
            return lease;
        }
        catch (Exception error)
        {
            if (claimedThisCall)
            {
                CleanupOutcome cleanup;
                using var recoveryDeadline = new CancellationTokenSource(TimeSpan.FromSeconds(30));
                try
                {
                    // No payload was launched by this call. Only remove the positively owned
                    // section after proving actual roots and an empty membership set; never
                    // terminate an independently launched process during partial setup recovery.
                    if (native == null) throw new IOException("Native ownership verification is unavailable.");
                    var roots = native.Roots(spec.BoxName); ValidateRoots(spec, roots);
                    if (native.Members(spec.BoxName, roots, 0).Count != 0) throw new IOException("Partially configured owned box contains active processes.");
                    cleanup = await RemoveConfiguration(spec, recoveryDeadline.Token).ConfigureAwait(false);
                }
                catch (Exception recoveryError)
                {
                    cleanup = new("Retained", [spec.FileRootPath], ["Owned setup requires recovery: " + spec.BoxName + " (" + recoveryError.GetType().Name + ")."]);
                }
                OperationCleanup.Attach(error, cleanup);
            }
            throw;
        }
        finally { native?.Dispose(); operations.Release(); }
    }
    private static void ValidateRoots(SandboxieBoxSpec spec, SandboxCaptureRoots roots)
    {
        if (!PortabilizationSandboxNative.DosPath(roots.FileRoot).TrimEnd('\\').Equals(Path.GetFullPath(spec.FileRootPath).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase)
            || !roots.KeyRoot.Equals(StrictSettings(spec)["KeyRootPath"], StringComparison.OrdinalIgnoreCase)
            || !roots.IpcRoot.Equals(StrictSettings(spec)["IpcRootPath"], StringComparison.OrdinalIgnoreCase))
            throw new IOException("Queried native sandbox roots differ from the positively owned configuration.");
    }
    private static IReadOnlyDictionary<string, ImmutableArray<string>> VerifyPolicy(PortabilizationSandboxNative native, SandboxieBoxSpec spec) =>
        ValidateEffectivePolicy(native.Effective, spec);
    /// <summary>Pure effective-policy boundary, shared by the qualified native reader and deferred regression fixtures.</summary>
    private static IReadOnlyDictionary<string, ImmutableArray<string>> ValidateEffectivePolicy(
        Func<string, string, IReadOnlyList<string>> effective, SandboxieBoxSpec spec) =>
        ValidateEffectivePolicyPaths(effective, spec, PolicyDriveDevice);
    private static IReadOnlyDictionary<string, ImmutableArray<string>> ValidateEffectivePolicyPaths(
        Func<string, string, IReadOnlyList<string>> effective, SandboxieBoxSpec spec, Func<string, string?> driveDevice)
    {
        var verificationId = Guid.NewGuid();
        var observed = new Dictionary<string, IReadOnlyList<string>>(StringComparer.OrdinalIgnoreCase);
        IReadOnlyList<string>? configLevel = null;
        // Diagnostic context only: a separate, non-atomic observation before any
        // acceptance guard. Failure means Unknown and never replaces a guard error.
        try { configLevel = effective(spec.BoxName, "ConfigLevel"); } catch (Exception) { }
        IReadOnlyList<string> Values(string key)
        {
            var actual = effective(spec.BoxName, key); observed[key] = actual;
            return actual; // Observation never substitutes for a fresh policy read.
        }
        PolicyRefusalException Refusal(string key, string guard, IReadOnlyList<string> actual, IReadOnlyList<string> expected, bool expectedEmpty, string? message = null) =>
            new(message ?? "Effective sandbox policy contains an unsupported setting: " + key + ". Further isolated execution was refused.",
                PolicyRefusalSnapshot.Capture(verificationId, key, guard, actual, expected, expectedEmpty, configLevel, "BeforeFirstGuardSeparateSample"));
        void Refuse(string key, IReadOnlyList<string>? expected = null, bool expectedEmpty = false) =>
            throw Refusal(key, "EffectivePolicy", observed.GetValueOrDefault(key) ?? [], expected ?? [], expectedEmpty);
        foreach (var key in ForbiddenEffectiveSettings)
            if (Values(key).Any(value => value.Length != 0)) Refuse(key, expectedEmpty: true);
        // These stronger modes force specificity even when UseRuleSpecificity=n.
        // Never write local n values that could mask a stronger inherited mode.
        foreach (var key in new[] { "UseSecurityMode", "RestrictDevices", "UsePrivacyMode" })
        {
            var mode = Values(key);
            if (mode.Count != 0 && !mode[0].Equals("n", StringComparison.OrdinalIgnoreCase))
                throw Refusal(key, "ClassicalMode", mode, ["n"], false, "The effective " + key + " mode is not supported by this classical-rule capture adapter. Stronger inherited security settings were preserved; further isolated execution was refused.");
        }
        foreach (var pair in StrictSettings(spec).Where(item => item.Value.Length != 0))
        {
            var values = Values(pair.Key);
            if (pair.Key is "ClosedFilePath" or "ClosedIpcPath" or "ClosedClsid")
            { if (!values.Contains(pair.Value, StringComparer.OrdinalIgnoreCase)) Refuse(pair.Key, [pair.Value]); }
            else if (pair.Key == "UseRuleSpecificity")
            { if (values.Count == 0 || !values[0].Equals("n", StringComparison.OrdinalIgnoreCase)) Refuse(pair.Key, ["n"]); }
            else if (pair.Key == "FileRootPath")
            { if (values.Count != 1 || !ExactPolicyFilePath(values[0], pair.Value, driveDevice)) Refuse(pair.Key, [pair.Value]); }
            else if (values.Count != 1 || !values[0].Equals(pair.Value, StringComparison.OrdinalIgnoreCase)) Refuse(pair.Key, [pair.Value]);
        }
        var closedIpc = Values("ClosedIpcPath");
        foreach (var path in RequiredBlockedIpc)
            if (!closedIpc.Contains(path, StringComparer.OrdinalIgnoreCase)) Refuse("ClosedIpcPath", RequiredBlockedIpc);
        foreach (var path in Values("OpenIpcPath"))
            if (!RequiredBlockedIpc.Contains(path, StringComparer.OrdinalIgnoreCase)
                || !closedIpc.Contains(path, StringComparer.OrdinalIgnoreCase)) Refuse("OpenIpcPath", RequiredBlockedIpc);
        var closedFiles = Values("ClosedFilePath");
        foreach (var path in RequiredBlockedFiles)
            if (!closedFiles.Contains(path, StringComparer.OrdinalIgnoreCase)) Refuse("ClosedFilePath", RequiredBlockedFiles);
        foreach (var (key, allowed) in new[] { ("OpenFilePath", RequiredBlockedFiles[1]), ("OpenPipePath", RequiredBlockedFiles[2]) })
            foreach (var path in Values(key).Where(value => value.Length != 0))
                if (!path.Equals(allowed, StringComparison.OrdinalIgnoreCase)
                    || !closedFiles.Contains(path, StringComparer.OrdinalIgnoreCase)) Refuse(key, [allowed]);
        var normalPaths = Values("NormalFilePath");
        string? edgeDenial;
        try { edgeDenial = RequiredEdgeDenial(normalPaths); }
        catch (IOException error)
        { throw Refusal("NormalFilePath", "KnownHostEdgeRule", normalPaths, [], false, error.Message); }
        if (edgeDenial != null && !closedFiles.Any(path => ExactPolicyFilePath(path, edgeDenial, driveDevice)))
            throw Refusal("ClosedFilePath", "KnownEdgeDenial", closedFiles, [edgeDenial], false,
                "Effective sandbox policy contains an unsupported setting: NormalFilePath. Further isolated execution was refused.");
        foreach (var clsid in Values("OpenClsid"))
            if (!clsid.Equals(CacheClsid, StringComparison.OrdinalIgnoreCase)
                || !Values("ClosedClsid").Contains(clsid, StringComparer.OrdinalIgnoreCase)) Refuse("OpenClsid", [CacheClsid]);
        // The stock selector is inert with an empty effective document list (checked above).
        foreach (var selector in Values("BreakoutDocumentProcess"))
            if (!selector.Equals("explorer.exe,y", StringComparison.OrdinalIgnoreCase)) Refuse("BreakoutDocumentProcess", ["explorer.exe,y"]);
        // This driver-enforced device deny is mandatory. BlockNetworkFiles alone only denies UNC files.
        // core/drv/file.c v1.19.1 lines 874ff confirms the InternetAccessDevices device set.
        // The installed driver can obtain its device list from this built-in template; verify it
        // as well so a user override cannot leave the token present while removing actual devices.
        var networkDevices = effective("TemplateNetworkPaths", "ClosedFilePath");
        foreach (var device in new[] { @"\Device\afd*", @"\Device\ip", @"\Device\ip6", @"\Device\udp", @"\Device\udp6",
            @"\Device\tcp", @"\Device\tcp6", @"\Device\http\*", @"\Device\rawip", @"\Device\rawip6", @"\Device\nsi" })
            if (!networkDevices.Contains(device, StringComparer.OrdinalIgnoreCase))
                throw Refusal("TemplateNetworkPaths.ClosedFilePath", "NetworkDeviceDeny", networkDevices, [device], false,
                    "The effective built-in network device deny template is missing a required path; isolated offline execution is refused.");
        // Retain only declared policy evidence; never retain unrelated global/user configuration.
        var evidence = StrictSettings(spec).Where(pair => pair.Value.Length != 0)
            .ToImmutableDictionary(pair => pair.Key, pair => ImmutableArray.Create(pair.Value), StringComparer.OrdinalIgnoreCase);
        return evidence.SetItem("ClosedIpcPath", RequiredBlockedIpc.ToImmutableArray())
            .SetItem("ClosedFilePath", RequiredBlockedFiles.Concat(edgeDenial is string knownEdge ? new[] { knownEdge } : Array.Empty<string>()).ToImmutableArray())
            .SetItem("OpenFilePath", Values("OpenFilePath").Where(value => value.Length != 0).ToImmutableArray())
            .SetItem("OpenPipePath", Values("OpenPipePath").Where(value => value.Length != 0).ToImmutableArray())
            .SetItem("NormalFilePath", Values("NormalFilePath").Where(value => value.Length != 0).ToImmutableArray())
            .SetItem("UseSecurityMode", Values("UseSecurityMode").ToImmutableArray())
            .SetItem("RestrictDevices", Values("RestrictDevices").ToImmutableArray())
            .SetItem("UsePrivacyMode", Values("UsePrivacyMode").ToImmutableArray())
            .SetItem("OpenIpcPath", Values("OpenIpcPath").ToImmutableArray())
            .SetItem("OpenClsid", Values("OpenClsid").ToImmutableArray())
            .SetItem("BreakoutDocumentProcess", Values("BreakoutDocumentProcess").ToImmutableArray());
    }
    // QueryConf expands an unqualified DOS file path to its NT device spelling
    // (pinned Conf_Api_Query/Conf_Expand). Recognize that representation only for
    // the owned file root and the already recognized literal Edge denial. Never
    // normalize arbitrary opens, process selectors, aliases or path components.
    private static bool ExactPolicyFilePath(string actual, string expected, Func<string, string?> driveDevice)
    {
        static bool LiteralComponents(string path, int start) =>
            path.Length > start && !path.Any(character => char.IsControl(character) || ",%$*?\"|[]~/".Contains(character))
            && !path[start..].Contains(':')
            && !path[start..].Split('\\').Any(segment => segment.Length == 0 || segment is "." or ".." || segment.EndsWith('.') || segment.EndsWith(' '));
        if (expected.Length < 4 || !char.IsAsciiLetter(expected[0]) || expected[1] != ':' || expected[2] != '\\'
            || !LiteralComponents(expected, 3) || !Path.GetFullPath(expected).Equals(expected, StringComparison.OrdinalIgnoreCase)) return false;
        bool dos = actual.Length >= 4 && char.IsAsciiLetter(actual[0]) && actual[1] == ':' && actual[2] == '\\';
        bool nt = actual.StartsWith(@"\Device\", StringComparison.OrdinalIgnoreCase);
        if ((!dos && !nt) || !LiteralComponents(actual, dos ? 3 : 1)) return false;
        if (actual.Equals(expected, StringComparison.OrdinalIgnoreCase)) return true;
        if (!nt) return false;
        var device = driveDevice(expected[..2]);
        if (device == null || !device.StartsWith(@"\Device\", StringComparison.OrdinalIgnoreCase)
            || !LiteralComponents(device, 1) || device[8..].Contains('\\')) return false;
        return actual.Equals(device + expected[2..], StringComparison.OrdinalIgnoreCase);
    }
    private static string? PolicyDriveDevice(string drive)
    {
        var output = new StringBuilder(32768);
        uint count = QueryPolicyDosDevice(drive, output, (uint)output.Capacity);
        if (count == 0 || count >= output.Capacity) return null;
        // QueryDosDevice returns the current mapping first; later MULTI_SZ
        // entries are historical mappings and never acquire policy authority.
        var current = output.ToString().Split('\0')[0];
        return current.Length == 0 ? null : current;
    }
    [DllImport("kernel32.dll", EntryPoint = "QueryDosDeviceW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint QueryPolicyDosDevice(string deviceName, StringBuilder targetPath, uint characters);
    private static string? RequiredEdgeDenial(IReadOnlyList<string> normalPaths)
    {
        if (!normalPaths.Any(value => value.Length != 0)) return null;
        var expected = EdgePreferencePath(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
        if (normalPaths.Any(value => value.Length != 0 && !value.Equals("msedge.exe," + expected, StringComparison.OrdinalIgnoreCase)))
            throw new IOException("Effective NormalFilePath is not the exact supported host Edge preference rule; further isolated execution was refused.");
        return expected;
    }
    // Pure literal construction from the real OS KnownFolder; no environment fallback,
    // target-file read, existence check, alias normalization or imported path authority.
    private static string EdgePreferencePath(string localAppData)
    {
        if (string.IsNullOrEmpty(localAppData) || localAppData.Length < 4 || !char.IsAsciiLetter(localAppData[0])
            || localAppData[1] != ':' || localAppData[2] != '\\' || !Path.IsPathFullyQualified(localAppData)
            || localAppData.Any(character => char.IsControl(character) || ",%$*?\"|[]~/".Contains(character))
            || localAppData[2..].Contains(':')
            || localAppData[3..].Split('\\').Any(segment => segment.Length == 0 || segment is "." or ".." || segment.EndsWith('.') || segment.EndsWith(' '))
            || !Path.GetFullPath(localAppData).Equals(localAppData, StringComparison.OrdinalIgnoreCase))
            throw new IOException("The real LocalApplicationData KnownFolder cannot be represented as a literal analysis denial.");
        return Path.Combine(localAppData, "Microsoft", "Edge", "User Data", "Default", "Secure Preferences");
    }
    private static void VerifyLease(CaptureState state)
    {
        ValidateRoots(state.Spec, state.Native.Roots(state.Spec.BoxName));
        state.EffectivePolicy = VerifyPolicy(state.Native, state.Spec);
        InputRules.SafePath(state.Spec.FileRootPath);
    }
    public Task<SandboxRunOutcome> RunCapturedAsync(SandboxCaptureLease lease, string executable, IReadOnlyList<string> arguments,
        IReadOnlyDictionary<string, string> environment, TimeSpan timeout, CancellationToken token,
        SandboxCaptureRunPurpose purpose = SandboxCaptureRunPurpose.Installer) =>
        RunCapturedCoreAsync(lease, executable, arguments, environment, timeout, token, purpose, null);

    public Task<SandboxRunOutcome> RunApplicationWithEnvironmentAsync(SandboxCaptureLease lease, string executable, IReadOnlyList<string> arguments,
        IReadOnlyDictionary<string, string> applicationEnvironment, IReadOnlyDictionary<string, string> temporaryEnvironment,
        TimeSpan timeout, CancellationToken token)
    {
        ArgumentNullException.ThrowIfNull(arguments); ArgumentNullException.ThrowIfNull(applicationEnvironment); ArgumentNullException.ThrowIfNull(temporaryEnvironment);
        ValidateApplicationEnvironment(applicationEnvironment);
        return RunCapturedCoreAsync(lease, executable, arguments.ToImmutableArray(), temporaryEnvironment.ToImmutableDictionary(), timeout, token,
            SandboxCaptureRunPurpose.Exercise, applicationEnvironment.ToImmutableDictionary(StringComparer.OrdinalIgnoreCase));
    }

    private async Task<SandboxRunOutcome> RunCapturedCoreAsync(SandboxCaptureLease lease, string executable, IReadOnlyList<string> arguments,
        IReadOnlyDictionary<string, string> environment, TimeSpan timeout, CancellationToken token, SandboxCaptureRunPurpose purpose,
        IReadOnlyDictionary<string, string>? applicationEnvironment, string? startWorkingDirectory = null)
    {
        ArgumentNullException.ThrowIfNull(lease); ArgumentNullException.ThrowIfNull(arguments); ArgumentNullException.ThrowIfNull(environment);
        if (!Enum.IsDefined(purpose)) throw new UserInputException("Choose a declared isolated run purpose.");
        if (timeout <= TimeSpan.Zero || timeout > TimeSpan.FromHours(24)) throw new UserInputException("Choose a finite isolated runtime.");
        if (!Path.IsPathFullyQualified(executable) || executable.Any(char.IsControl) || arguments.Any(arg => arg.IndexOf('\0') >= 0)) throw new UserInputException("Choose an absolute isolated executable and valid arguments.");
        // Environment controls can redirect unboxed trusted Start.exe's DLL/config lookup. Only private TEMP/TMP are supported.
        if (environment.Keys.Any(key => key is not "TEMP" and not "TMP")) throw new UserInputException("Only private TEMP/TMP environment overrides are supported by isolated capture.");
        foreach (var path in environment.Values) { InputRules.SafePath(path); if (!Path.IsPathFullyQualified(path)) throw new UserInputException("Private temporary paths must be absolute."); }
        await operations.WaitAsync(token).ConfigureAwait(false);
        CaptureState? state = null; var watch = Stopwatch.StartNew();
        var issues = new List<CoverageIssue>(); var autoLaunched = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var observedProcesses = new HashSet<(uint Pid, ulong Created)>(); bool observationsTruncated = false;
        ImmutableArray<SandboxObservedProcess> ObservedProcesses() => observedProcesses.OrderBy(item => item.Pid).ThenBy(item => item.Created)
            .Select(item => new SandboxObservedProcess(item.Pid, item.Created)).ToImmutableArray();
        bool normalCloseRequested = false, observedMember = false, observedBoxedStart = false, observedTarget = false;
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(timeout);
        Task<ProcessResult>? run = null;
        try
        {
            state = Require(lease);
            foreach (var path in environment.Values)
                if (!InputRules.IsWithin(path, state.Spec.FileRootPath)) throw new UserInputException("Temporary overrides must stay within the owned box root.");
            VerifyLease(state);
            if (state.Native.Members(lease.BoxName, lease.Roots, state.Created).Count != 0) throw new IOException("The owned box is already running an operation.");
            using var boxedLauncher = applicationEnvironment == null ? null : PinExistingBoxedLauncher(state);
            var env = environment.ToDictionary(item => item.Key, item => (string?)item.Value, StringComparer.OrdinalIgnoreCase);
            var privateTemp = Path.Combine(state.Spec.FileRootPath, ".appwrap-launch-temp");
            InputRules.SafePath(privateTemp); Directory.CreateDirectory(privateTemp);
            env.TryAdd("TEMP", privateTemp); env.TryAdd("TMP", privateTemp);
            var innerEnvironment = applicationEnvironment == null ? null : MergeOwnedApplicationEnvironment(applicationEnvironment,
                env.ToDictionary(item => item.Key, item => item.Value!, StringComparer.OrdinalIgnoreCase), state.Spec.FileRootPath);
            var launcherExited = new TaskCompletionSource<int>(TaskCreationOptions.RunContinuationsAsynchronously);
            if (state.Spec.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2 && purpose == SandboxCaptureRunPurpose.Exercise)
                state.ValidationLaunchAttempted = true; // Sticky per-issued lease; canonical helpers use Extraction.
            run = applicationEnvironment == null
                ? ProcessRunner.RunIsolatedRawWithRootExitAsync(StartExe, SerializeOrdinaryStartLaunch(StartExe, lease.BoxName, executable, arguments, startWorkingDirectory), startWorkingDirectory ?? installPath!, deadline.Token, timeout, env,
                    exit => launcherExited.TrySetResult(exit))
                : ProcessRunner.RunIsolatedRawWithRootExitAsync(StartExe, SerializeBoxedApplicationLaunch(StartExe, lease.BoxName, executable, arguments, innerEnvironment!),
                    installPath!, deadline.Token, timeout, env, exit => launcherExited.TrySetResult(exit));
            int quiet = 0; var nextBudget = TimeSpan.Zero; TimeSpan? closeDeadline = null;
            while (!run.IsCompleted || quiet < 3)
            {
                deadline.Token.ThrowIfCancellationRequested();
                var members = state.Native.Members(lease.BoxName, lease.Roots, state.Created);
                foreach (var member in members)
                {
                    if (observedProcesses.Count < 1024 || observedProcesses.Contains(member)) observedProcesses.Add(member);
                    else observationsTruncated = true;
                }
                observedMember |= members.Count > 0;
                if (applicationEnvironment != null)
                    foreach (var member in members)
                    {
                        var image = PortabilizationSandboxNative.ObserveOwnedImage(member.Pid, member.Created);
                        if (image == null) continue;
                        var logicalImage = InputRules.IsWithin(image, state.Spec.FileRootPath)
                            ? LogicalFile(Path.GetRelativePath(state.Spec.FileRootPath, image)) : image;
                        observedBoxedStart |= SameApplicationImage(logicalImage, StartExe);
                        observedTarget |= SameApplicationImage(logicalImage, executable);
                    }
                bool installerOverlap = purpose == SandboxCaptureRunPurpose.Installer && launcherExited.Task.IsCompletedSuccessfully && launcherExited.Task.Result == 0 && members.Count != 0;
                var closeAt = timeout > TimeSpan.FromSeconds(6) ? timeout - TimeSpan.FromSeconds(3) : timeout / 2;
                if (!normalCloseRequested && members.Count != 0 && (installerOverlap || (purpose == SandboxCaptureRunPurpose.Exercise && watch.Elapsed >= closeAt)))
                {
                    normalCloseRequested = true;
                    closeDeadline = watch.Elapsed + TimeSpan.FromSeconds(3);
                    foreach (var path in state.Native.RequestNormalClose(lease.BoxName, lease.Roots, state.Created))
                        if (InputRules.IsWithin(path, state.Spec.FileRootPath)) autoLaunched.Add(path);
                    if (installerOverlap) issues.Add(new("StageOverlap", lease.BoxName, "Launcher exited successfully while owned boxed processes remained; normal close was attempted before the installation checkpoint."));
                }
                if (members.Count != 0 && closeDeadline != null && watch.Elapsed >= closeDeadline.Value)
                    throw new TimeoutException("Owned application did not exit during normal-close grace.");
                if (members.Count != 0 && state.Hive == null && !state.HiveAccessFailed)
                {
                    try { state.Hive = SandboxRegistryCapture.TryOpenOwnedRoot(lease.Roots.KeyRoot); }
                    catch (Exception error) when (error is IOException or UnauthorizedAccessException or System.ComponentModel.Win32Exception)
                    {
                        state.HiveAccessFailed = true;
                        state.Issues.Add(new("Registry lifetime", lease.BoxName, "The owned mounted hive could not be pinned; later capture must establish private-copy coverage."));
                    }
                }
                quiet = members.Count == 0 && run.IsCompleted ? quiet + 1 : 0;
                if (watch.Elapsed >= nextBudget) { EnforceRunningBudget(state, deadline.Token); nextBudget = watch.Elapsed + TimeSpan.FromMilliseconds(500); }
                await Task.Delay(50, deadline.Token).ConfigureAwait(false);
            }
            var result = await run.ConfigureAwait(false);
            if (!observedMember) issues.Add(new("Lifetime", lease.BoxName, "The application exited before a boxed process identity could be observed; lifetime coverage is incomplete."));
            if (applicationEnvironment != null && (!observedBoxedStart || !observedTarget))
                issues.Add(new("Application environment lifetime", lease.BoxName, "The exact boxed Start and target image identities were not both observed; application-only environment delivery is incomplete."));
            return new(result.ExitCode, false, watch.Elapsed, observedMember && (applicationEnvironment == null || observedBoxedStart && observedTarget), issues.ToImmutableArray())
                { CapturedOutput = result.Log, AutoLaunchedApplications = autoLaunched.ToImmutableArray(),
                    OwnedProcesses = ObservedProcesses(), OwnedProcessObservationsTruncated = observationsTruncated };
        }
        catch (Exception error)
        {
            deadline.Cancel();
            bool forced = false;
            try
            {
                if (state != null)
                {
                    forced = state.Native.Members(lease.BoxName, lease.Roots, state.Created).Count != 0;
                    await StopCapture(state).ConfigureAwait(false);
                }
            }
            catch (Exception cleanup) { OperationCleanup.Attach(error, new("Retained", state == null ? [] : [state.Spec.FileRootPath], ["Owned sandbox stop failed: " + cleanup.GetType().Name])); }
            if (run != null) { try { await run.WaitAsync(TimeSpan.FromSeconds(3)).ConfigureAwait(false); } catch (Exception) { } }
            if (token.IsCancellationRequested) throw new OperationCanceledException("Isolated operation cancelled; owned cleanup was attempted.", error, token);
            if (deadline.IsCancellationRequested && error is OperationCanceledException or TimeoutException)
                return new(null, true, watch.Elapsed, false, issues.Append(new CoverageIssue("Lifetime", lease.BoxName,
                    normalCloseRequested ? "Owned application did not complete after normal-close grace; forced cleanup is incomplete exercise evidence."
                        : "The isolated operation exceeded its deadline; capture is incomplete.")).ToImmutableArray())
                    { ForcedTermination = forced, AutoLaunchedApplications = autoLaunched.ToImmutableArray(),
                        OwnedProcesses = ObservedProcesses(), OwnedProcessObservationsTruncated = observationsTruncated };
            throw;
        }
        finally { operations.Release(); }
    }

    internal static bool SameApplicationImage(string? observed, string expected)
    {
        static string? Canonical(string? path)
        {
            if (string.IsNullOrEmpty(path) || !Path.IsPathFullyQualified(path) || path.StartsWith(@"\\", StringComparison.Ordinal)
                || path.Any(c => char.IsControl(c) || c is '"' or '<' or '>' or '|' or '?' or '*')) return null;
            try
            {
                var full = Path.GetFullPath(path);
                return full.StartsWith(@"\\", StringComparison.Ordinal) || full.AsSpan(2).Contains(':') || Path.GetFileName(full).Length == 0 ? null : full;
            }
            catch (Exception error) when (error is ArgumentException or NotSupportedException or PathTooLongException) { return null; }
        }
        var actual = Canonical(observed); var requested = Canonical(expected);
        return actual != null && requested != null && actual.Equals(requested, StringComparison.OrdinalIgnoreCase);
    }

    internal static ImmutableDictionary<string, string> MergeOwnedApplicationEnvironment(IReadOnlyDictionary<string, string> application,
        IReadOnlyDictionary<string, string> temporary, string ownedRoot)
    {
        ValidateApplicationEnvironment(application);
        InputRules.SafePath(ownedRoot);
        if (!Path.IsPathFullyQualified(ownedRoot)) throw new UserInputException("The issued owned box root must be an absolute local path.");
        if (application.Keys.Any(name => name.Equals("TEMP", StringComparison.OrdinalIgnoreCase) || name.Equals("TMP", StringComparison.OrdinalIgnoreCase)))
            throw new UserInputException("Application variables cannot replace the owned TEMP/TMP environment.");
        if (temporary.Count != 2 || !temporary.ContainsKey("TEMP") || !temporary.ContainsKey("TMP"))
            throw new UserInputException("Both exact owned temporary variables are required.");
        var combined = application.ToImmutableDictionary(StringComparer.OrdinalIgnoreCase).ToBuilder();
        foreach (var name in new[] { "TEMP", "TMP" })
        {
            var path = temporary[name]; InputRules.SafePath(path);
            if (!Path.IsPathFullyQualified(path) || !InputRules.IsWithin(path, ownedRoot))
                throw new UserInputException("Inner temporary paths must stay within the issued owned box root.");
            combined.Add(name, path);
        }
        var result = combined.ToImmutable(); ValidateApplicationEnvironment(result); return result;
    }

    private FileStream? PinExistingBoxedLauncher(CaptureState state)
    {
        var root = Path.GetPathRoot(StartExe)!;
        var virtualCopy = Path.Combine(state.Spec.FileRootPath, "drive", root[..1], StartExe[root.Length..]);
        InputRules.SafePath(virtualCopy);
        if (!File.Exists(virtualCopy)) return null;
        var file = new FileStream(virtualCopy, FileMode.Open, FileAccess.Read, FileShare.Read);
        try
        {
            BrandingAssets.VerifyOpenedFile(file, virtualCopy); PortabilizationSandboxNative.VerifySingleLinkFile(file);
            if (file.Length > 64 * 1024 * 1024 || !Convert.ToHexString(SHA256.HashData(file)).Equals(PortabilizationSandboxNative.KnownHashes["Start.exe"], StringComparison.OrdinalIgnoreCase))
                throw new IOException("The owned box contains a changed Sandboxie launcher copy; application-only overrides were refused.");
            return file;
        }
        catch { file.Dispose(); throw; }
    }
    private static void ValidateApplicationEnvironment(IReadOnlyDictionary<string, string> environment)
    {
        if (environment.Count > 64) throw new UserInputException("Application environment exceeds the supported 64-variable limit.");
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var (name, value) in environment)
        {
            if (string.IsNullOrEmpty(name) || name.Length + 1 > 128 || !(char.IsAsciiLetter(name[0]) || name[0] == '_')
                || name.Any(c => !(char.IsAsciiLetterOrDigit(c) || c == '_')) || !names.Add(name))
                throw new UserInputException("Application variable names must be unique ASCII identifiers within the native parser limit.");
            // Eat_String includes the two quotes and following space. Reserve one further UTF-16 unit for the terminator.
            if (string.IsNullOrEmpty(value) || value.Length + 4 > 128 || value.Any(c => char.IsControl(c) || c == '"'))
                throw new UserInputException("Application variable values must be nonempty, contain no quotes/control characters, and fit the 128-character native parser limit.");
        }
    }
    private static string SerializeBoxedApplicationLaunch(string pinnedStart, string boxName, string executable,
        IReadOnlyList<string> arguments, IReadOnlyDictionary<string, string> environment)
    {
        ValidateApplicationEnvironment(environment);
        if (!Path.IsPathFullyQualified(pinnedStart) || !Path.IsPathFullyQualified(executable)
            || pinnedStart.Equals(executable, StringComparison.OrdinalIgnoreCase)
            || pinnedStart.Concat(executable).Any(c => char.IsControl(c) || c == '"')
            || boxName.Length != 32 || !boxName.StartsWith("AW_", StringComparison.Ordinal) || boxName[3..].Any(c => !char.IsAsciiHexDigit(c)))
            throw new UserInputException("Application-only launch requires the exact owned box and absolute launcher/target paths.");
        var child = new StringBuilder(QuoteWindowsArgument(pinnedStart)).Append(" /wait ");
        foreach (var (name, value) in environment.OrderBy(pair => pair.Key, StringComparer.OrdinalIgnoreCase))
            child.Append("/env:").Append(name).Append("=\"").Append(value).Append("\" ");
        child.Append(QuoteWindowsArgument(executable));
        foreach (var argument in arguments) child.Append(' ').Append(QuoteWindowsArgument(argument));
        ValidateStartReconstruction(pinnedStart, Path.GetDirectoryName(pinnedStart)!, boxName, child.ToString());
        return "/box:" + boxName + " /wait " + child;
    }
    private static string SerializeOrdinaryStartLaunch(string pinnedStart, string boxName, string executable, IReadOnlyList<string> arguments, string? currentDirectory = null)
    {
        var child = new StringBuilder(QuoteWindowsArgument(executable));
        if (executable.Equals(Path.Combine(Environment.SystemDirectory, "msiexec.exe"), StringComparison.OrdinalIgnoreCase))
            child.Append(' ').Append(SerializeMsiInstallArguments(arguments));
        else
            foreach (var argument in arguments) child.Append(' ').Append(QuoteWindowsArgument(argument));
        ValidateStartReconstruction(pinnedStart, currentDirectory ?? Path.GetDirectoryName(pinnedStart)!, boxName, child.ToString());
        return "/box:" + boxName + " /wait " + child;
    }
    private static string SerializeMsiInstallArguments(IReadOnlyList<string> arguments)
    {
        if (arguments.Count < 2 || arguments.Any(argument => argument == null || argument.Any(char.IsControl))
            || !arguments[0].Equals("/i", StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("Use a typed MSI installation argument vector.");
        string source = arguments[1];
        if (!Path.IsPathFullyQualified(source) || source.StartsWith(@"\\", StringComparison.Ordinal)
            || source.Contains('"') || !source.EndsWith(".msi", StringComparison.OrdinalIgnoreCase)
            || !char.IsAsciiLetter(source[0]) || source[1] != ':' || source.AsSpan(2).Contains(':')
            || !Path.GetFullPath(source).Equals(source, StringComparison.OrdinalIgnoreCase))
            throw new UserInputException("MSI installation requires a canonical absolute local package path.");
        var result = new StringBuilder(arguments[0]).Append(' ').Append(QuoteWindowsArgument(source));
        foreach (string argument in arguments.Skip(2))
        {
            result.Append(' ');
            if (argument.Length > 1 && argument[0] is '/' or '-'
                && argument.AsSpan(1).IndexOfAnyExcept("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789*+!".AsSpan()) < 0)
            { result.Append(argument); continue; }
            int equals = argument.IndexOf('=');
            if (equals > 0 && (char.IsAsciiLetter(argument[0]) || argument[0] == '_')
                && argument.AsSpan(1, equals - 1).IndexOfAnyExcept("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.".AsSpan()) < 0)
            {
                // MSI grammar quotes the VALUE portion, doubles literal quotes, and keeps
                // backslashes literal. CRT escaping applies only to the other operands.
                // https://learn.microsoft.com/windows/win32/msi/command-line-options
                result.Append(argument.AsSpan(0, equals + 1)).Append('"')
                    .Append(argument[(equals + 1)..].Replace("\"", "\"\"", StringComparison.Ordinal)).Append('"');
            }
            else result.Append(QuoteWindowsArgument(argument));
        }
        return result.ToString();
    }
    private static void ValidateStartReconstruction(string pinnedStart, string workingDirectory, string boxName, string serializedChildTail)
    {
        // v1.19.1 RestartInSandbox allocates 16384 WCHARs, obtains module via MAX_PATH
        // and CWD with a 1020-character buffer, then copies ChildCmdLine. Reserve its full
        // quoted module/CWD/refresh prefix, wait/elevation flags, box selector and final NUL.
        // The box/elevation reserve is conservative even when omitted by this exact route.
        if (pinnedStart.Length + 1 > 260 || workingDirectory.Length + 1 > 1020)
            throw new UserInputException("The installed Sandboxie launcher/current directory exceeds its supported native reconstruction path limit.");
        var prefix = QuoteWindowsArgument(pinnedStart) + " /env:00000000_SANDBOXIE_CURRENT_DIRECTORY=\"" + workingDirectory
            + "\" /env:=Refresh /wait /elevate /box:" + boxName + " ";
        if ((long)prefix.Length + serializedChildTail.Length + 1 > 16384)
            throw new UserInputException("The isolated command exceeds Sandboxie Start's 16384-character reconstructed command limit.");
    }
    private static string QuoteWindowsArgument(string value)
    {
        if (value == null || value.Contains('\0')) throw new UserInputException("Application arguments cannot contain NUL characters.");
        var quoted = new StringBuilder("\""); int slashes = 0;
        foreach (var character in value)
        {
            if (character == '\\') { slashes++; continue; }
            quoted.Append('\\', character == '"' ? slashes * 2 + 1 : slashes).Append(character); slashes = 0;
        }
        return quoted.Append('\\', slashes * 2).Append('"').ToString();
    }
    private async Task StopCapture(CaptureState state)
    {
        // Starting requires the full current confinement policy. Stopping remains authorized
        // for this exact issued box even if that policy changed during its active lifetime.
        if (!ReferenceEquals(Require(state.Lease), state)) throw new IOException("The issued capture state changed.");
        var roots = state.Native.Roots(state.Lease.BoxName); ValidateRoots(state.Spec, roots);
        var members = state.Native.Members(state.Lease.BoxName, state.Lease.Roots, state.Created);
        ValidateStopIdentity(state.Lease, state.Lease, roots, members, state.Created);
        // Termination is scoped to the exact unique configuration; membership and roots were checked immediately above.
        await Command(StartExe, ["/box:" + state.Lease.BoxName, "/terminate"], CancellationToken.None).ConfigureAwait(false);
        if (state.Native.Members(state.Lease.BoxName, state.Lease.Roots, state.Created).Count != 0)
            throw new IOException("Owned sandbox processes remain active.");
    }
    private static void ValidateStopIdentity(SandboxCaptureLease issued, SandboxCaptureLease presented,
        SandboxCaptureRoots queried, IReadOnlyList<(uint Pid, ulong Created)> members, ulong earliestCreation)
    {
        if (!ReferenceEquals(issued, presented) || !PortabilizationSandboxNative.SameRoots(issued.Roots, queried)
            || members.Any(member => member.Pid == 0 || member.Created == 0 || member.Created < earliestCreation)
            || members.Select(member => member.Pid).Distinct().Count() != members.Count)
            throw new IOException("Owned stop identity could not be established; no termination was attempted.");
    }
    private static void EnforceRunningBudget(CaptureState state, CancellationToken token)
    {
        EnforceActiveInventoryBudget(state.Spec.FileRootPath, state.Limits, token);
    }
    internal static void EnforceActiveInventoryBudget(string root, PortabilizationLimits limits, CancellationToken token,
        Action<string, int>? beforeDirectoryPin = null, Action<string, int>? afterDirectoryPin = null)
    {
        token.ThrowIfCancellationRequested(); InputRules.SafePath(root);
        if (limits.MaxFiles < 1 || limits.MaxDepth < 0 || limits.MaxCaptureBytes < 0)
            throw new IOException("Invalid active inventory limits.");
        beforeDirectoryPin?.Invoke(root, 0); token.ThrowIfCancellationRequested();
        // The owner anchor always denies DELETE. Only proper descendants use share-delete,
        // and their metadata comes exclusively from the same verified handle.
        using var ownerRootPin = PortabilizationSandboxNative.PinDirectory(root, false, ".");
        long maximumEntries = limits.MaxFiles * 2L, maximumRaw = maximumEntries * 3 + 2, maximumQueries = maximumEntries * 4 + 3;
        long entries = 0, rawEntries = 0, queries = 0, bytes = 0;
        int files = 0;
        var pending = new Stack<(string Path, int Depth)>(); pending.Push((root, 0));
        while (pending.TryPop(out var current))
        {
            token.ThrowIfCancellationRequested();
            SafeFileHandle? child = null;
            if (current.Depth > 0)
            {
                beforeDirectoryPin?.Invoke(current.Path, current.Depth); token.ThrowIfCancellationRequested();
                try { child = PortabilizationSandboxNative.PinActiveDirectory(current.Path, root, Path.GetRelativePath(root, current.Path)); }
                catch (System.ComponentModel.Win32Exception error) when (!ownerRootPin.IsClosed && !ownerRootPin.IsInvalid
                    && IsActiveInventoryDisappearance(root, current.Path, current.Depth, false, error.NativeErrorCode))
                { continue; } // Discovery remains charged, with only the precise child-open2/3 exception.
            }
            using var childPin = child;
            var handle = childPin ?? ownerRootPin;
            afterDirectoryPin?.Invoke(current.Path, current.Depth); token.ThrowIfCancellationRequested();
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var entry in PortabilizationSandboxNative.ReadDirectoryInventory(handle, current.Path, root, token,
                () => { token.ThrowIfCancellationRequested(); if (++queries > maximumQueries) throw new IOException("Active inventory query budget exceeded."); }))
            {
                token.ThrowIfCancellationRequested();
                if (++rawEntries > maximumRaw || !seen.Add(entry.Name)) throw new IOException("Active inventory metadata repeated or exceeded its work budget.");
                // Literal dots are bounded by the per-directory identity set and raw work cap,
                // but are not actual discovered children charged to MaxFiles*2.
                if (entry.Name is "." or "..") continue;
                if (++entries > maximumEntries) throw new IOException("Sandbox inventory entry budget exceeded.");
                if ((entry.Attributes & FileAttributes.Directory) != 0)
                {
                    if (current.Depth >= limits.MaxDepth) throw new IOException("Sandbox inventory depth budget exceeded.");
                    token.ThrowIfCancellationRequested();
                    pending.Push((Path.Combine(current.Path, entry.Name), current.Depth + 1));
                }
                else
                {
                    if (files >= limits.MaxFiles || bytes > limits.MaxCaptureBytes || entry.Length > limits.MaxCaptureBytes - bytes)
                        throw new IOException("The owned sandbox exceeded its file capture budget.");
                    files++; bytes += entry.Length;
                }
            }
        }
    }
    internal static bool IsActiveInventoryDisappearance(string root, string path, int depth, bool exclusiveDirectories, int nativeError)
    {
        if (exclusiveDirectories || depth <= 0 || nativeError is not (2 or 3) || !Path.IsPathFullyQualified(root) || !Path.IsPathFullyQualified(path)) return false;
        var canonicalRoot = Path.GetFullPath(root).TrimEnd('\\', '/');
        var canonicalPath = Path.GetFullPath(path).TrimEnd('\\', '/');
        return canonicalRoot.Equals(root.TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase)
            && canonicalPath.Equals(path.TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase)
            && InputRules.IsWithin(path, root) && !canonicalPath.Equals(canonicalRoot, StringComparison.OrdinalIgnoreCase);
    }
    internal static IEnumerable<string> EnumerateFiles(string root, PortabilizationLimits limits, CancellationToken token, bool exclusiveDirectories = true,
        Action<string, int>? beforeDirectoryPin = null)
    {
        token.ThrowIfCancellationRequested(); InputRules.SafePath(root);
        beforeDirectoryPin?.Invoke(root, 0);
        token.ThrowIfCancellationRequested();
        // The owner root is never eligible for disappearance handling, and denies delete/rename for the whole pass.
        using var ownerRootPin = PortabilizationSandboxNative.PinDirectory(root, exclusiveDirectories, ".");
        var pending = new Stack<(string Path, int Depth)>(); pending.Push((root, 0)); int entries = 0;
        while (pending.TryPop(out var current))
        {
            token.ThrowIfCancellationRequested(); InputRules.SafePath(current.Path);
            SafeFileHandle? queuedPin = null;
            if (current.Depth > 0)
            {
                beforeDirectoryPin?.Invoke(current.Path, current.Depth);
                token.ThrowIfCancellationRequested();
                try { queuedPin = PortabilizationSandboxNative.PinDirectory(current.Path, exclusiveDirectories, Path.GetRelativePath(root, current.Path)); }
                catch (System.ComponentModel.Win32Exception error) when (!ownerRootPin.IsClosed && !ownerRootPin.IsInvalid
                    && IsActiveInventoryDisappearance(root, current.Path, current.Depth, exclusiveDirectories, error.NativeErrorCode))
                { continue; } // Its discovery entry remains charged; only this queued descendant's native2/3 is skipped.
            }
            using var directoryPin = queuedPin;
            foreach (var item in Directory.EnumerateFileSystemEntries(current.Path))
            {
                token.ThrowIfCancellationRequested();
                if (++entries > limits.MaxFiles * 2L) throw new IOException("Sandbox inventory entry budget exceeded.");
                FileAttributes attributes;
                try { attributes = File.GetAttributes(item); }
                catch (FileNotFoundException) when (!exclusiveDirectories) { continue; }
                catch (DirectoryNotFoundException) when (!exclusiveDirectories) { continue; }
                if ((attributes & FileAttributes.ReparsePoint) != 0) throw new IOException("Sandbox contains a linked file or directory; capture refused.");
                if ((attributes & FileAttributes.Directory) != 0)
                {
                    if (current.Depth + 1 > limits.MaxDepth) throw new IOException("Sandbox inventory depth budget exceeded.");
                    pending.Push((item, current.Depth + 1));
                }
                else yield return item;
            }
        }
    }
    public Task<SandboxCaptureCheckpoint> CaptureAsync(SandboxCaptureLease lease, PortabilizationStage stage, CancellationToken token) =>
        Task.Run(() => CaptureCoreAsync(lease, stage, token), token);
    private enum OwnedHiveArtifact { None, EngineHive, EngineLog, EngineTransaction }
    private static OwnedHiveArtifact ClassifyOwnedHiveArtifact(string relative)
    {
        // Only immediate owned-root file names; never normalize an app path to a leaf.
        if (relative.Contains('\\') || relative.Contains('/')) return OwnedHiveArtifact.None;
        if (relative.Equals("RegHive", StringComparison.OrdinalIgnoreCase)) return OwnedHiveArtifact.EngineHive;
        if (relative.Equals("RegHive.LOG1", StringComparison.OrdinalIgnoreCase) || relative.Equals("RegHive.LOG2", StringComparison.OrdinalIgnoreCase)) return OwnedHiveArtifact.EngineLog;
        const int guidEnd = 45; // RegHive + exact38-character B-form GUID.
        if (relative.Length <= guidEnd || !relative.StartsWith("RegHive{", StringComparison.OrdinalIgnoreCase)
            || relative[44] != '}' || !Guid.TryParseExact(relative.AsSpan(7, 38), "B", out _)) return OwnedHiveArtifact.None;
        var tail = relative.AsSpan(guidEnd);
        if (tail.Equals(".TM.blf", StringComparison.OrdinalIgnoreCase)) return OwnedHiveArtifact.EngineTransaction;
        const string prefix = ".TMContainer", suffix = ".regtrans-ms";
        if (tail.Length != prefix.Length + 20 + suffix.Length || !tail.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)
            || !tail.EndsWith(suffix, StringComparison.OrdinalIgnoreCase)) return OwnedHiveArtifact.None;
        foreach (char character in tail.Slice(prefix.Length, 20)) if (!char.IsAsciiDigit(character)) return OwnedHiveArtifact.None;
        return OwnedHiveArtifact.EngineTransaction;
    }
    private static OwnedHiveArtifact AccountCaptureFile(string relative, FileAttributes attributes, long length,
        PortabilizationLimits limits, ref int count, ref long bytes)
    {
        if ((attributes & (FileAttributes.ReparsePoint | FileAttributes.Directory)) != 0 || length < 0)
            throw new IOException("Sandbox capture requires an unlinked regular file with readable metadata.");
        if (count < 0 || bytes < 0 || count >= limits.MaxFiles || bytes > limits.MaxCaptureBytes || length > limits.MaxCaptureBytes - bytes)
            throw new IOException("Sandbox file capture budget exceeded.");
        count++; bytes += length; // Subtraction checks above prevent arithmetic overflow.
        return ClassifyOwnedHiveArtifact(relative);
    }
    private static void RecordRegistryJournalFailure(SandboxCaptureLease lease, Exception error,
        List<CoverageIssue> issues, RegistryCaptureDiagnostics diagnostics)
    {
        issues.Add(new("Registry", lease.BoxName, "The required bounded V2 registry mask journal is missing, changed, malformed, unsupported or outside its issued scope. Logical capture is incomplete."));
        diagnostics.Add("RegistryJournalIncomplete", "ReadOwnedRegPaths", lease.Roots.KeyRoot, "RegPaths.dat", error);
    }
    // This pure parser boundary is also exercised by inert native-capture fixtures. It
    // receives only bytes already read completely under the owned file identity pin.
    private static SandboxRegistryDeletionJournal DecodeOwnedRegistryJournal(SandboxCaptureLease lease, SandboxieBoxSpec spec,
        string sid, byte[] completeBytes, PortabilizationLimits limits, CancellationToken token,
        List<CoverageIssue> issues, RegistryCaptureDiagnostics diagnostics)
    {
        try { return RegistryDeletionJournal.Parse(completeBytes, spec, sid, limits, token); }
        catch (InvalidDataException error)
        {
            RecordRegistryJournalFailure(lease, error, issues, diagnostics);
            return new("Incomplete", Convert.ToHexString(SHA256.HashData(completeBytes)), completeBytes.Length, [])
                { RawBytes = completeBytes.ToImmutableArray() };
        }
    }
    private async Task<SandboxCaptureCheckpoint> CaptureCoreAsync(SandboxCaptureLease lease, PortabilizationStage stage, CancellationToken token)
    {
        await operations.WaitAsync(token).ConfigureAwait(false);
        FileStream? journalPin = null;
        try
        {
            var state = Require(lease); VerifyLease(state);
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(TimeSpan.FromSeconds(Math.Min(120, state.Limits.TotalTimeoutSeconds)));
            var issues = new List<CoverageIssue>(state.Issues); var files = new List<SandboxCapturedFile>();
            var quiet = state.Native.Members(lease.BoxName, lease.Roots, state.Created).Count == 0;
            if (!quiet) throw new IOException("Capture requires a quiescent owned box.");
            var privateDiagnostics = new RegistryCaptureDiagnostics();
            SandboxRegistryDeletionJournal? journal = null; bool journalValid = true, journalFound = false;
            var isV2 = state.Spec.RegistryDeletionMode == RegistryDeletionMode.PackagedValidationV2;
            byte[]? journalBytes = null;
            void JournalFailure(Exception error)
            {
                journalValid = false;
                RecordRegistryJournalFailure(lease, error, issues, privateDiagnostics);
            }
            long bytes = 0; int fileCount = 0, engineCount = 0;
            foreach (var path in EnumerateFiles(state.Spec.FileRootPath, state.Limits, deadline.Token))
            {
                var relative = Path.GetRelativePath(state.Spec.FileRootPath, path);
                var metadata = new FileInfo(path); metadata.Refresh();
                var artifact = AccountCaptureFile(relative, metadata.Attributes, metadata.Length, state.Limits, ref fileCount, ref bytes);
                if (isV2 && relative.Equals("RegPaths.dat", StringComparison.OrdinalIgnoreCase))
                {
                    journalFound = true; state.RegistryJournalObserved = true;
                    try
                    {
                        if (metadata.Length > RegistryDeletionJournal.MaximumBytes) throw new IOException("The owned V2 registry journal exceeds its byte bound.");
                        journalPin = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                        BrandingAssets.VerifyOpenedFile(journalPin, path); PortabilizationSandboxNative.VerifySingleLinkFile(journalPin);
                        if (journalPin.Length != metadata.Length) throw new IOException("The owned V2 registry journal changed length.");
                        var pendingJournal = new byte[checked((int)journalPin.Length)]; journalPin.ReadExactly(pendingJournal);
                        journalBytes = pendingJournal; // Only a complete read may acquire exact-byte/hash provenance.
                        var sid = state.RegistryValidationSid ?? throw new IOException("The issuing current-user identity is unavailable.");
                        journal = DecodeOwnedRegistryJournal(lease, state.Spec, sid, journalBytes, state.Limits, deadline.Token, issues, privateDiagnostics);
                        if (journal.Status != "Parsed") journalValid = false;
                    }
                    catch (OperationCanceledException) { throw; }
                    catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or UserInputException or OverflowException)
                    {
                        if (journalBytes != null) journal = new("Incomplete", Convert.ToHexString(SHA256.HashData(journalBytes)), journalBytes.Length, []) { RawBytes = journalBytes.ToImmutableArray() };
                        JournalFailure(error);
                    }
                    continue; // Exact mode-bound decoded/private engine file only; all physical budgets were charged above.
                }
                if (artifact != OwnedHiveArtifact.None)
                {
                    if (++engineCount <= 64)
                        issues.Add(new("Engine storage metadata", relative, "ObservedBytes=" + metadata.Length.ToString(System.Globalization.CultureInfo.InvariantCulture)
                            + "; Attributes=" + metadata.Attributes + "; Classification=" + artifact
                            + "; ContentHashUnavailable; EngineArtifactExcludedFromPayload. Independent owned-registry capture remains required."));
                    continue;
                }
                using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                BrandingAssets.VerifyOpenedFile(stream, path);
                PortabilizationSandboxNative.VerifySingleLinkFile(stream);
                if (stream.Length != metadata.Length) throw new IOException("Sandbox file length changed during checkpoint capture.");
                using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                var buffer = new byte[81920]; int count;
                while ((count = stream.Read(buffer)) != 0) { deadline.Token.ThrowIfCancellationRequested(); hash.AppendData(buffer, 0, count); }
                files.Add(new(path, relative, LogicalCapturedFile(relative, state.Spec.FileRootPath), Convert.ToHexString(hash.GetHashAndReset()).ToLowerInvariant(), stream.Length));
            }
            if (engineCount > 64) issues.Add(new("Engine storage metadata", "", "MetadataEntriesTruncated; original engine artifact count="
                + engineCount.ToString(System.Globalization.CultureInfo.InvariantCulture) + "; retained metadata entries=64. All engine files remain counted against resource budgets."));
            if (isV2 && !journalFound)
            {
                try { journal = RegistryDeletionJournal.AbsentBaseline(state.ValidationLaunchAttempted, state.RegistryJournalObserved); }
                catch (IOException error) { JournalFailure(error); }
            }
            deadline.Token.ThrowIfCancellationRequested();
            var registry = SandboxRegistryCapture.Capture(state.Hive, lease.Roots.KeyRoot, state.Spec.FileRootPath, state.Limits, deadline.Token, issues, privateDiagnostics,
                legacyDeletionMarkers: !isV2, journalKeys: journal?.ObservedKeyRecords ?? 0, journalValues: journal?.ObservedValueRecords ?? 0,
                journalBytes: journal?.Bytes ?? 0).ToList();
            if (journalPin != null && journalBytes != null)
            {
                try
                {
                    deadline.Token.ThrowIfCancellationRequested(); journalPin.Position = 0;
                    if (journalPin.Length != journalBytes.Length || !SHA256.HashData(journalPin).AsSpan().SequenceEqual(SHA256.HashData(journalBytes)))
                        throw new IOException("The V2 registry journal changed during checkpoint capture.");
                    BrandingAssets.VerifyOpenedFile(journalPin, Path.Combine(state.Spec.FileRootPath, "RegPaths.dat"));
                    PortabilizationSandboxNative.VerifySingleLinkFile(journalPin);
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException) { JournalFailure(error); journal = journal == null ? null : journal with { Status = "Incomplete" }; }
            }
            if (state.Previous != null)
            {
                var present = files.Select(item => item.BoxRelativePath).ToHashSet(StringComparer.OrdinalIgnoreCase);
                files.AddRange(state.Previous.Files.Where(item => item.DeletionState == "Present" && !present.Contains(item.BoxRelativePath)).Select(item => item with { DeletionState = "AbsentSincePreviousCheckpoint" }));
                var presentValues = registry.Select(item => item.LogicalKeyPath + "\0" + item.Name + "\0" + item.View).ToHashSet(StringComparer.OrdinalIgnoreCase);
                registry.AddRange(state.Previous.Registry.Where(item => item.DeletionState == "Present"
                    && !presentValues.Contains(item.LogicalKeyPath + "\0" + item.Name + "\0" + item.View)).Select(item => item with { Data = null, DeletionState = "AbsentSincePreviousCheckpoint" }));
            }
            issues.Add(new("Trace", lease.BoxName, "Retained checkpoints do not observe transient writes; the shared Sandboxie monitor is not acquired."));
            issues.Add(new("Deletion", lease.BoxName, "Retained absence is recorded; native deletion markers and V2 snapshots are not a complete deletion journal."));
            issues.Add(new("Host read-through", lease.BoxName, "Sandboxie normal reads can see existing host data; captured content is not automatically safe default data."));
            issues.Add(new("Storage budget", lease.BoxName, "Retained files are sampled against finite byte/count limits during active execution and bounded again at capture. This is not a filesystem quota; burst or transient writes can exceed a sample before owned termination."));
            if (isV2) issues.Add(new("V2 host-fallback masks", lease.BoxName, "Physical copy data is preserved separately from bounded host-fallback suppression masks. This is not a complete effective registry namespace or synthesis journal; every mask requires exact same-lifetime logical proof."));
            if (files.Any(item => item.LogicalPath == null)) issues.Add(new("File mapping", lease.BoxName, "Some retained paths have no supported logical host mapping."));
            if (state.Native.Members(lease.BoxName, lease.Roots, state.Created).Count != 0) throw new IOException("Sandbox became active during checkpoint capture.");
            deadline.Token.ThrowIfCancellationRequested();
            var checkpoint = new SandboxCaptureCheckpoint(lease.LeaseId, lease.BoxName, lease.Roots, stage, DateTimeOffset.UtcNow,
                files.ToImmutableArray(), registry.ToImmutableArray(), issues.ToImmutableArray(), true)
                { PrivateDiagnostics = privateDiagnostics.Snapshot(), RegistryDeletionJournal = journal, CheckpointId = Guid.NewGuid(),
                    RegistryEngineBootstrapBaseline = state.RegistryEngineBootstrapBaseline };
            if (isV2 && journalValid && journal?.Status == "Parsed")
            {
                try
                {
                    var baseline = RegistryDeletionJournal.BindBootstrapBaseline(state.RegistryEngineBootstrapBaseline, checkpoint,
                        lease, state.RegistryEngineIdentity, state.ValidationLaunchAttempted);
                    state.RegistryEngineBootstrapBaseline = baseline; // Commit only after the whole quiescent checkpoint succeeded.
                    checkpoint = checkpoint with { RegistryEngineBootstrapBaseline = baseline };
                }
                catch (InvalidDataException error)
                {
                    JournalFailure(error);
                    journal = journal with { Status = "Incomplete" };
                    checkpoint = checkpoint with { RegistryDeletionJournal = journal, CoverageIssues = issues.ToImmutableArray(),
                        PrivateDiagnostics = privateDiagnostics.Snapshot() };
                }
            }
            if (journalValid) state.Previous = checkpoint;
            return checkpoint;
        }
        finally { journalPin?.Dispose(); operations.Release(); }
    }
    private static string? LogicalFile(string relative)
    {
        var parts = relative.Replace('/', '\\').Split('\\');
        if (parts.Length >= 3 && parts[0].Equals("drive", StringComparison.OrdinalIgnoreCase) && parts[1].Length == 1 && char.IsAsciiLetter(parts[1][0]))
            return char.ToUpperInvariant(parts[1][0]) + ":\\" + string.Join('\\', parts.Skip(2));
        if (parts.Length >= 3 && parts[0].Equals("user", StringComparison.OrdinalIgnoreCase))
        {
            var folder = parts[1].ToLowerInvariant() switch
            {
                "current" => Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                "all" => Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
                "public" => Directory.GetParent(Environment.GetFolderPath(Environment.SpecialFolder.CommonDocuments))?.FullName,
                _ => null
            };
            if (folder != null) return Path.Combine(folder, Path.Combine(parts.Skip(2).ToArray()));
        }
        return null;
    }
    private static string? LogicalCapturedFile(string relative, string? issuedFileRoot)
    {
        var existing = LogicalFile(relative);
        if (existing != null) return existing;
        var parts = relative.Replace('/', '\\').Split('\\');
        if (issuedFileRoot != null && parts.Length >= 2 && parts[0].Equals("Temp", StringComparison.OrdinalIgnoreCase))
        {
            if (Path.IsPathRooted(relative) || parts.Any(part => part is "" or "." or ".." || part.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)) return null;
            InputRules.SafePath(issuedFileRoot);
            if (!Path.IsPathFullyQualified(issuedFileRoot)) throw new UserInputException("Owned temporary mapping requires the issued absolute local file root.");
            var temporary = Path.GetFullPath(Path.Combine(issuedFileRoot, "Temp"));
            var mapped = Path.GetFullPath(Path.Combine(temporary, Path.Combine(parts.Skip(1).ToArray())));
            InputRules.SafePath(mapped);
            return InputRules.IsWithin(mapped, temporary) ? mapped : null;
        }
        return null;
    }
    public async Task<CleanupOutcome> CloseCaptureAsync(SandboxCaptureLease lease, CancellationToken token)
    {
        await operations.WaitAsync(token).ConfigureAwait(false);
        try
        {
            var state = Require(lease);
            CleanupOutcome cleanup;
            IReadOnlyList<string> resourceFailures = [];
            try
            {
                await StopCapture(state).ConfigureAwait(false);
                cleanup = await RemoveConfiguration(state.Spec, token).ConfigureAwait(false);
            }
            catch (Exception error)
            { cleanup = new("Retained", [state.Spec.FileRootPath], ["Owned sandbox retained for recovery: " + lease.BoxName + " (" + error.GetType().Name + ")."]); }
            finally
            {
                // Retain configuration/files on uncertainty, never the private reader handles.
                resourceFailures = EndCaptureResources(() => { state.Hive?.Dispose(); state.Hive = null; },
                    state.Native.Dispose, () => { lock (captures) captures.Remove(lease.LeaseId); });
            }
            return resourceFailures.Count == 0 ? cleanup : new("Retained", [state.Spec.FileRootPath], cleanup.Warnings.Concat(resourceFailures).ToImmutableArray());
        }
        finally { operations.Release(); }
    }
    private static IReadOnlyList<string> EndCaptureResources(Action releaseHive, Action releaseNative, Action endLease)
    {
        var errors = new List<string>();
        foreach (var release in new[] { releaseHive, releaseNative, endLease })
            try { release(); }
            catch (Exception error) { errors.Add("Owned capture reader cleanup failed: " + error.GetType().Name + ". Configuration and files require recovery."); }
        return errors;
    }
}
