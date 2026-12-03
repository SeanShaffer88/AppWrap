using System.Collections.Immutable;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Core;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Pipeline;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;

namespace AppWrap.Build.Audit;

internal static partial class ValidationRegistryMetadata
{
    internal sealed record Probe(string Executable, string ExecutableSha256, string SourceSha256,
        string CompilerSha256, string PluginSha256, string Directory, string Nonce, string ScopeSha256,
        ImmutableArray<Requirement> Requirements);

    internal static async Task<Probe> CompileAsync(ImmutableArray<Requirement> requirements,
        ImmutableArray<CapturedInputIdentity> identities, SandboxCaptureLease lease, string work, string evidence, CancellationToken token)
    {
        ValidateRequirements(requirements);
        if (requirements.Length == 0 || identities.IsDefaultOrEmpty) throw new InvalidDataException("Metadata probe compilation requires a nonempty captured compiler scope.");
        var compiler = identities.SingleOrDefault(item => item.Purpose == "Tool" && item.Path.EndsWith("\\App\\NSIS\\makensis.exe", StringComparison.OrdinalIgnoreCase))
            ?? throw new InvalidDataException("The canonical compiler identity was not captured.");
        var backend = Path.GetDirectoryName(Path.GetDirectoryName(Path.GetDirectoryName(compiler.Path)!)!)!;
        var pluginPath = Path.Combine(backend, "App", "NSIS", "Plugins", "System.dll");
        var plugin = identities.SingleOrDefault(item => item.Purpose == "Tool" && Same(item.Path, pluginPath))
            ?? throw new InvalidDataException("The canonical System plugin identity was not captured.");
        var tree = identities.SingleOrDefault(item => item.Purpose == "ToolTree" && Same(item.Path, backend))
            ?? throw new InvalidDataException("The complete consumed compiler tree was not captured.");
        if (!compiler.Sha256.Equals(EngineLock.Pinned.NsisSha256, StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("The metadata compiler is not the pinned NSIS.");
        var stage = Path.GetFullPath(Path.Combine(work, "registry-metadata")); InputRules.SafePath(stage);
        if (File.Exists(stage) || Directory.Exists(stage)) throw new IOException("The private metadata compiler stage is occupied.");
        PortabilizationFiles.CreateNewDirectory(stage);
        var privateBackend = Path.Combine(stage, "pal");
        using (var compilerLock = OpenIdentity(compiler))
        using (var pluginLock = OpenIdentity(plugin))
        {
            var current = SourceSnapshot.Compute(backend, token);
            if (current.Truncated || current.Sha256 != tree.Sha256 || current.TotalBytes != tree.Bytes) throw new IOException("The captured metadata compiler tree changed.");
            BuildService.Snapshot(backend, privateBackend, token);
            var copied = SourceSnapshot.Compute(privateBackend, token);
            if (copied.Truncated || copied.Sha256 != tree.Sha256 || copied.TotalBytes != tree.Bytes) throw new IOException("The private metadata compiler copy changed.");
        }
        var nonce = Guid.NewGuid().ToString("N"); var scope = ScopeHash(requirements);
        var directory = Path.Combine(stage, nonce); Directory.CreateDirectory(directory); InputRules.SafePath(directory);
        var executable = Path.Combine(stage, "metadata.exe");
        var source = GenerateSource(requirements, lease.BoxName, nonce, scope, executable, directory);
        var script = Path.Combine(stage, "metadata.nsi");
        var encoding = new UTF8Encoding(true, true);
        var sourceBytes = encoding.GetPreamble().Concat(encoding.GetBytes(source)).ToArray();
        WriteNewBytes(script, sourceBytes);
        var sourceHash = PortabilizationFiles.Hash(script, 4 * 1024 * 1024, token);
        WriteNewBytes(Path.Combine(evidence, "registry-metadata-source.private.nsi"), sourceBytes);
        var privateCompiler = Path.Combine(privateBackend, "App", "NSIS", "makensis.exe");
        var privatePlugin = Path.Combine(privateBackend, "App", "NSIS", "Plugins", "System.dll");
        var compilerCopy = compiler with { Path = privateCompiler }; var pluginCopy = plugin with { Path = privatePlugin };
        using var heldCompiler = OpenIdentity(compilerCopy); using var heldPlugin = OpenIdentity(pluginCopy);
        var result = await ProcessRunner.RunAsync(privateCompiler, ["/NOCONFIG", "/V4", script], stage, token,
            TimeSpan.FromSeconds(60), BuildProcessEnvironment.ForNsis(Path.GetDirectoryName(privateCompiler)!, stage)).ConfigureAwait(false);
        // Preserve the exact original helper source and compiler report even if compilation fails.
        var failure = result.ExitCode == 0 ? null : new BuildFailureException("The closed registry metadata probe could not be compiled.", result.Log);
        try
        {
            var compileReceipt = JsonSerializer.SerializeToUtf8Bytes(new
            {
                sourceHash, compiler, plugin, tree, nonce, scope, lease.LeaseId, lease.BoxName, lease.Roots,
                result.ExitCode, result.Log, requirements, privateCompiler, privatePlugin
            });
            WriteNewBytes(Path.Combine(stage, "compile.private.json"), compileReceipt);
            WriteNewBytes(Path.Combine(evidence, "registry-metadata-compile.private.json"), compileReceipt);
        }
        catch when (failure != null) { throw failure; }
        if (failure != null) throw failure;
        var exeHash = PortabilizationFiles.Hash(executable, 16 * 1024 * 1024, token);
        return new(executable, exeHash, sourceHash, compiler.Sha256, plugin.Sha256, directory, nonce, scope, requirements);
    }

    // Original NSIS source. System ABI declarations only: Microsoft RegOpenKeyExW,
    // RegQueryValueExW(type only), RegQueryInfoKeyW; injected SbieApi_QueryProcessEx2 v1.19.1.
    // https://learn.microsoft.com/windows/win32/api/winreg/nf-winreg-regopenkeyexw
    // https://learn.microsoft.com/windows/win32/api/winreg/nf-winreg-regqueryvalueexw
    // https://learn.microsoft.com/windows/win32/api/winreg/nf-winreg-regqueryinfokeyw
    // https://nsis.sourceforge.io/Docs/System/System.html (fixed pointer call; default x86 stdcall)
    internal static string GenerateSource(ImmutableArray<Requirement> requirements, string box, string nonce,
        string scope, string executable, string directory)
    {
        ValidateRequirements(requirements); Identity(nonce, 32); Identity(scope, 64);
        if (scope != ScopeHash(requirements) || box.Length != 32 || !box.StartsWith("AW_", StringComparison.Ordinal) || !box[3..].All(char.IsAsciiHexDigit))
            throw new InvalidDataException("The metadata source lacks an exact issued scope/box identity.");
        executable = Path.GetFullPath(executable); directory = Path.GetFullPath(directory);
        foreach (var path in new[] { executable, directory }) { InputRules.SafePath(path); Literal(path); }
        var text = new StringBuilder(); void L(string line) => text.Append(line).Append("\r\n");
        L("Name \"AppWrap closed registry metadata\""); L("OutFile \"" + Literal(executable) + "\"");
        L("RequestExecutionLevel user"); L("SilentInstall silent"); L("AutoCloseWindow true");
        foreach (var variable in new[] { "cm_pid", "cm_created", "cm_path", "cm_handle", "cm_row", "cm_size", "cm_failure", "cm_numeric" }) L("Var " + variable);
        // Bundled NSIS2.46.5 Unicode Docs/System/System.html249-305 defines i for 32-bit pointers/handles.
        // IntFmt plus exact equality refuses System's textual errors and noncanonical/overflow values.
        void RequireInteger(string register, string failure, bool nonzero = false, bool nonnegative = false)
        {
            L("IntFmt $cm_numeric \"%d\" " + register);
            L("StrCmpS $cm_numeric " + register + " 0 " + failure);
            if (nonzero) L("StrCmp " + register + " 0 " + failure);
            if (nonnegative) L("IntCmp " + register + " 0 0 " + failure + " 0");
        }
        L("Section"); L("StrCpy $cm_failure 71"); L("StrCpy $R0 error");
        // Pinned NSIS is x86. v1.19.1 Sandbox32.props selects stdcall; the qualified x86
        // SbieDll exports only _SbieApi_QueryProcessEx2@28 (seven 4-byte arguments).
        // No registry access or output file exists before exact injected-box and own-creation proof.
        L("System::Call 'kernel32::GetModuleHandleW(w \"SbieDll.dll\")i.R0'"); RequireInteger("$R0", "cm_fail_no_file", nonzero: true);
        L("StrCpy $cm_failure 72"); L("StrCpy $R1 error"); L("System::Call 'kernel32::GetProcAddress(i R0,m \"_SbieApi_QueryProcessEx2@28\")i.R1'"); RequireInteger("$R1", "cm_fail_no_file", nonzero: true);
        L("StrCpy $0 0"); L("System::Call 'kernel32::GetCurrentProcessId()i.r0'"); RequireInteger("$0", "cm_fail_no_file", nonzero: true, nonnegative: true); L("StrCpy $cm_pid $0");
        L("StrCpy $cm_failure 73"); L("StrCpy $R6 error"); L("StrCpy $R2 0"); L("StrCpy $R3 0"); L("StrCpy $R4 0"); L("StrCpy $R5 0"); L("System::Call 'kernel32::GetProcessTimes(i -1,*l .R2,*l .R3,*l .R4,*l .R5)i.R6'"); RequireInteger("$R6", "cm_fail_no_file", nonzero: true);
        L("StrCpy $cm_failure 74"); L("StrCpy $2 \"\""); L("StrCpy $3 \"\""); L("StrCpy $4 \"\""); L("StrCpy $5 0"); L("StrCpy $6 0"); L("StrCpy $7 error"); L("System::Call '::$R1(i r0,i 1024,w .r2,w .r3,w .r4,*i .r5,*l .r6)i.r7'");
        L("StrCmp $7 0 0 cm_fail_no_file"); L("StrCpy $cm_failure 75"); L("StrCmpS $2 \"" + box + "\" 0 cm_fail_no_file");
        L("StrCpy $cm_failure 76"); L("StrCmp $6 0 cm_fail_no_file"); L("StrCpy $cm_failure 77"); L("StrCmpS $6 $R2 0 cm_fail_no_file"); L("StrCpy $cm_created $6");
        // Diagnostic helper only: allow observation by the existing50ms member loop.
        // Scheduling is not guaranteed; the coordinator still requires the actual PID/creation join.
        L("Sleep 500");
        L("StrCpy $cm_failure 78"); L("GetTempFileName $cm_path \"" + Literal(directory) + "\""); L("IfErrors cm_fail_no_file");
        L("StrCpy $cm_failure 79"); L("FileOpen $cm_handle $cm_path w"); L("IfErrors cm_fail_no_file");
        L("StrCpy $cm_failure 80"); L("FileWriteByte $cm_handle 255"); L("FileWriteByte $cm_handle 254");
        L("FileWriteUTF16LE $cm_handle \"AWCM1|" + nonce + "|" + scope + "|$cm_pid|$cm_created$\\r$\\n\""); L("IfErrors cm_fail");
        for (int index = 0; index < requirements.Length; index++)
            foreach (var (view, mask) in new[] { ("Registry32", 0x209), ("Registry64", 0x109) })
            {
                var label = "cm_" + index + "_" + mask;
                L("StrCpy $0 0x80000001"); L("StrCpy $9 E");
                foreach (var register in new[] { "$R0", "$3", "$4", "$5", "$6", "$7", "$8" }) L("StrCpy " + register + " 0");
                int part = 0;
                foreach (var component in requirements[index].Key.Split('\\').Skip(1))
                {
                    var step = label + "_" + part++;
                    L("StrCpy $1 0"); L("StrCpy $2 error");
                    L("System::Call 'advapi32::RegOpenKeyExW(i r0,w \"" + Literal(component) + "\",i 8,i " + mask + ",*i .r1)i.r2'");
                    L("StrCmp $0 0x80000001 " + step + "_parent_closed");
                    L("StrCpy $8 error"); L("System::Call 'advapi32::RegCloseKey(i r0)i.r8'");
                    L(step + "_parent_closed:"); L("StrCpy $0 0"); L("StrCpy $R0 $2");
                    // A failed RegOpenKeyEx output never becomes handle ownership.
                    L("StrCmp $2 0 " + step + "_own_child");
                    L("StrCmp $8 0 0 " + label + "_error");
                    L("StrCmp $2 2 " + label + "_absent"); L("StrCmp $2 3 " + label + "_absent"); L("Goto " + label + "_error");
                    L(step + "_own_child:"); RequireInteger("$1", label + "_error", nonzero: true); L("StrCpy $0 $1"); L("StrCmp $8 0 0 " + label + "_error");
                    L("StrCpy $4 0"); L("StrCpy $3 error");
                    // lpData and lpcbData are BOTH NULL: no value bytes are requested.
                    L("System::Call 'advapi32::RegQueryValueExW(i r0,w \"SymbolicLinkValue\",i 0,*i .r4,i 0,i 0)i.r3'");
                    L("StrCmp $3 2 " + step + "_no_type"); L("StrCmp $3 0 0 " + label + "_error");
                    L("StrCmp $4 6 " + label + "_error");
                    L("Goto " + step + "_regular"); L(step + "_no_type:"); L("StrCpy $4 0");
                    L(step + "_regular:");
                    L("StrCpy $5 0"); L("StrCpy $6 0"); L("StrCpy $7 error"); L("System::Call 'advapi32::RegQueryInfoKeyW(i r0,i 0,i 0,i 0,*i .r5,i 0,i 0,*i .r6,i 0,i 0,i 0,i 0)i.r7'");
                    L("StrCmp $7 0 0 " + label + "_error");
                    RequireInteger("$5", label + "_error", nonnegative: true);
                    RequireInteger("$6", label + "_error", nonnegative: true);
                }
                L("StrCmp $5 0 0 " + label + "_nonempty"); L("StrCmp $6 0 " + label + "_done");
                L(label + "_nonempty:"); L("StrCpy $9 N"); L("Goto " + label + "_done");
                L(label + "_absent:"); L("StrCpy $9 A");
                foreach (var register in new[] { "$3", "$4", "$5", "$6", "$7" }) L("StrCpy " + register + " 0");
                L("Goto " + label + "_done"); L(label + "_error:"); L("StrCpy $9 X");
                L(label + "_done:"); L("StrCmp $0 0 " + label + "_closed"); L("StrCmp $0 0x80000001 " + label + "_closed");
                L("StrCpy $2 error"); L("System::Call 'advapi32::RegCloseKey(i r0)i.r2'"); L("StrCmp $2 0 " + label + "_closed");
                L("StrCpy $8 $2"); L("StrCpy $9 X"); L(label + "_closed:");
                L("StrCpy $cm_row \"" + index + "|" + view + "|$9|$R0|$3|$4|$7|$8|$5|$6$\\r$\\n\"");
                L("StrCpy $cm_failure 81"); L("StrLen $R4 $cm_row"); L("IntOp $R4 $R4 * 2"); L("FileSeek $cm_handle 0 CUR $cm_size");
                L("IntOp $R4 $R4 + $cm_size"); L("IntCmp $R4 65536 " + label + "_write " + label + "_write cm_fail");
                L(label + "_write:"); L("StrCpy $cm_failure 82"); L("FileWriteUTF16LE $cm_handle $cm_row"); L("IfErrors cm_fail");
            }
        L("StrCpy $cm_failure 83"); L("FileClose $cm_handle"); L("IfErrors cm_fail_no_file"); L("SetErrorLevel 0"); L("Quit");
        L("cm_fail:"); L("FileClose $cm_handle"); L("cm_fail_no_file:"); L("SetErrorLevel $cm_failure"); L("Quit"); L("SectionEnd");
        if (Encoding.UTF8.GetByteCount(text.ToString()) > 4 * 1024 * 1024) throw new InvalidDataException("The closed metadata source exceeds its size budget.");
        return text.ToString();
    }

    // Only fixed generated exit codes are interpreted; an external/raw code never implies a phase.
    internal static string? DescribeFailure(SandboxRunOutcome outcome)
    {
        if (outcome.ForcedTermination || !outcome.LifetimeComplete || outcome.TimedOut || outcome.ExitCode is null or 0 or 1641 or 3010) return null;
        return outcome.ExitCode.Value switch
        {
            71 => "injected module lookup", 72 => "injected API export lookup", 73 => "own process creation query",
            74 => "issued box process query", 75 => "issued box identity comparison", 76 => "nonzero boxed creation identity",
            77 => "own and boxed creation identity comparison", 78 => "owned receipt temporary-file creation",
            79 => "owned receipt open", 80 => "owned receipt header write", 81 => "owned receipt size budget",
            82 => "owned receipt row write", 83 => "owned receipt close", _ => "unknown metadata helper exit"
        };
    }

    private static FileStream OpenIdentity(CapturedInputIdentity identity)
    {
        var stream = PortabilizationFiles.Open(identity.Path);
        try { if (stream.Length != identity.Bytes || !Convert.ToHexString(SHA256.HashData(stream)).Equals(identity.Sha256, StringComparison.OrdinalIgnoreCase)) throw new IOException("A captured metadata compiler input changed."); stream.Position = 0; return stream; }
        catch { stream.Dispose(); throw; }
    }
    private static bool Same(string left, string right) => Path.GetFullPath(left).TrimEnd('\\', '/').Equals(Path.GetFullPath(right).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase);
    private static string Literal(string text)
    {
        if (text.Any(char.IsControl) || text.IndexOfAny(['$', '\'', '"', '`', '|']) >= 0) throw new InvalidDataException("The closed metadata literal is not representable by the pinned compiler.");
        return text;
    }
    private static void WriteNewBytes(string path, byte[] bytes)
    { InputRules.SafePath(path); using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read); stream.Write(bytes); stream.Flush(true); }
}
