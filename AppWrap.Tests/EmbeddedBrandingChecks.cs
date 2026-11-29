using System.Buffers.Binary;
using System.Reflection.PortableExecutable;
using System.Security.Cryptography;

/// <summary>Deferred artifact checks: reads PE/NSIS-extracted bytes, never loads or executes the image.</summary>
internal static class EmbeddedBrandingChecks
{
    private sealed record IconFrame(byte Width, byte Height, ushort Planes, ushort Bits, string Sha256);
    private sealed record Resource(ushort Type, ushort Id, ushort Language, byte[] Bytes);
    public static void CheckExecutableIcons(string executable, string expectedIco, Action<string, bool> check)
    {
        var expected = ReadIco(expectedIco);
        var resources = ReadResources(executable);
        var found = resources.Where(r => r.Type == 14).Any(group =>
        {
            if (group.Bytes.Length < 6 || U16(group.Bytes, 0) != 0 || U16(group.Bytes, 2) != 1) return false;
            var count = U16(group.Bytes, 4); if (count != expected.Count || group.Bytes.Length < 6 + count * 14) return false;
            var frames = new List<IconFrame>();
            for (var index = 0; index < count; index++)
            {
                var offset = 6 + index * 14; var id = U16(group.Bytes, offset + 12); var size = U32(group.Bytes, offset + 8);
                var icon = resources.FirstOrDefault(r => r.Type == 3 && r.Id == id && r.Language == group.Language)
                    ?? resources.FirstOrDefault(r => r.Type == 3 && r.Id == id);
                if (icon == null || icon.Bytes.Length != size) return false;
                frames.Add(new(group.Bytes[offset], group.Bytes[offset + 1], U16(group.Bytes, offset + 4), U16(group.Bytes, offset + 6), Hash(icon.Bytes)));
            }
            return frames.OrderBy(f => f.ToString(), StringComparer.Ordinal).SequenceEqual(expected.OrderBy(f => f.ToString(), StringComparer.Ordinal));
        });
        check("Actual PE icon group preserves every selected ICO frame byte identity: " + Path.GetFileName(executable), found);
    }
    public static void CheckExtractedSidebar(string extractedInstallerRoot, string expectedBitmap, Action<string, bool> check)
    {
        var expected = File.ReadAllBytes(expectedBitmap);
        // MUI embeds the wizard bitmap in the NSIS payload (not necessarily RT_BITMAP).
        // Caller supplies an independently statically extracted final installer tree.
        var candidates = Directory.EnumerateFiles(extractedInstallerRoot, "modern-wizard.bmp", SearchOption.AllDirectories).ToArray();
        check("Final installer payload contains the exact normalized wizard bitmap bytes", candidates.Any(p => File.ReadAllBytes(p).SequenceEqual(expected)));
    }
    private static List<IconFrame> ReadIco(string path)
    {
        if (new FileInfo(path).Length > 32 * 1024 * 1024) throw new InvalidDataException("ICO fixture exceeds bounded inspection size.");
        var bytes = File.ReadAllBytes(path); if (bytes.Length < 6 || U16(bytes, 0) != 0 || U16(bytes, 2) != 1) throw new InvalidDataException("Invalid expected ICO.");
        var count = U16(bytes, 4); if (count is 0 or > 64 || bytes.Length < 6 + count * 16) throw new InvalidDataException("Invalid ICO frame count.");
        var frames = new List<IconFrame>();
        for (var index = 0; index < count; index++)
        {
            var at = 6 + index * 16; var size = checked((int)U32(bytes, at + 8)); var offset = checked((int)U32(bytes, at + 12));
            if (offset < 0 || size < 0 || offset > bytes.Length - size) throw new InvalidDataException("Invalid ICO frame extent.");
            frames.Add(new(bytes[at], bytes[at + 1], U16(bytes, at + 4), U16(bytes, at + 6), Hash(bytes.AsSpan(offset, size))));
        }
        return frames;
    }
    private static IReadOnlyList<Resource> ReadResources(string path)
    {
        using var stream = File.OpenRead(path); using var pe = new PEReader(stream);
        var directory = pe.PEHeaders.PEHeader?.ResourceTableDirectory ?? throw new InvalidDataException("PE header absent.");
        if (directory.Size <= 0 || directory.Size > 32 * 1024 * 1024) throw new InvalidDataException("PE resource directory exceeds inspection bounds.");
        var tree = pe.GetSectionData(directory.RelativeVirtualAddress).GetContent(0, directory.Size).ToArray();
        var result = new List<Resource>(); int nodes = 0; long retainedBytes = 0;
        void Walk(int at, int depth, ushort type, ushort id)
        {
            if (depth > 2 || at < 0 || at > tree.Length - 16 || ++nodes > 4096) throw new InvalidDataException("Invalid bounded PE resource tree.");
            var count = U16(tree, at + 12) + U16(tree, at + 14);
            if (count > 1024 || at + 16L + count * 8L > tree.Length) throw new InvalidDataException("Invalid PE resource directory entries.");
            for (var index = 0; index < count; index++)
            {
                var entry = at + 16 + index * 8; var name = U32(tree, entry); var target = U32(tree, entry + 4);
                var named = (name & 0x80000000) != 0;
                // Inno may name its icon group MAINICON; group names do not affect
                // the numeric RT_ICON ids stored in GRPICONDIRENTRY.
                if (named && !(depth == 1 && type == 14) || !named && name > ushort.MaxValue) continue;
                var number = named ? (ushort)0 : (ushort)name; var offset = checked((int)(target & 0x7fffffff));
                if ((target & 0x80000000) != 0) Walk(offset, depth + 1, depth == 0 ? number : type, depth == 1 ? number : id);
                else
                {
                    if (depth != 2 || offset < 0 || offset > tree.Length - 16) throw new InvalidDataException("Invalid PE resource leaf.");
                    if (type is not (3 or 14)) continue;
                    var rva = checked((int)U32(tree, offset)); var size = checked((int)U32(tree, offset + 4));
                    retainedBytes += size;
                    if (size < 0 || retainedBytes > 32 * 1024 * 1024 || rva < directory.RelativeVirtualAddress ||
                        (long)rva + size > (long)directory.RelativeVirtualAddress + directory.Size) throw new InvalidDataException("Oversized or out-of-directory PE resource.");
                    result.Add(new(type, id, number, pe.GetSectionData(rva).GetContent(0, size).ToArray()));
                }
            }
        }
        Walk(0, 0, 0, 0); return result;
    }
    private static ushort U16(byte[] bytes, int offset) => BinaryPrimitives.ReadUInt16LittleEndian(bytes.AsSpan(offset, 2));
    private static uint U32(byte[] bytes, int offset) => BinaryPrimitives.ReadUInt32LittleEndian(bytes.AsSpan(offset, 4));
    private static string Hash(ReadOnlySpan<byte> bytes) => Convert.ToHexString(SHA256.HashData(bytes));
}
