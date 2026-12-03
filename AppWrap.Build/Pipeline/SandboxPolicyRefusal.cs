using System.Collections.Immutable;

namespace AppWrap.Build.Pipeline;

// Private diagnostic data only; never grants execution/configuration authority.
internal sealed record PolicyReadbackText(string Text, int OriginalUnits, bool Truncated);
internal sealed record PolicyReadbackValues(ImmutableArray<PolicyReadbackText> Values, int OriginalCount, bool EntriesTruncated);
internal sealed record PolicyRefusalSnapshot(int SchemaVersion, Guid VerificationId, DateTimeOffset Utc,
    string Key, string Guard, bool ExpectedEmpty, PolicyReadbackValues Actual, PolicyReadbackValues Expected,
    PolicyReadbackValues? ObservedConfigLevel, bool Truncated)
{
    public string ConfigLevelSamplingPoint { get; init; } = "NotSampled";
    public string ConfigLevelSampleStatus { get; init; } = "Unknown";
    internal static PolicyRefusalSnapshot Capture(Guid verificationId, string key, string guard, IReadOnlyList<string> actual,
        IReadOnlyList<string> expected, bool expectedEmpty, IReadOnlyList<string>? observedConfigLevel, string samplingPoint = "NotSampled")
    {
        // At most60000 total UTF16 content units. Even worst-case JSON escaping
        // plus the fixed bounded record metadata remains below512KiB.
        int budget = 60000;
        PolicyReadbackValues Bound(IReadOnlyList<string> source, int count, int units)
        {
            var values = ImmutableArray.CreateBuilder<PolicyReadbackText>();
            for (int index = 0; index < Math.Min(source.Count, count); index++)
            {
                var value = source[index]; int length = Math.Min(value.Length, Math.Min(units, budget));
                if (length > 0 && length < value.Length && char.IsHighSurrogate(value[length - 1]) && char.IsLowSurrogate(value[length])) length--;
                values.Add(new(value[..length], value.Length, length != value.Length)); budget -= length;
            }
            return new(values.ToImmutable(), source.Count, source.Count > values.Count);
        }
        var capturedActual = Bound(actual, 64, 1024);
        var capturedExpected = Bound(expected, 8, 1024);
        var config = observedConfigLevel == null ? null : Bound(observedConfigLevel, 8, 256);
        static bool Limited(PolicyReadbackValues value) => value.EntriesTruncated || value.Values.Any(text => text.Truncated);
        return new(1, verificationId, DateTimeOffset.UtcNow, key, guard, expectedEmpty, capturedActual, capturedExpected, config,
            Limited(capturedActual) || Limited(capturedExpected) || config != null && Limited(config))
            { ConfigLevelSamplingPoint = samplingPoint, ConfigLevelSampleStatus = config == null ? "Unknown" : "Observed" };
    }
}
internal sealed class PolicyRefusalException(string message, PolicyRefusalSnapshot snapshot) : IOException(message)
{
    internal PolicyRefusalSnapshot Snapshot { get; } = snapshot;
}
