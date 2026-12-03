using System.Text;
using System.Text.Json;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    internal enum PrivateRunAction { ArchiveInspection, ArchiveExtraction, UnknownExtraction, InstallerHelp, Installation, FirstExercise, SecondExercise, ValidationTool, ValidationCopy, ValidationLaunch, NativeExercise, NativeBaselineInitialization }

    // Explicit per-conversion state only. Identifiers never come from payload/source/argv text.
    internal sealed class PrivateRunContext(string evidence)
    {
        private int ordinal;
        private int evidenceFailure;
        internal bool EvidenceFailed => Volatile.Read(ref evidenceFailure) != 0;
        internal void RecordEvidenceFailure(Exception original, string id)
        {
            Interlocked.Exchange(ref evidenceFailure, 1); // Receipt state, never exception.Data as execution authority.
            MarkEvidenceFailure(original, id);
        }
        internal PrivateRunAttempt Next(PortabilizationStage phase, PrivateRunAction action)
        {
            if (!Enum.IsDefined(phase) || !Enum.IsDefined(action)) throw new ArgumentOutOfRangeException(nameof(action));
            var number = Interlocked.Increment(ref ordinal);
            if (number <= 0) throw new IOException("Private run ordinal exhausted.");
            return new(this, $"run-{number:D6}-{action}", phase, action);
        }
        internal void Write(string id, object receipt)
        {
            InputRules.SafePath(evidence);
            if (!Directory.Exists(evidence)) throw new IOException("The owned private evidence directory is unavailable.");
            var bytes = JsonSerializer.SerializeToUtf8Bytes(receipt);
            if (bytes.Length > 512 * 1024) throw new IOException("Private run receipt exceeded its bounded byte budget.");
            // Existing create-new/flush ownership helper; no cancellation skips returned evidence.
            WriteText(Path.Combine(evidence, id + ".outcome.private.json"), Encoding.UTF8.GetString(bytes));
        }
    }

    internal sealed class PrivateRunAttempt(PrivateRunContext context, string id, PortabilizationStage phase, PrivateRunAction action)
    {
        private int invoked;
        internal string Id => id;
        internal async Task<SandboxRunOutcome> RunAsync(Func<CancellationToken, Task<SandboxRunOutcome>> invocation, CancellationToken token)
        {
            if (Interlocked.Exchange(ref invoked, 1) != 0) throw new InvalidOperationException("A private run receipt is single use.");
            SandboxRunOutcome outcome;
            try { outcome = await invocation(token).ConfigureAwait(false); }
            catch (Exception original)
            {
                try
                {
                    context.Write(id, new { schemaVersion = 1, RunId = id, Phase = phase.ToString(), Action = action.ToString(),
                        Completion = original is OperationCanceledException ? "Cancelled" : "Faulted", Utc = DateTimeOffset.UtcNow,
                        Outcome = (object?)null, ExceptionType = Limit(original.GetType().FullName, 128),
                        Category = original is OperationCanceledException ? "Cancellation" : "ProviderFault" });
                }
                catch { context.RecordEvidenceFailure(original, id); }
                throw; // Same exception, cancellation token and cleanup attachments.
            }
            try { context.Write(id, Returned(outcome)); }
            catch
            {
                // A known run failure stays primary; storage failure is secondary evidence.
                try
                {
                    // The existing fixed robocopy validation contract accepts0–7; do not call copied1 a failed run.
                    if (action != PrivateRunAction.ValidationCopy || outcome.ExitCode is not (>= 0 and <= 7)
                        || outcome.TimedOut || !outcome.LifetimeComplete || outcome.ForcedTermination)
                        RequireRun(outcome, action.ToString(), id);
                }
                catch (Exception original) { context.RecordEvidenceFailure(original, id); throw; }
                var incomplete = new RequiredRunEvidenceException("The required private run receipt could not be saved; execution stopped before the next action. Receipt " + id + ".");
                context.RecordEvidenceFailure(incomplete, id); throw incomplete;
            }
            return outcome; // Never clone/coerce observed outcome fields.
        }
        internal void Require(SandboxRunOutcome outcome, string controlledAction) => RequireRun(outcome, controlledAction, id);
        internal void RequireCompleteNativeInitializationEvidence(SandboxRunOutcome outcome)
        {
            if (phase != PortabilizationStage.Preparing || action != PrivateRunAction.NativeBaselineInitialization)
                throw new InvalidOperationException("Native baseline completeness requires its canonical preparing receipt.");
            var data = JsonSerializer.SerializeToElement(Returned(outcome)).GetProperty("Outcome");
            if (data.GetProperty("ContentBudgetExhausted").GetBoolean() || data.GetProperty("CapturedOutputTruncated").GetBoolean()
                || data.GetProperty("CoverageEntriesTruncated").GetBoolean() || data.GetProperty("AutoLaunchedEntriesTruncated").GetBoolean()
                || data.GetProperty("CoverageIssues").EnumerateArray().Any(issue => issue.GetProperty("FieldsTruncated").GetBoolean())
                || data.GetProperty("AutoLaunchedApplications").EnumerateArray().Any(application => application.GetProperty("Truncated").GetBoolean())
                || (outcome.CoverageIssues?.Any(issue => issue.Area is "Registry" or "Registry mapping" or "Registry consistency" or "Files") ?? false))
                throw new IncompleteCapture("Native baseline initialization did not retain complete bounded run evidence and mandatory coverage. Receipt " + id + ".");
        }
        internal void RequireCompleteExtractionEvidence(SandboxRunOutcome outcome)
        {
            if (phase != PortabilizationStage.Extracting || action != PrivateRunAction.ArchiveExtraction)
                throw new InvalidOperationException("Extraction completeness requires the canonical extraction receipt.");
            // MSI-only caller, after Require: use the same formatter as the saved receipt,
            // rather than inventing outcome flags or reopening private evidence on disk.
            var data = JsonSerializer.SerializeToElement(Returned(outcome)).GetProperty("Outcome");
            if (data.GetProperty("ContentBudgetExhausted").GetBoolean() || data.GetProperty("CapturedOutputTruncated").GetBoolean()
                || data.GetProperty("CoverageEntriesTruncated").GetBoolean() || data.GetProperty("AutoLaunchedEntriesTruncated").GetBoolean()
                || data.GetProperty("CoverageIssues").EnumerateArray().Any(issue => issue.GetProperty("FieldsTruncated").GetBoolean())
                || data.GetProperty("AutoLaunchedApplications").EnumerateArray().Any(application => application.GetProperty("Truncated").GetBoolean())
                || (outcome.CoverageIssues?.Any(issue => issue.Area is "Registry" or "Registry mapping" or "Registry consistency" or "Files") ?? false))
                throw new IncompleteCapture("MSI extraction did not retain complete bounded run evidence or mandatory file/registry coverage. Receipt " + id + ".");
        }

        private object Returned(SandboxRunOutcome outcome)
        {
            // At most60000 content units: JSON escaping needs at most6bytes/unit.
            // Fixed schema overhead remains below512KiB even for all control characters.
            var budget = 60000;
            ReceiptText Text(string? value, int limit)
            {
                var original = value?.Length;
                var text = Limit(value, Math.Min(limit, budget)); budget -= text?.Length ?? 0;
                return new(text, original, original.HasValue && text!.Length < original.Value);
            }
            var output = Text(outcome.CapturedOutput, 16384);
            var issues = new List<object>();
            var originalIssues = outcome.CoverageIssues?.Count;
            for (var i = 0; i < Math.Min(originalIssues ?? 0, 128) && budget > 0; i++)
            {
                var issue = outcome.CoverageIssues![i];
                var area = Text(issue.Area, 128); var target = Text(issue.Path, 1024); var reason = Text(issue.Reason, 1024);
                issues.Add(new { Area = area.Text, Target = target.Text, Reason = reason.Text,
                    AreaOriginalUnits = area.OriginalUnits, TargetOriginalUnits = target.OriginalUnits, ReasonOriginalUnits = reason.OriginalUnits,
                    FieldsTruncated = area.Truncated || target.Truncated || reason.Truncated });
            }
            var applications = new List<object>();
            var originalApplications = outcome.AutoLaunchedApplications?.Count;
            for (var i = 0; i < Math.Min(originalApplications ?? 0, 128) && budget > 0; i++)
                applications.Add(Text(outcome.AutoLaunchedApplications![i], 1024));
            return new { schemaVersion = 1, RunId = id, Phase = phase.ToString(), Action = action.ToString(), Completion = "Returned", Utc = DateTimeOffset.UtcNow,
                Outcome = new { outcome.ExitCode, outcome.TimedOut, DurationTicks = outcome.Duration.Ticks, outcome.LifetimeComplete, outcome.ForcedTermination,
                    CapturedOutput = output.Text, CapturedOutputOriginalUnits = output.OriginalUnits, CapturedOutputTruncated = output.Truncated,
                    CoverageIssues = issues, CoverageOriginalCount = originalIssues,
                    CoverageEntriesTruncated = originalIssues > issues.Count, AutoLaunchedApplications = applications,
                    AutoLaunchedOriginalCount = originalApplications, AutoLaunchedEntriesTruncated = originalApplications > applications.Count,
                    ContentBudgetExhausted = budget == 0 } };
        }
    }
    private sealed record ReceiptText(string? Text, int? OriginalUnits, bool Truncated);
    private const string RunEvidenceFailureKey = "AppWrap.RequiredPrivateRunReceipt";
    private static void MarkEvidenceFailure(Exception original, string id) { try { original.Data[RunEvidenceFailureKey] = id; } catch { /* Evidence annotation cannot replace the primary failure. */ } }
    private sealed class RequiredRunEvidenceException(string message) : IncompleteCapture(message);
    private static string? Limit(string? value, int maximum)
    {
        if (value == null || value.Length <= maximum) return value;
        var length = maximum;
        if (length > 0 && char.IsHighSurrogate(value[length - 1]) && char.IsLowSurrogate(value[length])) length--;
        return value[..length];
    }
}
