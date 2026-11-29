using System.Buffers.Binary;
using System.Reflection.PortableExecutable;
using AppWrap.Core;

namespace AppWrap.Build.Audit;

/// <summary>Inert bounded PE resource reads only. Never maps an application as executable code.</summary>
internal static class PortabilizationIcon
{
    internal static byte[]? ReadApplicationIcon(string executable)
    {
        using var input = PortabilizationFiles.Open(executable);
        using var pe = new PEReader(input, PEStreamOptions.LeaveOpen);
        var table = pe.PEHeaders.PEHeader?.ResourceTableDirectory;
        if (table == null || table.Value.RelativeVirtualAddress == 0 || table.Value.Size == 0) return null;
        if (table.Value.Size is < 16 or > 32 * 1024 * 1024) throw new InvalidDataException("Unsupported icon resource directory size.");
        var data = pe.GetSectionData(table.Value.RelativeVirtualAddress).GetContent(0, table.Value.Size).ToArray();
        ushort U16(int offset) { Bound(offset, 2); return BinaryPrimitives.ReadUInt16LittleEndian(data.AsSpan(offset, 2)); }
        uint U32(int offset) { Bound(offset, 4); return BinaryPrimitives.ReadUInt32LittleEndian(data.AsSpan(offset, 4)); }
        void Bound(int offset, int size) { if (offset < 0 || size < 0 || offset > data.Length - size) throw new InvalidDataException("Icon resource offset escapes its bounded table."); }
        (uint Name, uint Target)[] Directory(uint value)
        {
            var offset = checked((int)(value & 0x7fffffff)); Bound(offset, 16);
            var count = checked(U16(offset + 12) + U16(offset + 14));
            if (count > 256) throw new InvalidDataException("Excessive icon resource entries.");
            Bound(offset + 16, checked(count * 8));
            return Enumerable.Range(0, count).Select(index => (U32(offset + 16 + index * 8), U32(offset + 20 + index * 8))).ToArray();
        }
        byte[] Resource(uint target, int depth = 0)
        {
            if (depth > 3) throw new InvalidDataException("Icon resource directory depth exceeds its limit.");
            if ((target & 0x80000000) != 0)
            {
                var children = Directory(target);
                if (children.Length == 0) throw new InvalidDataException("Empty icon resource directory.");
                return Resource(children[0].Target, depth + 1);
            }
            var entry = checked((int)target); Bound(entry, 16);
            var rva = checked((int)U32(entry)); var size = checked((int)U32(entry + 4));
            if (rva <= 0 || size is < 1 or > 1024 * 1024) throw new InvalidDataException("Unsupported icon resource data extent.");
            return pe.GetSectionData(rva).GetContent(0, size).ToArray();
        }
        var types = Directory(0);
        var groupType = types.FirstOrDefault(entry => entry.Name == 14);
        var iconType = types.FirstOrDefault(entry => entry.Name == 3);
        if (groupType.Target == 0 || iconType.Target == 0) return null;
        if ((groupType.Target & 0x80000000) == 0 || (iconType.Target & 0x80000000) == 0) throw new InvalidDataException("Malformed icon resource type.");
        var groups = Directory(groupType.Target); var icons = Directory(iconType.Target);
        if (groups.Length == 0) return null;
        var group = Resource(groups[0].Target);
        if (group.Length < 6 || BinaryPrimitives.ReadUInt16LittleEndian(group) != 0 || BinaryPrimitives.ReadUInt16LittleEndian(group.AsSpan(2)) != 1)
            throw new InvalidDataException("Invalid group icon header.");
        var count = BinaryPrimitives.ReadUInt16LittleEndian(group.AsSpan(4));
        if (count is < 1 or > 64 || group.Length != 6 + count * 14) throw new InvalidDataException("Unsupported group icon frame count.");
        var frames = new List<byte[]>(); long total = 6 + count * 16;
        for (var index = 0; index < count; index++)
        {
            var entry = 6 + index * 14;
            var id = BinaryPrimitives.ReadUInt16LittleEndian(group.AsSpan(entry + 12));
            var matches = icons.Where(icon => icon.Name == id).ToArray();
            if (matches.Length != 1) throw new InvalidDataException("Unresolved or duplicate icon image identity.");
            var frame = Resource(matches[0].Target);
            if (BinaryPrimitives.ReadUInt32LittleEndian(group.AsSpan(entry + 8)) != frame.Length || (total += frame.Length) > 32 * 1024 * 1024)
                throw new InvalidDataException("Inconsistent or excessive icon image size.");
            frames.Add(frame);
        }
        using var output = new MemoryStream(); using var writer = new BinaryWriter(output);
        writer.Write((ushort)0); writer.Write((ushort)1); writer.Write(count);
        var position = 6 + count * 16;
        for (var index = 0; index < count; index++)
        {
            writer.Write(group, 6 + index * 14, 8); writer.Write(frames[index].Length); writer.Write(position); position += frames[index].Length;
        }
        foreach (var frame in frames) writer.Write(frame);
        return output.ToArray();
    }

    internal static async Task<string?> CaptureAsync(string payload, string selected, string projectSource, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        var executable = Path.Combine(payload, selected);
        byte[]? icon = ReadApplicationIcon(executable);
        if (icon == null) return null;
        var directory = Path.Combine(projectSource, "App", "AppInfo"); Directory.CreateDirectory(directory);
        var target = Path.Combine(directory, "appicon-source.ico"); InputRules.SafePath(target);
        await using (var output = new FileStream(target, FileMode.CreateNew, FileAccess.Write, FileShare.None, 81920, true))
        { await output.WriteAsync(icon, token).ConfigureAwait(false); output.Flush(true); }
        // The existing bounded decoder rejects unusable frame dimensions/formats before project selection.
        await AppWrap.Imaging.ImageAssets.RunOnStaAsync(() => AppWrap.Imaging.ImageAssets.Load(target), token).ConfigureAwait(false);
        return target;
    }
}
