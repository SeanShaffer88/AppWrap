using System.Reflection.PortableExecutable;
using System.Security.Cryptography;
using AppWrap.Core;

namespace AppWrap.Build;

/// <summary>Held, static identity boundary for the bundled 32-bit NSIS System plug-in.</summary>
internal static class PalSystemPlugin
{
    internal const string Sha256 = "7851CB12FA4131F1FEE5DE390D650EF65CAC561279F1CFE70AD16CC9780210AF";
    internal const string RelativePath = "App/NSIS/Plugins/System.dll";
    internal const string Grammar = "NSIS-2.46.5-Unicode-x86";

    internal static FileStream Open(string backend)
    {
        var shadow = Path.Combine(backend, "Other", "Source", "Plugins", "System.dll");
        InputRules.SafePath(shadow);
        // Only a proven absence is accepted. Directories, links and inaccessible entries refuse.
        try { _ = File.GetAttributes(shadow); throw new UserInputException("The PAL backend contains a shadow System plug-in."); }
        catch (FileNotFoundException) { }
        catch (DirectoryNotFoundException) { }
        var path = Path.Combine(backend, RelativePath); InputRules.SafePath(path);
        var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        try
        {
            BrandingAssets.VerifyOpenedFile(stream, path);
            if (stream.Length != 11264 || !Convert.ToHexString(SHA256.HashData(stream)).Equals(Sha256, StringComparison.Ordinal))
                throw new UserInputException("The PAL System plug-in differs from its pinned identity.");
            RequirePe32(stream); stream.Position = 0; return stream;
        }
        catch { stream.Dispose(); throw; }
    }

    internal static void RequirePe32(Stream stream)
    {
        stream.Position = 0;
        using var reader = new PEReader(stream, PEStreamOptions.LeaveOpen);
        if (reader.PEHeaders.CoffHeader.Machine != Machine.I386 || reader.PEHeaders.PEHeader?.Magic != PEMagic.PE32
            || !reader.PEHeaders.IsDll || reader.HasMetadata)
            throw new UserInputException("The PAL System plug-in must be a native I386 PE32 DLL.");
    }
}
