using System.Buffers.Binary;
using System.Collections.Immutable;
using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Text.Json;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

internal static partial class PortabilizationOwnedChecks
{
    private sealed record Pause(uint Pid, string Phase);
    private static SandboxCapturedFile? Captured(SandboxCaptureCheckpoint checkpoint, string logical) =>
        checkpoint.Files.SingleOrDefault(file => file.DeletionState == "Present" && file.LogicalPath != null
            && Path.GetFullPath(file.LogicalPath).Equals(Path.GetFullPath(logical), StringComparison.OrdinalIgnoreCase));
    private static byte[] ReadCaptured(SandboxCapturedFile file, int maximum)
    {
        var bytes = ReadBounded(file.PhysicalPath, maximum);
        if (bytes.LongLength != file.Bytes || Hash(bytes) != file.Sha256.ToUpperInvariant()) throw new IOException("Captured private frame changed.");
        return bytes;
    }
    private static Dictionary<string, string> ParseFrame(byte[] bytes)
    {
        if (bytes.Length < 2 || bytes.Length > 32768 || bytes[0] != 255 || bytes[1] != 254 || bytes.Length % 2 != 0)
            throw new IOException("Expected bounded Unicode journal framing.");
        var text = new UnicodeEncoding(false, true, true).GetString(bytes.AsSpan(2));
        var fields = new Dictionary<string, string>(StringComparer.Ordinal); bool section = false;
        foreach (var raw in text.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n'))
        {
            var line = raw.Trim(); if (line.Length == 0) continue;
            if (line == "[AppWrapValue]" && !section) { section = true; continue; }
            int separator = line.IndexOf('=');
            if (!section || separator <= 0 || line.StartsWith('[') || !fields.TryAdd(line[..separator], line[(separator + 1)..]))
                throw new IOException("Ambiguous private journal section or field.");
        }
        return fields;
    }
    private static byte[] EncodeFrame(Dictionary<string, string> fields)
    {
        var body = "[AppWrapValue]\r\n" + string.Join("\r\n", fields.Select(pair => pair.Key + "=" + pair.Value)) + "\r\n";
        return Encoding.Unicode.GetPreamble().Concat(Encoding.Unicode.GetBytes(body)).ToArray();
    }
    private static SandboxCapturedRegistryValue[] KeyValues(SandboxCaptureCheckpoint checkpoint, string key) => checkpoint.Registry
        .Where(value => value.DeletionState == "Present" && (value.LogicalKeyPath.Equals(key, StringComparison.OrdinalIgnoreCase)
            || value.LogicalKeyPath.StartsWith(key + "\\", StringComparison.OrdinalIgnoreCase))).OrderBy(value => value.LogicalKeyPath, StringComparer.Ordinal).ThenBy(value => value.Name, StringComparer.Ordinal).ThenBy(value => value.View, StringComparer.Ordinal).ToArray();
    private static void AssertTarget(SandboxCaptureCheckpoint checkpoint, string key, bool present, string kind, string original, string owner)
    {
        var values = KeyValues(checkpoint, key);
        var neighbor = values.SingleOrDefault(value => value.LogicalKeyPath.Equals(key, StringComparison.OrdinalIgnoreCase) && value.Name == "Neighbor");
        if (neighbor?.Kind != "String" || neighbor.View != "Shared" || !Equals(neighbor.Data, "neighbor-" + owner)) throw new IOException("Neighbor value was changed or its view is uncertain.");
        var target = values.SingleOrDefault(value => value.LogicalKeyPath.Equals(key, StringComparison.OrdinalIgnoreCase) && value.Name == "SharedSetting");
        if (values.Length != (present ? 2 : 1) || present != (target != null)) throw new IOException("Exact value presence or surrounding key contents changed.");
        if (present && (target!.Kind != (kind == "REG_SZ" ? "String" : "DWord") || target.View != "Shared" || (kind == "REG_SZ"
            ? !Equals(target.Data, original) : Convert.ToUInt32(target.Data, CultureInfo.InvariantCulture) != uint.Parse(original, CultureInfo.InvariantCulture))))
            throw new IOException("Exact host value type or bytes were not restored.");
    }
    private static void AssertPortableFrame(SandboxCapturedFile file, OwnedCase scenario, string generation)
    {
        bool dword = scenario.Variant.StartsWith("Dword", StringComparison.Ordinal);
        var value = PortabilizationValueRecipe.ParseCurrent(ParseFrame(ReadCaptured(file, 32768)), scenario.RuleId, dword ? "REG_DWORD" : "REG_SZ");
        bool matches = value.Present && (dword ? BinaryPrimitives.ReadUInt32LittleEndian(value.Data.AsSpan()) == (generation == "first" ? 23u : 42u)
            : new UnicodeEncoding(false, false, true).GetString(value.Data.AsSpan()).TrimEnd('\0') == (generation == "first" ? "portable-one" : "portable-two"));
        if (!matches) throw new IOException("Portable value did not contain the actual original fixture's updated typed data.");
    }
    private static void RetainKnownFrames(SandboxCaptureCheckpoint checkpoint, string package, OwnedCase scenario, string evidence)
    {
        foreach (var name in new[] { "journal.ini", "current.ini", "pending.ini" })
        {
            var file = Captured(checkpoint, Path.Combine(package, Path.GetDirectoryName(scenario.JournalRelativePath)!, name));
            if (file != null) WriteNew(Path.Combine(evidence, "retained-" + name + ".private.json"), JsonSerializer.Serialize(new { file.Sha256, file.Bytes, contentBase64 = Convert.ToBase64String(ReadCaptured(file, 32768)) }, OwnedJson));
        }
    }
    private static void ReplacePrivateImage(string destination, string source, string sha) => ReplacePrivateImage(destination, ReadBounded(source, 16 * 1024 * 1024), sha);
    private static void ReplacePrivateImage(string destination, byte[] bytes, string sha)
    {
        if (Hash(bytes) != sha.ToUpperInvariant()) throw new IOException("Replacement private image differs from its reviewed input.");
        InputRules.SafePath(destination); using (var prior = OpenRegular(destination)) { }
        var pending = destination + ".owned-pending-" + Guid.NewGuid().ToString("N");
        using (var stream = new FileStream(pending, FileMode.CreateNew, FileAccess.Write, FileShare.None)) { stream.Write(bytes); stream.Flush(true); }
        File.Move(pending, destination, overwrite: true);
    }
    private static async Task<Pause> WaitForPause(string ownedBoxRoot, OwnedCase scenario, Task<SandboxRunOutcome> running, CancellationToken token)
    {
        var watch = Stopwatch.StartNew(); string expected = DurablePhases.Contains(scenario.Fault) ? scenario.Fault : "Prepared";
        while (watch.Elapsed < TimeSpan.FromSeconds(40))
        {
            token.ThrowIfCancellationRequested();
            if (running.IsCompleted) { await running.ConfigureAwait(false); throw new IOException("Owned PAL ended before its durable pause marker."); }
            foreach (var path in EnumeratePauseCandidates(ownedBoxRoot, scenario.LauncherFile, token).Where(path => Path.GetFileName(path) == "OwnedPause-" + scenario.Owner + ".ini"))
            {
                string text; try { text = ReadText(path, 2048); } catch (IOException) { continue; }
                var lines = text.Replace("\r\n", "\n", StringComparison.Ordinal).Split('\n', StringSplitOptions.RemoveEmptyEntries);
                if (lines.Length != 5 || lines[0] != "[OwnedPause]" || lines[1] != "Owner=" + scenario.Owner || lines[2] != "Rule=" + scenario.RuleId || lines[3] != "Phase=" + expected
                    || !lines[4].StartsWith("PID=", StringComparison.Ordinal) || !uint.TryParse(lines[4][4..], NumberStyles.None, CultureInfo.InvariantCulture, out var pid) || pid == 0)
                    throw new IOException("Private phase pause identity is malformed.");
                return new(pid, expected);
            }
            // Bounded active-test synchronization only, never production idle polling.
            await Task.Delay(25, token).ConfigureAwait(false);
        }
        throw new TimeoutException("The declared durable phase was not observed before the owned test deadline.");
    }
    private static async Task RunRefusal(OwnedCase scenario, OwnedConfiguration cfg, SandboxieProvider provider, SandboxCaptureLease lease,
        string key, Dictionary<string, string> frame, SandboxCapturedFile journal, byte[] originalJournal, SandboxCaptureCheckpoint paused,
        string image, IReadOnlyDictionary<string, string> environment, Func<string[], Task> reg,
        Func<string, Task<SandboxCaptureCheckpoint>> snapshot, List<object> events, OwnedCaseOutcomeRecorder recorder, CancellationToken token)
    {
        if (scenario.Fault == "Conflict") await reg(["ADD", key, "/v", "SharedSetting", "/t", "REG_SZ", "/d", "owned-conflict-" + cfg.Owner, "/f", "/reg:64"]).ConfigureAwait(false);
        switch (scenario.Fault)
        {
            case "WrongMachine": frame["Machine"] = "owned-wrong-machine-" + cfg.Owner; break;
            case "WrongUser": frame["User"] = "S-1-5-21-0-0-0-999999"; break;
            case "WrongPackage": frame["Package"] += "-foreign"; break;
            case "LiveOwner": case "PidReuse":
                using (var process = Process.GetCurrentProcess())
                { frame["PID"] = Environment.ProcessId.ToString(CultureInfo.InvariantCulture); frame["Creation"] = (unchecked((ulong)process.StartTime.ToUniversalTime().ToFileTimeUtc()) + (scenario.Fault == "PidReuse" ? 1UL : 0UL)).ToString(CultureInfo.InvariantCulture); }
                break;
        }
        frame["Digest"] = scenario.Fault == "Corrupt" ? new string('0', 64) : FrameDigest(frame, false);
        var replacement = EncodeFrame(frame);
        if (!ReadCaptured(journal, 32768).AsSpan().SequenceEqual(originalJournal)) throw new IOException("Journal changed before the private refusal mutation.");
        InputRules.SafePath(journal.PhysicalPath);
        var boxRoot = Path.Combine(Within(cfg.PreparedRoot, scenario.Id), "box");
        if (!InputRules.IsWithin(journal.PhysicalPath, boxRoot)) throw new IOException("Private journal is outside the exact owned box.");
        using (var stream = new FileStream(journal.PhysicalPath, FileMode.Open, FileAccess.Write, FileShare.None)) { stream.Write(replacement); stream.SetLength(replacement.Length); stream.Flush(true); }
        var before = await snapshot("refusal-input").ConfigureAwait(false);
        var beforeKey = JsonSerializer.Serialize(KeyValues(before, key), OwnedJson);
        var result = await provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(15), token, SandboxCaptureRunPurpose.Exercise).ConfigureAwait(false);
        recorder.RecordBeforeExistingGuard("recovery-refusal", image, [], SandboxCaptureRunPurpose.Exercise, result, observed =>
        { if (observed.ExitCode == 0 || observed.TimedOut || observed.ForcedTermination || !observed.LifetimeComplete) throw new IOException("Expected conservative recovery refusal was not a normal nonzero exit."); });
        if (result.ExitCode == 0 || result.TimedOut || result.ForcedTermination || !result.LifetimeComplete) throw new IOException("Expected conservative recovery refusal was not a normal nonzero exit.");
        var after = await snapshot("refusal-retained").ConfigureAwait(false);
        var retained = Captured(after, journal.LogicalPath!) ?? throw new IOException("Refused recovery discarded the journal.");
        if (!ReadCaptured(retained, 32768).AsSpan().SequenceEqual(replacement) || JsonSerializer.Serialize(KeyValues(after, key), OwnedJson) != beforeKey)
            throw new IOException("Refused recovery mutated the journal, target or neighboring state.");
        var currentBefore = Captured(paused, Path.Combine(Path.GetDirectoryName(image)!, scenario.CurrentRelativePath));
        var currentAfter = Captured(after, Path.Combine(Path.GetDirectoryName(image)!, scenario.CurrentRelativePath));
        if (currentBefore == null || currentAfter == null || currentBefore.Sha256 != currentAfter.Sha256) throw new IOException("Refusal changed or discarded the portable backup.");
        RetainKnownFrames(after, Path.GetDirectoryName(image)!, scenario, Path.Combine(Within(cfg.PreparedRoot, scenario.Id), "evidence"));
        events.Add(new { refusal = scenario.Fault, result.ExitCode, journalRetained = true, portableBackupRetained = true, targetAndNeighborUnchanged = true });
    }
}
