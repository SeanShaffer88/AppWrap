using System.Diagnostics;
using System.Text.Json;
using AppWrap.Core;

namespace AppWrap.Build;

internal sealed record CompilerInputIdentity(string Path, string Purpose, string Sha256, long Bytes);
internal sealed record CompilerInvocationRecord(string Tool, string Sha256, string? FileVersionMetadata, IReadOnlyList<string> Arguments, IReadOnlyList<CompilerInputIdentity> Inputs, string Status);
internal static class CompilerInvocationEvidence
{
    private sealed record Context(List<CompilerInvocationRecord> Records, IReadOnlyList<KeyValuePair<string, string>> Replacements, List<CompilerInputIdentity> PendingInputs);
    private static readonly AsyncLocal<Context?> Current = new();
    internal static IReadOnlyList<CompilerInvocationRecord> Records => Current.Value?.Records.ToArray() ?? [];
    internal static IDisposable Begin(params (string Path, string Label)[] paths)
    {
        var previous = Current.Value;
        Current.Value = new([], paths.Where(p => !string.IsNullOrWhiteSpace(p.Path)).OrderByDescending(p => p.Path.Length).Select(p => KeyValuePair.Create(Path.GetFullPath(p.Path), p.Label)).ToArray(), []);
        return new Restore(() => Current.Value = previous);
    }
    internal static void DeclareFiles(IEnumerable<(string Path, string Purpose)> files)
    {
        if (Current.Value is not { } context) return;
        long totalBytes = context.PendingInputs.Sum(i => i.Bytes);
        foreach (var file in files.DistinctBy(f => Path.GetFullPath(f.Path), StringComparer.OrdinalIgnoreCase))
        {
            if (context.PendingInputs.Count >= 256) throw new UserInputException("Compiler input evidence exceeds 256 declared files.");
            InputRules.SafePath(file.Path);
            using var source = new FileStream(file.Path, FileMode.Open, FileAccess.Read, FileShare.Read);
            var bytes = source.Length;
            if (bytes > 64 * 1024 * 1024 || (totalBytes += bytes) > 256 * 1024 * 1024) throw new UserInputException("Compiler declared source/resource evidence exceeds its 64-MiB file/256-MiB input limit.");
            var path = Path.GetFullPath(file.Path);
            foreach (var replacement in context.Replacements) path = path.Replace(replacement.Key, replacement.Value, StringComparison.OrdinalIgnoreCase);
            var sha256 = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(source));
            if (source.Position != bytes) throw new UserInputException("A declared compiler input changed while evidence was captured.");
            context.PendingInputs.Add(new(path, file.Purpose, sha256, bytes));
        }
    }
    internal static void Record(string executable, IReadOnlyList<string> arguments)
    {
        if (Current.Value is not { } context) return;
        if (context.Records.Count >= 64) throw new UserInputException("The build exceeds its bounded compiler invocation evidence limit.");
        string Redact(string value)
        {
            foreach (var replacement in context.Replacements) value = value.Replace(replacement.Key, replacement.Value, StringComparison.OrdinalIgnoreCase);
            return value;
        }
        var record = new CompilerInvocationRecord(Path.GetFileName(executable), OutputIdentity.HashFile(executable), FileVersionInfo.GetVersionInfo(executable).FileVersion,
            arguments.Select(Redact).ToArray(), context.PendingInputs.ToArray(), "Attempted: recorded immediately before native child creation; receipt publication requires successful build completion");
        if (JsonSerializer.SerializeToUtf8Bytes(record).Length > 256 * 1024) throw new UserInputException("Compiler invocation evidence exceeds 256 KiB.");
        context.Records.Add(record); context.PendingInputs.Clear();
    }
    private sealed class Restore(Action restore) : IDisposable { public void Dispose() => restore(); }
}
